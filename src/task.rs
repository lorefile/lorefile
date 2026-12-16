//! A summary that fits a word budget and a task (#12, specs/2026-12-02-format-4-agent-features.md,
//! Step A). From a compiled space and three options (an area, a task, a number of words) to text:
//! the task's words matched word by word against names, also-called words, tags and descriptions,
//! one hop out from each hit, then filled tier by tier until the budget is spent.
//!
//! A task also reads the rows it names (#69, specs/2026-12-07-issue-69-task-summary-rows.md): the
//! rows read here (inline, csv and Markdown notes, and parquet or duckdb with the feature, as
//! `instances` reads them) whose key, `name`, `title` or `id` holds one of its words. Rows are read
//! through the data layer the caller was given and never written; each is read as the caller may
//! read it (a private field's columns out, personal values masked) before it is matched or shown.
//! No option adds file content: it is format 4 throughout.


use crate::data::{DataLayer, Record};
use crate::ontology::{grouped, in_area, snake, Ontology};
use crate::schema::{ActionDef, Constraint, FunctionDef, Grade, MetricDef, Severity, SourceDef, TypeDef};
use crate::trust::Kind as TKind;
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What a budgeted or task summary was asked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ask<'a> {
    pub area: Option<&'a str>,
    pub task: Option<&'a str>,
    pub max_words: Option<usize>,
    /// What the space keeps private, as numbers only ("1 private entity"), for `Left out:` (format
    /// 5 spec, M7): the summary is then asked of the space without them, so none can appear.
    pub left_out: &'a [String],
}

/// The budget of a task asked with no `max_words` (decision 4).
pub const DEFAULT_WORDS: usize = 600;
/// The smallest budget (#37): a smaller ask is answered as this many words, and the header says so.
pub const SMALLEST_WORDS: usize = 40;
/// From this budget up the answer has the full `Left out:` line and every call for more (0.3.6's
/// decision 7); under it the answer is compact: one total and one call (#37).
pub const FULL_WORDS: usize = 100;
/// In a compact answer: words of the space's name, of the area asked, of the task said back, and
/// of "Nothing here is named for:".
const NAME_SHOWN_COMPACT: usize = 3;
const AREA_SHOWN_COMPACT: usize = 4;
const TASK_SHOWN_COMPACT: usize = 4;
const UNNAMED_SHOWN_COMPACT: usize = 3;

/// Words a task's matching leaves out: they say nothing about what the task touches.
const STOP: [&str; 16] = ["the", "and", "for", "with", "from", "into", "this", "that", "please", "need", "want", "how", "what", "can", "you", "our"];
/// How much of the task the header and the no-match line repeat, so a long task can't eat the budget.
const TASK_SHOWN: usize = 12;
/// How much of a description a line keeps: its first sentence, at most this many words.
const BRIEF: usize = 12;
/// How many linked entities an entity's line names.
const LINKS_SHOWN: usize = 6;
/// How many entities an area's line in the short summary names.
const AREA_NAMES: usize = 3;
/// How many rows the task names one answer shows (#69, decision 1); the rest are counted, with the
/// call that lists them.
const MAX_ROWS: usize = 3;
/// An entity with more rows than this is not searched for the rows a task names, and `Left out:`
/// says so: a summary stays quick beside a large file (DuckDB reads at most this many too).
const MAX_SEARCHED: usize = 10_000;
/// On a row's first line: at most this many short fields after its name; under it, at most this
/// many long ones (#69, decision 2).
const ROW_SHORT: usize = 4;
const ROW_LONG: usize = 2;
/// A field's value under this many characters is short: it goes on the row's first line.
const SHORT_CHARS: usize = 40;
/// A long field's value is cut at a word near this many characters.
const LONG_CHARS: usize = 200;
/// Where the second rule under `checks: ` and `rules: ` starts, so the ids line up.
const CHECKS_CONT: &str = "          ";
const RULES_CONT: &str = "         ";

// ---------- the public calls ----------

/// `None` when neither `task` nor `max_words` is given: the caller answers exactly as today.
/// `Some(Err(sentence))` for a refusal: an area that isn't there (the same words `summary_area`
/// uses), an empty task. `Some(Ok(text))` otherwise: under 100 words in the compact shape, and a
/// budget under 40 answered as 40 (#37). `ceiling` is a byte limit on top (the MCP's ~6,000-token
/// CEILING): the answer never passes either limit, and stays a whole answer (header, items, footer).
///
/// `data` is the layer the caller reads rows through (the public view's for a caller who may not see
/// private definitions): a task reads the rows it names from it (#69).
pub fn summary(ont: &Ontology, data: &DataLayer, ask: &Ask, ceiling: usize) -> Option<Result<String, String>> {
    if ask.task.is_none() && ask.max_words.is_none() {
        return None;
    }
    let task = ask.task.map(clean);
    let task = match task.as_deref().map(str::trim) {
        Some("") => return Some(Err("task is empty: say in a few words what you are about to do, such as \"refund an order\", or leave task out.".to_string())),
        t => t,
    };
    let area = match ask.area.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => match ont.find_area(a) {
            Ok(found) => Some(found),
            Err(e) => return Some(Err(e)),
        },
        None => None,
    };
    // under 40 is answered as 40 and says so; under 100 is compact (#37)
    let floor = ask.max_words.is_some_and(|n| n < SMALLEST_WORDS);
    let max = ask.max_words.unwrap_or(DEFAULT_WORDS).max(SMALLEST_WORDS);
    let mut sc = Scope::new(ont, area);
    sc.compact = max < FULL_WORDS;
    sc.floor = floor;
    // what is left out and only counted (M7): the private definitions the caller may not see, and
    // the retired ones (D6), never by name
    sc.counted = ask.left_out.to_vec();
    sc.counted.extend(retired_counts(&sc));
    // the rows the task names, read as the caller may read them (#69)
    if let Some(t) = task {
        let words = task_words(t);
        if !words.is_empty() {
            let (rows, more, big) = named_rows(&sc, data, &words);
            sc.rows_total = rows.len() + more.iter().map(|(_, n)| n).sum::<usize>();
            sc.has.extend(rows.iter().map(RowHit::item));
            sc.rows = rows;
            sc.rows_more = more;
            sc.counted.extend(unsearched(&big));
        }
    }
    Some(Ok(match task {
        Some(t) => task_summary(&sc, t, max, ceiling),
        None => short_summary(&sc, None, max, ceiling),
    }))
}

/// The task as the answer matches and repeats it: line breaks and tabs as spaces, and no control
/// or direction characters, which could hide or reorder what the header says.
fn clean(task: &str) -> String {
    task.chars()
        .filter_map(|c| {
            if c.is_whitespace() {
                Some(' ')
            } else if c.is_control() || matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
                None
            } else {
                Some(c)
            }
        })
        .collect()
}

/// Words as the budget counts them: split at whitespace, header and footer included.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The task's words: lower case, split on non-alphanumerics, words under 3 letters and the stop
/// list dropped, each once.
pub fn task_words(task: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in task.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        if w.chars().count() < 3 || STOP.contains(&w) || out.iter().any(|o| o == w) {
            continue;
        }
        out.push(w.to_string());
    }
    out
}

/// Whether a task word matches a text (a name, an also-called word, a tag or a description): one
/// of the text's words starts with the task word or the other way round, and the shorter has at
/// least 4 letters (or they are the same word). `refund_order` splits into `refund` and `order`;
/// camelCase names split too, so `OrderLine` holds `order` and `line`. (The scoring walks the words
/// once per text; the tests read the rule through this.)
#[cfg(test)]
pub fn matches(task_word: &str, text: &str) -> bool {
    let w = task_word.trim().to_lowercase();
    text_words(text).iter().any(|t| word_match(&w, t))
}

// ---------- matching ----------

/// A text's words for matching: each run of letters and digits in lower case, and the parts of a
/// camelCase run as well.
fn text_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()) {
        // most words have no capital past the first letter: nothing to split
        if !tok.chars().skip(1).any(char::is_uppercase) {
            out.push(tok.to_lowercase());
            continue;
        }
        let parts = snake(tok);
        if parts.contains('_') {
            out.extend(parts.split('_').filter(|p| !p.is_empty()).map(|p| p.to_string()));
        }
        out.push(tok.to_lowercase());
    }
    out
}

/// The prefix rule: the same word (of three letters or more), or one starts with the other and
/// the shorter has four letters or more. So `an` never matches inside `plan`.
pub(crate) fn word_match(a: &str, b: &str) -> bool {
    let (la, lb) = (a.chars().count(), b.chars().count());
    if a == b {
        return la >= 3;
    }
    let (short, long, ls) = if la <= lb { (a, b, la) } else { (b, a, lb) };
    ls >= 4 && long.starts_with(short)
}

/// In a description a task word needs four letters even to match itself (decision D3): `new`,
/// `add` and `one` are in half the descriptions of a space, where `sku` and `mrr` in a name or a
/// tag mean what they say.
fn desc_match(a: &str, b: &str) -> bool {
    a.chars().count() >= 4 && word_match(a, b)
}

/// How well a task word matches a definition: 3 by a name or an also-called word, 2 by a tag, 1
/// by a description, 0 not at all.
const NAMED: u32 = 3;
const TAGGED: u32 = 2;

/// One definition's texts, split into words once: its names (and also-called words), its tags,
/// its descriptions. Each text as the caller reads it (`Ontology::seen`): on the public view a
/// private name a description mentions is `(private)`, so a task that names it matches nothing
/// there, as a made-up name matches nothing.
struct Fields {
    names: Vec<String>,
    tags: Vec<String>,
    descs: Vec<String>,
}

impl Fields {
    fn new<'t>(ont: &Ontology, names: impl IntoIterator<Item = &'t str>, tags: impl IntoIterator<Item = &'t str>, descs: impl IntoIterator<Item = &'t str>) -> Fields {
        let split = |it: &mut dyn Iterator<Item = &'t str>| -> Vec<String> { it.flat_map(|t| text_words(&ont.seen(t))).collect() };
        Fields { names: split(&mut names.into_iter()), tags: split(&mut tags.into_iter()), descs: split(&mut descs.into_iter()) }
    }

    /// Per task word, the best of 3 (a name or an also-called word), 2 (a tag) and 1 (a
    /// description); the score is their sum.
    fn levels(&self, task: &[String]) -> Vec<u32> {
        task.iter()
            .map(|w| {
                if self.names.iter().any(|t| word_match(w, t)) {
                    NAMED
                } else if self.tags.iter().any(|t| word_match(w, t)) {
                    TAGGED
                } else if self.descs.iter().any(|t| desc_match(w, t)) {
                    1
                } else {
                    0
                }
            })
            .collect()
    }
}

// ---------- what is in scope ----------

/// One thing an answer can show.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Item {
    Action(String),
    Entity(String),
    Guard(String),
    /// A glossary entry, by its position (one word can be written twice, with two meanings).
    Word(usize),
    Metric(String),
    Function(String),
    Source(String),
    Area(String),
    /// A row the task names (#69): its entity and its key.
    Row { entity: String, key: String },
}

impl Item {
    /// Within one tier, which kind goes first when two scores tie.
    fn rank(&self) -> u8 {
        match self {
            Item::Row { .. } => 8,
            Item::Entity(_) => 0,
            Item::Action(_) => 1,
            Item::Guard(_) => 2,
            Item::Word(_) => 3,
            Item::Metric(_) => 4,
            Item::Function(_) => 5,
            Item::Source(_) => 6,
            Item::Area(_) => 7,
        }
    }
}

/// What the answer may draw on: the whole space, or what is in one area, by the membership the
/// area summary uses (an entity by its area, an action by its inputs, a guardrail by its entities,
/// a metric by what it counts, a function by what it takes and gives, a word by what it means, a
/// source by what it feeds).
struct Scope<'a> {
    ont: &'a Ontology,
    area: Option<String>,
    types: Vec<&'a TypeDef>,
    actions: Vec<&'a ActionDef>,
    guards: Vec<&'a Constraint>,
    metrics: Vec<&'a MetricDef>,
    functions: Vec<&'a FunctionDef>,
    words: Vec<usize>,
    sources: Vec<&'a SourceDef>,
    /// The areas, each with its entities, in the order `summary` groups them.
    areas: Vec<(String, Vec<&'a TypeDef>)>,
    has: HashSet<Item>,
    memo: Memo<'a>,
    /// What `Left out:` counts and never names: "1 private entity", "1 retired word" (M7).
    counted: Vec<String>,
    /// A budget under 100 words: the compact shape (#37).
    compact: bool,
    /// A budget under 40, answered as 40: the header says so.
    floor: bool,
    /// The rows the task names, best first, at most `MAX_ROWS` (#69); every row it names, these and
    /// the rest; and the rest, counted by entity.
    rows: Vec<RowHit>,
    rows_total: usize,
    rows_more: Vec<(String, usize)>,
}

/// The retired definitions in scope, counted by kind: "1 retired word", "2 retired metrics". A
/// retired field or link is part of its entity's line and not counted on its own.
fn retired_counts(sc: &Scope) -> Vec<String> {
    use crate::retired::What;
    let ont = sc.ont;
    let inside = |r: &crate::retired::Retiree| -> bool {
        sc.area.is_none()
            || match r.what {
                What::Entity => ont.domain_of(&r.name).is_some_and(|a| sc.area.as_deref().is_some_and(|w| in_area(&a, w))),
                What::Action => ont.action(&r.name).is_some_and(|a| a.input_entities().iter().any(|(_, t)| sc.types.iter().any(|x| x.name == *t))),
                // the word's entity worked out once, not once per entity in the scope (0.4.21 review)
                What::Word => ont.glossary.iter().find(|g| g.term == r.name).is_some_and(|g| {
                    let e = ont.type_(&g.means).map(|m| m.name.clone()).or_else(|| ont.word_field(&g.means).map(|(e, _)| e));
                    e.is_some_and(|e| sc.types.iter().any(|t| t.name == e))
                }),
                _ => true,
            }
    };
    let mut by: IndexMap<&'static str, usize> = IndexMap::new();
    for r in crate::retired::all(ont).iter().filter(|r| !matches!(r.what, What::Field | What::Link)).filter(|r| inside(r)) {
        *by.entry(r.what.word()).or_default() += 1;
    }
    by.into_iter().map(|(w, n)| plural(n, &format!("retired {}", w))).collect()
}

/// What an answer asks of the space again and again, worked out once: the rules a name's check
/// runs (`constraints_for`, which plans an action's whole check each time), and the actions whose
/// inputs name each entity.
struct Memo<'o> {
    ont: &'o Ontology,
    rules: RefCell<HashMap<String, Rc<Vec<&'o Constraint>>>>,
    /// Each entity an input names, as written, → the actions that take it, in file order.
    takers: HashMap<String, Vec<&'o str>>,
}

impl<'o> Memo<'o> {
    fn new(ont: &'o Ontology) -> Memo<'o> {
        let mut takers: HashMap<String, Vec<&str>> = HashMap::new();
        for a in ont.actions.values() {
            for e in a.entities_taken() {
                takers.entry(e).or_default().push(a.name.as_str());
            }
        }
        Memo { ont, rules: RefCell::new(HashMap::new()), takers }
    }

    /// `constraints_for(name)`, asked once.
    fn rules(&self, name: &str) -> Rc<Vec<&'o Constraint>> {
        if let Some(r) = self.rules.borrow().get(name) {
            return r.clone();
        }
        let r = Rc::new(self.ont.constraints_for(name));
        self.rules.borrow_mut().insert(name.to_string(), r.clone());
        r
    }

    /// The guardrails it runs (or that are on it) that block: what `constraints_for` lists first.
    fn blocking(&self, name: &str) -> Vec<&'o Constraint> {
        self.rules(name).iter().copied().filter(|c| c.severity == Severity::Block).collect()
    }

    /// `actions_involving`: the actions that take this entity or a parent of it, in file order.
    fn actions_taking(&self, entity: &str) -> Vec<&'o str> {
        let mut out: Vec<&str> = Vec::new();
        for n in self.ont.self_and_ancestors(entity) {
            for a in self.takers.get(n.as_str()).into_iter().flatten() {
                if !out.contains(a) {
                    out.push(a);
                }
            }
        }
        out.sort_by_key(|a| self.ont.actions.get_index_of(*a));
        out
    }
}

impl<'a> Scope<'a> {
    fn new(ont: &'a Ontology, area: Option<String>) -> Scope<'a> {
        let whole = area.is_none();
        let areas: Vec<(String, Vec<&TypeDef>)> = ont.area_groups().into_iter().filter(|(a, _)| area.as_deref().is_none_or(|w| in_area(a, w))).map(|(a, v)| (a, v.into_iter().filter(|t| t.retired.is_none()).collect())).collect();
        let inside: HashSet<&str> = areas.iter().flat_map(|(_, v)| v.iter().map(|t| t.name.as_str())).collect();
        // a retired definition is counted, never shown (format 5 spec, D6 and M7)
        let types: Vec<&TypeDef> = ont.types.values().filter(|t| inside.contains(t.name.as_str()) && t.retired.is_none()).collect();
        let guards: Vec<&Constraint> = ont.constraints.values().filter(|c| whole || ont.guard_entities(c).iter().any(|e| inside.contains(e.as_str()))).collect();
        let actions: Vec<&ActionDef> = ont.actions.values().filter(|a| a.retired.is_none() && (whole || a.input_entities().iter().any(|(_, t)| inside.contains(t.as_str())))).collect();
        let metrics: Vec<&MetricDef> = ont.metrics.values().filter(|m| m.retired.is_none() && (whole || crate::plane::metric_entities(m, ont).iter().any(|e| inside.contains(e.as_str())))).collect();
        let functions: Vec<&FunctionDef> = ont
            .functions
            .values()
            .filter(|f| f.retired.is_none() && (whole || f.inputs.values().chain(f.outputs.values()).any(|t| inside.contains(t.as_str())) || f.writes_back_all().iter().any(|w| inside.contains(w.entity.as_str()))))
            .collect();
        let action_names: HashSet<&str> = actions.iter().map(|a| a.name.as_str()).collect();
        let words: Vec<usize> = ont
            .glossary
            .iter()
            .enumerate()
            // a word for a field (`Client.onboarding_contact`, 0.4.21) comes with its entity
            .filter(|(_, g)| g.retired.is_none() && (whole || ont.type_(&g.means).is_some_and(|t| inside.contains(t.name.as_str())) || ont.action(&g.means).is_some_and(|a| action_names.contains(a.name.as_str())) || ont.word_field(&g.means).is_some_and(|(e, _)| inside.contains(e.as_str()))))
            .map(|(i, _)| i)
            .collect();
        // a source is in an area when it feeds something there, as the area summary says
        let feeds = |s: &SourceDef| -> bool {
            types.iter().any(|t| t.source.as_ref().is_some_and(|x| x.connection == s.connection))
                || metrics.iter().any(|m| m.source.as_ref().is_some_and(|x| x.connection == s.connection) || m.variants.iter().any(|v| v.source.connection == s.connection))
                || functions.iter().any(|f| f.runs.as_ref().is_some_and(|r| r.kind == "mcp" && (r.server == s.connection || Some(r.server.as_str()) == s.server.as_deref())))
        };
        let sources: Vec<&SourceDef> = ont.sources.values().filter(|s| s.retired.is_none() && (whole || feeds(s))).collect();
        let mut has: HashSet<Item> = HashSet::new();
        has.extend(types.iter().map(|t| Item::Entity(t.name.clone())));
        has.extend(actions.iter().map(|a| Item::Action(a.name.clone())));
        has.extend(guards.iter().map(|c| Item::Guard(c.id.clone())));
        has.extend(metrics.iter().map(|m| Item::Metric(m.name.clone())));
        has.extend(functions.iter().map(|f| Item::Function(f.name.clone())));
        has.extend(words.iter().map(|i| Item::Word(*i)));
        has.extend(sources.iter().map(|s| Item::Source(s.connection.clone())));
        has.extend(areas.iter().map(|(a, _)| Item::Area(a.clone())));
        Scope { ont, area, types, actions, guards, metrics, functions, words, sources, areas, has, memo: Memo::new(ont), counted: Vec::new(), compact: false, floor: false, rows: Vec::new(), rows_total: 0, rows_more: Vec::new() }
    }

    /// How much of each kind is in scope: what `Left out` counts against.
    fn totals(&self) -> Tally {
        let blocking = self.guards.iter().filter(|c| c.severity == Severity::Block).count();
        Tally {
            entities: self.types.len(),
            actions: self.actions.len(),
            blocking,
            other: self.guards.len() - blocking,
            words: self.words.len(),
            metrics: self.metrics.len(),
            functions: self.functions.len(),
            sources: self.sources.len(),
            areas: self.areas.len(),
            rows: self.rows_total,
        }
    }

    /// "12 entities · 13 links · 25 rules · 5 actions · 6 data sources", for the space or the area.
    fn counts_line(&self) -> String {
        let links = match &self.area {
            None => self.ont.relationships.len(),
            Some(_) => {
                let inside: HashSet<&str> = self.types.iter().map(|t| t.name.as_str()).collect();
                self.ont.relationships.iter().filter(|r| inside.contains(r.from.as_str())).count()
            }
        };
        format!(
            "{} · {} · {} · {} · {}",
            plural(self.types.len(), "entity"),
            plural(links, "link"),
            plural(self.guards.len(), "rule"),
            plural(self.actions.len(), "action"),
            plural(self.sources.len(), "data source")
        )
    }

    /// The entities in scope, most linked first (ties by name): what "importance" means in the map.
    fn most_linked(&self, list: &[&'a TypeDef], n: usize) -> Vec<&'a TypeDef> {
        let mut v: Vec<&TypeDef> = list.to_vec();
        v.sort_by(|a, b| self.ont.link_count(&b.name).cmp(&self.ont.link_count(&a.name)).then(a.name.cmp(&b.name)));
        v.truncate(n);
        v
    }
}

/// How many of each kind: in scope, or shown so far.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    entities: usize,
    actions: usize,
    blocking: usize,
    other: usize,
    words: usize,
    metrics: usize,
    functions: usize,
    sources: usize,
    areas: usize,
    /// Rows the task names (#69).
    rows: usize,
}

// ---------- the frame: header and footer ----------

/// The header and the two footer lines, set aside before any item goes in.
struct Frame {
    /// The header up to the word count, and everything after it up to the first item.
    pre: String,
    post: String,
    /// The header's words, and its bytes with the count at its widest.
    head_w: usize,
    head_b: usize,
    more: Vec<String>,
    fields: bool,
    totals: Tally,
    /// Counted and never named (M7): private and retired definitions; and the entities whose rows
    /// were not searched (#69), which the caller can see.
    counted: Vec<String>,
    /// The compact footer (#37): one total under `Left out:`, the actions counted apart, and one
    /// call under `More:`.
    compact: bool,
    /// A compact task answer's top action: when no action fits, the footer says this one didn't.
    top_action: Option<String>,
}

impl Frame {
    fn new(sc: &Scope, pre: String, post: String, max: usize, more: Vec<String>) -> Frame {
        let head_w = word_count(&format!("{}0{}", pre, post));
        let head_b = pre.len() + max.to_string().len() + post.len();
        let fields = sc.types.iter().any(|t| !t.properties.is_empty());
        Frame { pre, post, head_w, head_b, more, fields, totals: sc.totals(), counted: sc.counted.clone(), compact: sc.compact, top_action: None }
    }

    /// `Left out: …` and `More: …`, for what is shown so far. Compact: `Left out: N more.`, the
    /// nine kinds' total left out (no fields, no private or retired counts), with the actions
    /// said apart (`Left out: 2 actions, 61 more.`) so a short list of actions never reads as all
    /// of them; `Actions: refund_order does not fit here.` first when a task's top action is left
    /// out; and the first call.
    fn footer(&self, shown: &Tally) -> String {
        let t = &self.totals;
        if self.compact {
            let n: usize = [
                (t.entities, shown.entities),
                (t.actions, shown.actions),
                (t.blocking, shown.blocking),
                (t.other, shown.other),
                (t.words, shown.words),
                (t.metrics, shown.metrics),
                (t.functions, shown.functions),
                (t.sources, shown.sources),
                (t.areas, shown.areas),
                (t.rows, shown.rows),
            ]
            .iter()
            .map(|(all, seen)| all.saturating_sub(*seen))
            .sum();
            // the actions and the rows the task names said apart, so one shown never reads as all
            let actions = t.actions.saturating_sub(shown.actions);
            let rows = t.rows.saturating_sub(shown.rows);
            let mut said: Vec<String> = Vec::new();
            if actions > 0 {
                said.push(plural(actions, "action"));
            }
            if rows > 0 {
                said.push(plural(rows, "matching row"));
            }
            let rest = n - actions - rows;
            if rest > 0 || said.is_empty() {
                said.push(format!("{} more", rest));
            }
            let left = said.join(", ");
            let top = match &self.top_action {
                Some(a) if shown.actions == 0 => format!("Actions: {} does not fit here.\n", a),
                _ => String::new(),
            };
            return format!("{}Left out: {}.\nMore: {}\n", top, left, self.more.first().map(String::as_str).unwrap_or(""));
        }
        let mut parts: Vec<String> = Vec::new();
        for (all, seen, word) in [
            (t.entities, shown.entities, "entity"),
            (t.actions, shown.actions, "action"),
            (t.blocking, shown.blocking, "blocking rule"),
            (t.other, shown.other, "other rule"),
            (t.words, shown.words, "word"),
            (t.metrics, shown.metrics, "metric"),
            (t.functions, shown.functions, "function"),
            (t.sources, shown.sources, "source"),
            (t.areas, shown.areas, "area"),
        ] {
            let left = all.saturating_sub(seen);
            if left > 0 {
                parts.push(plural(left, word));
            }
        }
        // rows the task names that are not shown, and, once one is, every row it doesn't name (#69)
        let rows = t.rows.saturating_sub(shown.rows);
        if rows > 0 {
            parts.push(plural(rows, "matching row"));
        }
        parts.extend(self.counted.iter().cloned());
        if self.fields {
            parts.push("every field".to_string());
        }
        if shown.rows > 0 {
            parts.push("every other row".to_string());
        }
        let left = if parts.is_empty() { "nothing".to_string() } else { parts.join(", ") };
        format!("Left out: {}.\nMore: {}\n", left, self.more.join(", "))
    }

    /// The header with its count: the count of the whole answer, header and footer included. A
    /// number is one word whatever it is, so the count found with any number stands.
    fn finish(&self, rest: &str) -> String {
        let mut n = 0;
        for _ in 0..4 {
            let text = format!("{}{}{}{}", self.pre, n, self.post, rest);
            let count = word_count(&text);
            if count == n {
                return text;
            }
            n = count;
        }
        format!("{}{}{}{}", self.pre, n, self.post, rest)
    }
}

/// The header's start for the space (and the area, when one was asked); shorter when compact.
fn title(sc: &Scope) -> String {
    let name = if sc.compact { cap(&sc.ont.manifest.name, NAME_SHOWN_COMPACT, 40) } else { cap(&sc.ont.manifest.name, 6, 80) };
    match &sc.area {
        Some(a) if sc.compact => format!("# {} · {}", name, cap(a, AREA_SHOWN_COMPACT, 40)),
        Some(a) => format!("# {} · {}", name, a),
        None => format!("# {}", name),
    }
}

/// The task as a header says it back: 12 words, 4 when compact (#37).
fn shown_task(sc: &Scope, task: &str) -> String {
    if sc.compact {
        cap(task, TASK_SHOWN_COMPACT, 40)
    } else {
        cap(task, TASK_SHOWN, 120)
    }
}

/// ` of 600 words)`, or ` of 40 words, the least)` for a budget under 40 answered as 40 (#37).
fn of_words(sc: &Scope, max: usize) -> String {
    if sc.floor {
        format!(" of {} words, the least)", max)
    } else {
        format!(" of {} words)", max)
    }
}

/// `summary(area="…")` for the area asked, or for the area of `entity` when the space has more
/// than one.
fn area_call(sc: &Scope, entity: Option<&str>) -> Option<String> {
    match (&sc.area, entity) {
        (Some(a), _) => Some(format!("summary(area={})", json!(a))),
        (None, Some(e)) if sc.areas.len() > 1 => Some(format!("summary(area={})", json!(sc.ont.area_word(e)))),
        _ => None,
    }
}

// ---------- the draft: what is in so far, and what it costs ----------

/// A part of the answer under its heading: one item a line (or several lines), or items on one
/// line joined with ` · `.
struct Sec {
    title: &'static str,
    inline: bool,
    entries: Vec<Entry>,
    /// The entries' words and bytes as written (a block's lines with their indent and newline).
    w: usize,
    b: usize,
}

struct Entry {
    item: Item,
    lines: Vec<String>,
    /// For an action: the warnings it runs that its lines don't show yet, counted on its last
    /// line (`+2 warnings: constraints_for(…)`).
    rest: Vec<String>,
}

impl Sec {
    fn new(title: &'static str, inline: bool) -> Sec {
        Sec { title, inline, entries: Vec::new(), w: 0, b: 0 }
    }

    /// The words and bytes of one entry as this part writes it.
    fn entry_size(&self, lines: &[String]) -> (usize, usize) {
        if self.inline {
            let l = lines.first().map(|s| s.as_str()).unwrap_or("");
            (word_count(l), l.len())
        } else {
            lines.iter().fold((0, 0), |(w, b), l| (w + word_count(l), b + l.len() + 3))
        }
    }

    /// The part's words and bytes with `n` entries of `w` words and `b` bytes in all.
    fn size(&self, n: usize, w: usize, b: usize) -> (usize, usize) {
        if n == 0 {
            (0, 0)
        } else if self.inline {
            // `title\n  a · b\n`: each ` · ` is a word and four bytes
            (word_count(self.title) + w + n - 1, self.title.len() + 1 + 2 + b + 4 * (n - 1) + 1)
        } else {
            (word_count(self.title) + w, self.title.len() + 1 + b)
        }
    }

    fn write(&self, out: &mut String) {
        if self.entries.is_empty() {
            return;
        }
        out.push_str(self.title);
        out.push('\n');
        if self.inline {
            let all: Vec<&str> = self.entries.iter().filter_map(|e| e.lines.first().map(|s| s.as_str())).collect();
            out.push_str(&format!("  {}\n", all.join(" · ")));
        } else {
            for l in self.entries.iter().flat_map(|e| e.lines.iter()) {
                out.push_str(&format!("  {}\n", l));
            }
        }
    }
}

struct Draft<'s, 'a> {
    sc: &'s Scope<'a>,
    frame: Frame,
    secs: Vec<Sec>,
    /// Everything named so far (a rule under an action counts, even outside the area), so a rule
    /// is written in full once and by its id after that.
    shown: HashSet<Item>,
    areas_shown: HashSet<String>,
    /// Each rule a shown action runs → the first such action's entry, for where a warning goes.
    runs: HashMap<String, usize>,
    tally: Tally,
    max: usize,
    ceiling: usize,
    /// A compact task answer tried an action that didn't fit: no later action is shown in its
    /// place (#37, decision 7).
    actions_stopped: bool,
}

impl<'s, 'a> Draft<'s, 'a> {
    fn new(sc: &'s Scope<'a>, frame: Frame, secs: Vec<Sec>, max: usize, ceiling: usize) -> Draft<'s, 'a> {
        Draft { sc, frame, secs, shown: HashSet::new(), areas_shown: HashSet::new(), runs: HashMap::new(), tally: Tally::default(), max, ceiling, actions_stopped: false }
    }

    /// What the tally would be with these items shown too, and the areas they would add.
    fn after<'i>(&self, items: impl Iterator<Item = &'i Item>) -> (Tally, Vec<String>) {
        let mut t = self.tally;
        let mut seen: HashSet<&Item> = HashSet::new();
        let mut areas: Vec<String> = Vec::new();
        let area = |a: String, areas: &mut Vec<String>| {
            if !self.areas_shown.contains(&a) && !areas.contains(&a) {
                areas.push(a);
            }
        };
        for it in items {
            if self.shown.contains(it) || !seen.insert(it) || !self.sc.has.contains(it) {
                continue;
            }
            match it {
                Item::Entity(n) => {
                    t.entities += 1;
                    area(self.sc.ont.area_word(n), &mut areas);
                }
                Item::Action(_) => t.actions += 1,
                Item::Guard(id) => match self.sc.ont.constraint(id).map(|c| c.severity) {
                    Some(Severity::Block) => t.blocking += 1,
                    _ => t.other += 1,
                },
                Item::Word(_) => t.words += 1,
                Item::Metric(_) => t.metrics += 1,
                Item::Function(_) => t.functions += 1,
                Item::Source(_) => t.sources += 1,
                Item::Area(a) => area(a.clone(), &mut areas),
                Item::Row { .. } => t.rows += 1,
            }
        }
        t.areas += areas.len();
        (t, areas)
    }

    /// The whole answer's words and bytes (the header's count at its widest), with parts changed
    /// to `(part, entries, words, bytes)`, and `tally` shown.
    fn measure(&self, changes: &[(usize, usize, usize, usize)], tally: &Tally) -> (usize, usize) {
        // the header, and the blank line between the items and the footer
        let (mut w, mut b) = (self.frame.head_w, self.frame.head_b + 1);
        for (i, s) in self.secs.iter().enumerate() {
            let (sw, sb) = match changes.iter().find(|c| c.0 == i) {
                Some(&(_, n, cw, cb)) => s.size(n, cw, cb),
                None => s.size(s.entries.len(), s.w, s.b),
            };
            w += sw;
            b += sb;
        }
        let foot = self.frame.footer(tally);
        (w + word_count(&foot), b + foot.len())
    }

    /// Within both limits?
    fn fits(&self, changes: &[(usize, usize, usize, usize)], tally: &Tally) -> bool {
        let (w, b) = self.measure(changes, tally);
        w <= self.max && b <= self.ceiling
    }

    /// No room for anything more: the budget or the ceiling is reached. (An item could still fit
    /// by taking a whole kind off `Left out`, but only one of a word or two; filling stops here.)
    fn full(&self) -> bool {
        let (w, b) = self.measure(&[], &self.tally);
        w >= self.max || b >= self.ceiling
    }

    /// Whether an entry of at least `w` words and `b` bytes could go in part `sec`, before the
    /// rest of it is worked out: what its other items take off `Left out` (a kind of rule, an
    /// area) is allowed for, so a no here is certain.
    fn could_fit(&self, sec: usize, w: usize, b: usize, item: &Item) -> bool {
        let (tally, _) = self.after(std::iter::once(item));
        let s = &self.secs[sec];
        let (tw, tb) = self.measure(&[(sec, s.entries.len() + 1, s.w + w, s.b + b)], &tally);
        tw <= self.max.saturating_add(SLACK_WORDS) && tb <= self.ceiling.saturating_add(SLACK_BYTES)
    }

    fn commit(&mut self, tally: Tally, areas: Vec<String>, items: impl IntoIterator<Item = Item>) {
        self.tally = tally;
        self.areas_shown.extend(areas);
        self.shown.extend(items);
    }

    /// Put an item in part `sec`, whole, if the answer still fits; `also` are the things its lines
    /// name too (an action's rules, an area's entities), `rest` the warnings it counts unshown.
    fn try_add(&mut self, sec: usize, item: Item, lines: Vec<String>, also: Vec<Item>, rest: Vec<String>) -> bool {
        self.try_add_moving(sec, item, lines, also, rest, &[])
    }

    /// `try_add`, taking the Rules entries at `moving` away: the new entry writes those rules
    /// itself, under the action or entity they belong to.
    fn try_add_moving(&mut self, sec: usize, item: Item, lines: Vec<String>, also: Vec<Item>, rest: Vec<String>, moving: &[usize]) -> bool {
        let (dw, db) = self.secs[sec].entry_size(&lines);
        let (tally, areas) = self.after(std::iter::once(&item).chain(also.iter()));
        let s = &self.secs[sec];
        let mut changes = vec![(sec, s.entries.len() + 1, s.w + dw, s.b + db)];
        if !moving.is_empty() {
            let r = &self.secs[RULES];
            let (mw, mb) = moving.iter().fold((0, 0), |(w, b), &i| {
                let (ew, eb) = r.entry_size(&r.entries[i].lines);
                (w + ew, b + eb)
            });
            changes.push((RULES, r.entries.len() - moving.len(), r.w - mw, r.b - mb));
        }
        if !self.fits(&changes, &tally) {
            return false;
        }
        self.commit(tally, areas, std::iter::once(item.clone()).chain(also));
        let s = &mut self.secs[sec];
        s.entries.push(Entry { item, lines, rest });
        s.w += dw;
        s.b += db;
        let mut gone = moving.to_vec();
        gone.sort_unstable();
        for &i in gone.iter().rev() {
            let r = &mut self.secs[RULES];
            let e = r.entries.remove(i);
            let (ew, eb) = r.entry_size(&e.lines);
            r.w -= ew;
            r.b -= eb;
        }
        true
    }

    /// The Rules entries, by the id of the rule each writes.
    fn in_rules(&self) -> HashMap<String, usize> {
        let Some(r) = self.secs.get(RULES).filter(|r| r.title == "Rules") else { return HashMap::new() };
        r.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| match &e.item {
                Item::Guard(id) => Some((id.clone(), i)),
                _ => None,
            })
            .collect()
    }

    /// Write entry `idx` of part `sec` again as `lines`, naming `item` too, if the answer still fits.
    fn try_set_lines(&mut self, sec: usize, idx: usize, lines: Vec<String>, item: Item) -> bool {
        let s = &self.secs[sec];
        let (ow, ob) = s.entry_size(&s.entries[idx].lines);
        let (nw, nb) = s.entry_size(&lines);
        let (w, b) = (s.w - ow + nw, s.b - ob + nb);
        let (tally, areas) = self.after(std::iter::once(&item));
        if !self.fits(&[(sec, s.entries.len(), w, b)], &tally) {
            return false;
        }
        self.commit(tally, areas, std::iter::once(item));
        let s = &mut self.secs[sec];
        s.entries[idx].lines = lines;
        s.w = w;
        s.b = b;
        true
    }

    fn render(&self) -> String {
        let mut body = String::new();
        for s in &self.secs {
            s.write(&mut body);
        }
        let text = self.frame.finish(&format!("{}\n{}", body, self.frame.footer(&self.tally)));
        // what the filling counted is what was written: the same words, and no more bytes
        let (w, b) = self.measure(&[], &self.tally);
        debug_assert_eq!(word_count(&text), w, "{}", text);
        debug_assert!(text.len() <= b && b - text.len() <= self.max.to_string().len(), "{} bytes counted, {} written", b, text.len());
        text
    }
}

/// What an item's other names can take off `Left out` at most ("12 blocking rules," and "3
/// areas,"), so `could_fit` never turns away an item that fits.
const SLACK_WORDS: usize = 5;
const SLACK_BYTES: usize = 40;

// ---------- the task: hits, one hop, tiers ----------

/// One thing the task reaches: its tier (1 first), its score in half points (a hop is half its
/// parent's), its own score as a hit (0 for a hop alone), and where it stands in the files.
#[derive(Debug, Clone)]
struct Cand {
    item: Item,
    tier: u8,
    score: u32,
    hit: u32,
    order: usize,
}

/// What the task's words reach.
struct Ranked {
    /// Best first.
    cands: Vec<Cand>,
    /// The best hit's score, for the floor on what is added later.
    best: u32,
    /// The task's words that match no name, also-called word or tag in scope.
    unnamed: Vec<String>,
    /// Some definition matches at all.
    any: bool,
    /// Some task word matches a name, an also-called word or a tag. When none does, every hit is
    /// in a description, which says nothing about the task ("send" in "sending goods back").
    named: bool,
}

/// Every definition the task's words reach, best first: scored hits, then one hop from each hit at
/// half its score, not followed further.
///
/// Only those scoring at least a quarter of the best hit are kept, so one word of a two-word task
/// in one description ("orders", in a marketing metric's) doesn't pull in half the space beside
/// the action named for the task (decision D2). The floor never drops an action that takes a
/// matched entity, an action matched by a name, an also-called word or a tag, or a metric matched
/// by its name or an also-called word: those are what the task is about.
///
/// The warnings that actions and entities run are not looked up here, for every hit, but in
/// `task_summary`, for those shown.
fn rank(sc: &Scope, words: &[String]) -> Ranked {
    let ont = sc.ont;
    // the glossary words that mean each entity, action or metric: its also-called words
    let mut also: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, g) in ont.glossary.iter().enumerate() {
        let target = ont.type_(&g.means).map(|t| t.name.clone()).or_else(|| ont.action(&g.means).map(|a| a.name.clone())).or_else(|| ont.metrics.get(&g.means).map(|m| m.name.clone()));
        if let Some(name) = target {
            also.entry(name).or_default().push(i);
        }
    }
    let also_of = |name: &str| -> Vec<&str> { also.get(name).into_iter().flatten().map(|&i| ont.glossary[i].term.as_str()).collect() };

    let mut order: HashMap<Item, usize> = HashMap::new();
    let mut hits: HashMap<Item, u32> = HashMap::new();
    // matched by a name, an also-called word or a tag; `by_name`, by a name or an also-called word
    let mut named: HashSet<Item> = HashSet::new();
    let mut by_name: HashSet<Item> = HashSet::new();
    let mut named_words = vec![false; words.len()];
    let mut hit = |item: Item, f: Fields| {
        let n = order.len();
        order.insert(item.clone(), n);
        let levels = f.levels(words);
        for (seen, l) in named_words.iter_mut().zip(&levels) {
            *seen |= *l >= TAGGED;
        }
        let s: u32 = levels.iter().sum();
        if s > 0 {
            if levels.iter().any(|l| *l >= TAGGED) {
                named.insert(item.clone());
            }
            if levels.contains(&NAMED) {
                by_name.insert(item.clone());
            }
            hits.insert(item, 2 * s);
        }
    };
    for a in &sc.actions {
        let names = std::iter::once(a.name.as_str()).chain(also_of(&a.name));
        hit(Item::Action(a.name.clone()), Fields::new(ont, names, a.tags.iter().map(|s| s.as_str()), [a.description.as_str()]));
    }
    for t in &sc.types {
        let names = std::iter::once(t.name.as_str()).chain(also_of(&t.name));
        hit(Item::Entity(t.name.clone()), Fields::new(ont, names, t.tags.iter().map(|s| s.as_str()), [t.description.as_str()]));
    }
    for &i in &sc.words {
        let g = &ont.glossary[i];
        hit(Item::Word(i), Fields::new(ont, [g.term.as_str()], [], [g.description.as_str()]));
    }
    for c in &sc.guards {
        hit(Item::Guard(c.id.clone()), Fields::new(ont, [c.id.as_str(), c.name.as_str()], c.tags.iter().map(|s| s.as_str()), [c.description.as_str(), c.rationale.as_str()]));
    }
    for m in &sc.metrics {
        let names = std::iter::once(m.name.as_str()).chain(also_of(&m.name));
        hit(Item::Metric(m.name.clone()), Fields::new(ont, names, m.tags.iter().map(|s| s.as_str()), [m.description.as_str()]));
    }
    for f in &sc.functions {
        hit(Item::Function(f.name.clone()), Fields::new(ont, [f.name.as_str()], f.tags.iter().map(|s| s.as_str()), [f.description.as_str()]));
    }
    for s in &sc.sources {
        hit(Item::Source(s.connection.clone()), Fields::new(ont, [s.connection.as_str()], [], [s.description.as_str()]));
    }
    // a row the task names (#69): each of its words in the row's key or name counts as a name does
    for h in &sc.rows {
        let item = h.item();
        let n = order.len();
        order.insert(item.clone(), n);
        for &i in &h.words {
            named_words[i] = true;
        }
        named.insert(item.clone());
        hits.insert(item, 2 * NAMED * h.words.len() as u32);
    }
    let unnamed: Vec<String> = words.iter().zip(&named_words).filter(|(_, n)| !**n).map(|(w, _)| w.clone()).collect();
    let best = hits.values().copied().max().unwrap_or(0);
    if named.is_empty() {
        return Ranked { cands: Vec::new(), best, unnamed, any: best > 0, named: false };
    }

    // what the floor never drops
    let mut exempt: HashSet<Item> = named.iter().filter(|i| matches!(i, Item::Action(_))).cloned().collect();
    exempt.extend(by_name.iter().filter(|i| matches!(i, Item::Metric(_))).cloned());
    // one hop from each hit, at half its score, inside the scope only
    let mut hops: HashMap<Item, u32> = HashMap::new();
    let mut hop = |item: Item, s: u32| {
        if sc.has.contains(&item) {
            let e = hops.entry(item).or_insert(0);
            *e = (*e).max(s / 2);
        }
    };
    for (item, &s) in &hits {
        match item {
            Item::Action(n) => {
                if let Some(a) = ont.action(n) {
                    a.entities_taken().into_iter().filter(|e| ont.types.contains_key(e)).for_each(|e| hop(Item::Entity(e), s));
                    for step in a.does_steps().unwrap_or_default() {
                        hop(Item::Function(step.function), s);
                    }
                }
            }
            Item::Entity(n) => {
                for a in sc.memo.actions_taking(n) {
                    exempt.insert(Item::Action(a.to_string()));
                    hop(Item::Action(a.to_string()), s);
                }
                if let Some(b) = ont.types.get(n).and_then(|t| t.source.as_ref()) {
                    hop(Item::Source(b.connection.clone()), s);
                }
                // the words that mean it, as "return" -> Refund
                also.get(n).into_iter().flatten().for_each(|&i| hop(Item::Word(i), s));
                // the rows of it the task names (#69)
                sc.rows.iter().filter(|h| h.entity == *n).for_each(|h| hop(h.item(), s));
            }
            Item::Guard(id) => {
                if let Some(c) = ont.constraint(id) {
                    match ont.action(&c.applies_to).filter(|_| ont.type_(&c.applies_to).is_none()) {
                        Some(a) => hop(Item::Action(a.name.clone()), s),
                        None => ont.guard_entities(c).into_iter().for_each(|e| hop(Item::Entity(e), s)),
                    }
                }
            }
            Item::Word(i) => {
                let g = &ont.glossary[*i];
                if let Some(t) = ont.type_(&g.means) {
                    hop(Item::Entity(t.name.clone()), s);
                } else if let Some(a) = ont.action(&g.means) {
                    hop(Item::Action(a.name.clone()), s);
                } else if let Some(m) = ont.metrics.get(&g.means) {
                    hop(Item::Metric(m.name.clone()), s);
                }
            }
            _ => {}
        }
    }

    let mut cands: Vec<Cand> = Vec::new();
    let all: HashSet<&Item> = hits.keys().chain(hops.keys()).collect();
    for item in all {
        let h = hits.get(item).copied().unwrap_or(0);
        let p = hops.get(item).copied().unwrap_or(0);
        let score = h.max(p);
        if score * 4 < best && !exempt.contains(item) {
            continue;
        }
        let is_hit = h > 0 && h >= p;
        let tier = match item {
            // a row the task names is what it is about, as an action named for it is (#69)
            Item::Row { .. } => 1,
            Item::Action(_) if is_hit => 1,
            Item::Entity(_) if is_hit => 2,
            // a metric the task names is what it asks for ("what is our MRR")
            Item::Metric(_) if by_name.contains(item) => 2,
            Item::Word(_) => 3,
            Item::Action(_) | Item::Entity(_) | Item::Guard(_) => 4,
            _ => 5,
        };
        cands.push(Cand { item: item.clone(), tier, score, hit: h, order: order.get(item).copied().unwrap_or(usize::MAX) });
    }
    sort_cands(&mut cands);
    Ranked { cands, best, unnamed, any: true, named: true }
}

/// Tier first, then the best score, then the kind, then the files' order.
fn sort_cands(cands: &mut [Cand]) {
    cands.sort_by_key(|c| (c.tier, Reverse(c.score), c.item.rank(), c.order));
}

/// The parts of a task's answer, in the order they are written.
const ROWS: usize = 0;
const ACT: usize = 1;
const ENT: usize = 2;
const METRICS: usize = 3;
const RULES: usize = 4;
const WORDS: usize = 5;
const FUNCTIONS: usize = 6;
const SOURCES: usize = 7;

/// A task with hits: what bears on it, tier by tier, best score first, whole items only. A task
/// that matches nothing, or only in descriptions, gets the short summary with a line saying so.
fn task_summary(sc: &Scope, task: &str, max: usize, ceiling: usize) -> String {
    let ont = sc.ont;
    let ranked = rank(sc, &task_words(task));
    if !ranked.any {
        return short_summary(sc, Some((task, "matches")), max, ceiling);
    }
    if !ranked.named {
        return short_summary(sc, Some((task, "is named for")), max, ceiling);
    }
    let cands = ranked.cands;
    // the calls for more, chosen from what the task reaches before anything is filled
    let mut more: Vec<String> = Vec::new();
    let top_action = cands.iter().find_map(|c| match &c.item {
        Item::Action(n) => Some(n),
        _ => None,
    });
    if let Some(a) = top_action.filter(|a| !sc.memo.rules(a).is_empty()) {
        more.push(format!("constraints_for({})", json!(a)));
    }
    // the row the task names best (#69): its own call first when it leads the answer
    let top_row = cands.iter().find_map(|c| match &c.item {
        Item::Row { entity, key } => Some(format!("instances(type={}, key={})", json!(entity), json!(key))),
        _ => None,
    });
    if let Some(call) = top_row {
        if matches!(cands.first().map(|c| &c.item), Some(Item::Row { .. })) {
            more.insert(0, call);
        } else {
            more.push(call);
        }
    }
    let top_entity = cands.iter().find_map(|c| match &c.item {
        Item::Entity(n) => Some(n.as_str()),
        _ => None,
    });
    let top = cands
        .iter()
        .find(|c| c.tier <= 2 && matches!(c.item, Item::Entity(_) | Item::Metric(_)))
        .or_else(|| cands.iter().find(|c| matches!(c.item, Item::Entity(_))))
        .or(cands.first())
        .map(|c| match &c.item {
            Item::Word(i) => ont.glossary[*i].means.clone(),
            Item::Row { entity, .. } => entity.clone(),
            Item::Action(n) | Item::Entity(n) | Item::Guard(n) | Item::Metric(n) | Item::Function(n) | Item::Source(n) | Item::Area(n) => n.clone(),
        });
    if let Some(t) = &top {
        more.push(format!("describe({})", json!(t)));
    }
    more.extend(area_call(sc, top_entity));

    let pre = format!("{} · for: \"{}\"   (", title(sc), shown_task(sc, task));
    // a task word nothing is named for is said, so a confident list doesn't hide it
    let unnamed_list = ranked.unnamed.join(", ");
    let unnamed_list = if sc.compact { cap(&unnamed_list, UNNAMED_SHOWN_COMPACT, 40) } else { cap(&unnamed_list, TASK_SHOWN, 120) };
    let unnamed = if ranked.unnamed.is_empty() { String::new() } else { format!("Nothing here is named for: {}\n", unnamed_list) };
    let post = with_past(sc, format!("{}\n{}\n", of_words(sc, max), unnamed));
    let mut frame = Frame::new(sc, pre, post, max, more);
    if sc.compact {
        frame.top_action = top_action.cloned();
    }
    let frame = fit_frame(frame, max);
    let secs = vec![
        Sec::new("Rows", false),
        Sec::new("Actions", false),
        Sec::new("Entities", false),
        Sec::new("Metrics", false),
        Sec::new("Rules", false),
        Sec::new("Words", true),
        Sec::new("Functions", false),
        Sec::new("Sources", false),
    ];
    let mut d = Draft::new(sc, frame, secs, max, ceiling);
    let (early, mut late): (Vec<Cand>, Vec<Cand>) = cands.into_iter().partition(|c| c.tier <= 3);
    d.fill(&early);
    // the rows the task names that aren't shown: counted under the last one shown, with the call
    // that lists them (#69)
    d.rows_more();

    // the warnings a shown hit runs, one hop from it at half its score: looked up now, for what
    // is shown, rather than for every hit
    let hit_score: HashMap<&Item, u32> = early.iter().filter(|c| c.hit > 0).map(|c| (&c.item, c.hit)).collect();
    let mut extra: HashMap<Item, u32> = HashMap::new();
    for e in d.secs[ACT].entries.iter().chain(&d.secs[ENT].entries) {
        let (Some(&s), Item::Action(n) | Item::Entity(n)) = (hit_score.get(&e.item), &e.item) else { continue };
        for c in sc.memo.rules(n).iter().filter(|c| c.severity != Severity::Block) {
            let g = Item::Guard(c.id.clone());
            if sc.has.contains(&g) && (s / 2) * 4 >= ranked.best {
                let x = extra.entry(g).or_insert(0);
                *x = (*x).max(s / 2);
            }
        }
    }
    for c in late.iter_mut() {
        if let Some(s) = extra.remove(&c.item) {
            c.score = c.score.max(s);
        }
    }
    late.extend(extra.into_iter().map(|(item, score)| {
        let order = match &item {
            Item::Guard(id) => ont.constraints.get_index_of(id).unwrap_or(usize::MAX),
            _ => usize::MAX,
        };
        Cand { item, tier: 4, score, hit: 0, order }
    }));
    sort_cands(&mut late);
    // a rule that goes on a line of its own and whose action or entity comes later moves up under
    // it then (`add_action`, `add_entity`), written in full there
    d.fill(&late);
    d.render()
}

/// After this many items of one tier in a row that don't fit, the rest of the tier is passed
/// over: they are much the same size, and walking thousands of them is what made a large space
/// slow. A later tier's smaller items still get their turn.
const MISSES: usize = 50;

impl Draft<'_, '_> {
    /// Each candidate in turn, until nothing more fits.
    fn fill(&mut self, cands: &[Cand]) {
        let (mut tier, mut misses) = (0, 0);
        for c in cands {
            if c.tier != tier {
                (tier, misses) = (c.tier, 0);
            }
            if misses >= MISSES || self.shown.contains(&c.item) {
                continue;
            }
            // compact: once an action doesn't fit, a lower one never stands in for it (#37)
            let action = matches!(c.item, Item::Action(_));
            if action && self.actions_stopped {
                continue;
            }
            if self.full() {
                break;
            }
            self.add_item(&c.item);
            let shown = self.shown.contains(&c.item);
            if action && !shown && self.sc.compact {
                self.actions_stopped = true;
            }
            misses = if shown { 0 } else { misses + 1 };
        }
    }
}

impl Draft<'_, '_> {
    fn add_item(&mut self, item: &Item) {
        let ont = self.sc.ont;
        match item {
            Item::Action(n) => self.add_action(n),
            Item::Entity(n) => self.add_entity(n),
            Item::Guard(_) => self.place_guard(item),
            Item::Word(i) => {
                self.try_add(WORDS, item.clone(), vec![word_entry(ont, *i)], Vec::new(), Vec::new());
            }
            Item::Metric(n) => {
                if let Some(m) = ont.metrics.get(n) {
                    self.try_add(METRICS, item.clone(), vec![metric_entry(ont, m)], Vec::new(), Vec::new());
                }
            }
            Item::Function(n) => {
                if let Some(f) = ont.functions.get(n) {
                    self.try_add(FUNCTIONS, item.clone(), vec![function_entry(f)], Vec::new(), Vec::new());
                }
            }
            Item::Source(n) => {
                if let Some(s) = ont.sources.get(n) {
                    self.try_add(SOURCES, item.clone(), vec![source_entry(self.sc, s)], Vec::new(), Vec::new());
                }
            }
            Item::Area(_) => {}
            Item::Row { .. } => self.add_row(item),
        }
    }

    /// A row the task names (#69), as much of it as fits: its first line with its short fields and
    /// up to two long fields under it, then fewer long fields, then the first line alone, then its
    /// key and name. Compact (#37), its key and name only.
    fn add_row(&mut self, item: &Item) {
        let Item::Row { entity, key } = item else { return };
        let Some(h) = self.sc.rows.iter().find(|h| h.entity == *entity && h.key == *key) else { return };
        let ont = self.sc.ont;
        let tries: Vec<Vec<String>> = if self.sc.compact { vec![row_lines(ont, h, false, 0)] } else { vec![row_lines(ont, h, true, ROW_LONG), row_lines(ont, h, true, 1), row_lines(ont, h, true, 0), row_lines(ont, h, false, 0)] };
        let mut tried: Vec<Vec<String>> = Vec::new();
        for lines in tries {
            if tried.contains(&lines) {
                continue;
            }
            if self.try_add(ROWS, item.clone(), lines.clone(), Vec::new(), Vec::new()) {
                return;
            }
            tried.push(lines);
        }
    }

    /// `and 2 more rows: instances(type="Routine")` under the last row shown, when the task names
    /// more rows than are shown and it fits; `Left out:` counts them either way.
    fn rows_more(&mut self) {
        let sc = self.sc;
        let shown = self.secs[ROWS].entries.len();
        let left = sc.rows_total.saturating_sub(shown);
        if shown == 0 || left == 0 {
            return;
        }
        let mut by: IndexMap<String, usize> = IndexMap::new();
        for h in sc.rows.iter().filter(|h| !self.shown.contains(&h.item())) {
            *by.entry(h.entity.clone()).or_default() += 1;
        }
        for (e, n) in &sc.rows_more {
            *by.entry(e.clone()).or_default() += n;
        }
        let calls: Vec<String> = by.keys().take(2).map(|e| format!("instances(type={})", json!(e))).collect();
        let etc = if by.len() > 2 { ", …" } else { "" };
        let i = shown - 1;
        let e = &self.secs[ROWS].entries[i];
        let mut lines = e.lines.clone();
        lines.push(format!("and {} more {}: {}{}", left, if left == 1 { "row" } else { "rows" }, calls.join(", "), etc));
        let item = e.item.clone();
        self.try_set_lines(ROWS, i, lines, item);
    }

    /// An action never goes in alone: in full with its blocking rules, or with their count and the
    /// call that lists them, or not at all; and the warnings it runs that aren't shown are counted
    /// on its last line.
    fn add_action(&mut self, name: &str) {
        let (ont, sc) = (self.sc.ont, self.sc);
        let Some(a) = ont.action(name) else { return };
        let item = Item::Action(a.name.clone());
        let head = action_head(a, sc.compact);
        // the least it can be, its head and `checks: 0 blocking`, before its check is planned
        let (hw, hb) = self.secs[ACT].entry_size(&head);
        if !self.could_fit(ACT, hw + 3, hb + 23, &item) {
            return;
        }
        let all = sc.memo.rules(&a.name);
        let blocking: Vec<&Constraint> = all.iter().copied().filter(|c| c.severity == Severity::Block).collect();
        // rules of its already on lines of their own move up under it, written in full there
        let in_rules = self.in_rules();
        let (moved_warnings, warnings): (Vec<&Constraint>, Vec<&Constraint>) = all.iter().copied().filter(|c| c.severity != Severity::Block).partition(|c| in_rules.contains_key(&c.id));
        let warn_lines: Vec<String> = moved_warnings.iter().map(|c| format!("{}{}", CHECKS_CONT, rule_text(ont, c, true))).collect();
        let warn_moving: Vec<usize> = moved_warnings.iter().map(|c| in_rules[&c.id]).collect();
        let rest: Vec<String> = warnings.iter().map(|c| c.id.clone()).collect();
        let tail = rest_line(ont, &a.name, &warnings);
        let ids: Vec<Item> = blocking.iter().map(|r| Item::Guard(r.id.clone())).collect();
        let mut lines = head.clone();
        lines.extend(rule_lines(ont, &blocking, &|id| self.shown.contains(&Item::Guard(id.to_string())) && !in_rules.contains_key(id), "checks", CHECKS_CONT));
        if blocking.is_empty() {
            lines.push("  checks: 0 blocking".to_string());
        }
        lines.extend(warn_lines.iter().cloned());
        lines.extend(tail.clone());
        let mut moving = warn_moving.clone();
        moving.extend(blocking.iter().filter_map(|c| in_rules.get(&c.id).copied()));
        let mut added = self.try_add_moving(ACT, item.clone(), lines, ids, rest.clone(), &moving);
        if !added && !blocking.is_empty() {
            // counted, its blocking rules stay where they are: only its warnings move up
            let mut lines = head;
            lines.push(counted(ont, "checks", &blocking, &a.name));
            lines.extend(warn_lines);
            lines.extend(tail);
            added = self.try_add_moving(ACT, item, lines, Vec::new(), rest, &warn_moving);
        }
        if added {
            let idx = self.secs[ACT].entries.len() - 1;
            for c in all.iter() {
                self.runs.entry(c.id.clone()).or_insert(idx);
            }
        }
    }

    /// An entity with the blocking rules on it, or with their count and the call that lists them.
    fn add_entity(&mut self, name: &str) {
        let (ont, sc) = (self.sc.ont, self.sc);
        let Some(t) = ont.types.get(name) else { return };
        let item = Item::Entity(t.name.clone());
        let line = entity_line(ont, t);
        let (lw, lb) = self.secs[ENT].entry_size(std::slice::from_ref(&line));
        if !self.could_fit(ENT, lw, lb, &item) {
            return;
        }
        let rules = sc.memo.blocking(&t.name);
        let ids: Vec<Item> = rules.iter().map(|r| Item::Guard(r.id.clone())).collect();
        // its blocking rules already on lines of their own move up under it
        let in_rules = self.in_rules();
        let moving: Vec<usize> = rules.iter().filter_map(|c| in_rules.get(&c.id).copied()).collect();
        let mut lines = vec![line.clone()];
        lines.extend(rule_lines(ont, &rules, &|id| self.shown.contains(&Item::Guard(id.to_string())) && !in_rules.contains_key(id), "rules", RULES_CONT));
        if !self.try_add_moving(ENT, item.clone(), lines, ids, Vec::new(), &moving) && !rules.is_empty() {
            self.try_add(ENT, item, vec![line, counted(ont, "rules", &rules, &t.name)], Vec::new(), Vec::new());
        }
    }

    /// A guardrail on its own: a warning under the shown action that runs it; a blocking rule a
    /// shown action runs nowhere else (it is there already, or counted with the call that lists
    /// it, and a line of its own would contradict "not shown"); anything else under Rules.
    fn place_guard(&mut self, item: &Item) {
        let ont = self.sc.ont;
        let Item::Guard(id) = item else { return };
        let Some(g) = ont.constraint(id) else { return };
        if self.shown.contains(item) {
            return;
        }
        match (self.runs.get(id).copied(), g.severity) {
            (Some(_), Severity::Block) => {}
            (Some(i), _) => self.attach_warning(i, g),
            (None, _) => {
                self.try_add(RULES, item.clone(), vec![rule_alone(ont, g)], Vec::new(), Vec::new());
            }
        }
    }

    /// A warning under action entry `i`, before the line that counts the ones still unshown.
    fn attach_warning(&mut self, i: usize, g: &Constraint) {
        let ont = self.sc.ont;
        let e = &self.secs[ACT].entries[i];
        let Item::Action(name) = &e.item else { return };
        let mut lines = e.lines.clone();
        if !e.rest.is_empty() {
            lines.pop();
        }
        lines.push(format!("{}{}", CHECKS_CONT, rule_text(ont, g, true)));
        let rest: Vec<String> = e.rest.iter().filter(|id| **id != g.id).cloned().collect();
        let left: Vec<&Constraint> = rest.iter().filter_map(|id| ont.constraint(id)).collect();
        lines.extend(rest_line(ont, name, &left));
        if self.try_set_lines(ACT, i, lines, Item::Guard(g.id.clone())) {
            self.secs[ACT].entries[i].rest = rest;
        }
    }
}

/// No task, or a task that matches nothing (or only in descriptions): the whole space (or area)
/// cut to the budget by importance. Actions with who approves them, then the blocking rules, then
/// the areas. `lead` is the task and how it failed ("matches", "is named for").
fn short_summary(sc: &Scope, lead: Option<(&str, &str)>, max: usize, ceiling: usize) -> String {
    let ont = sc.ont;
    let mut more = vec![format!("summary(task={})", json!("…"))];
    match &sc.area {
        Some(a) => more.push(format!("summary(area={})", json!(a))),
        None if sc.areas.len() > 1 => {
            // the area with the most entities (the first of them on a tie)
            let mut best: Option<&(String, Vec<&TypeDef>)> = None;
            for g in &sc.areas {
                if best.is_none_or(|b| g.1.len() > b.1.len()) {
                    best = Some(g);
                }
            }
            if let Some((a, _)) = best {
                more.push(format!("summary(area={})", json!(a)));
            }
        }
        None => {}
    }
    if let Some(t) = sc.most_linked(&sc.types, 1).first() {
        more.push(format!("describe({})", json!(t.name)));
    }

    let (pre, post) = match lead {
        // compact (#37): no counts line, and one sentence for a task that matches nothing
        None if sc.compact => (format!("{} · short summary   (", title(sc)), format!("{}\n\n", of_words(sc, max))),
        Some((t, _)) if sc.compact => {
            let whole = match &sc.area {
                Some(a) => format!("all of {}", cap(a, AREA_SHOWN_COMPACT, 40)),
                None => "the whole space".to_string(),
            };
            (format!("{} · for: \"{}\"   (", title(sc), shown_task(sc, t)), format!("{}\nNothing matches; this is {}.\n\n", of_words(sc, max), whole))
        }
        None => (format!("{} · short summary   (", title(sc)), format!(" of {} words)\n{}\n\n", max, sc.counts_line())),
        Some((t, how)) => {
            let shown_task = cap(t, TASK_SHOWN, 120);
            let whole = match &sc.area {
                Some(a) => format!("the whole of {}", a),
                None => "the whole space".to_string(),
            };
            (
                format!("{} · for: \"{}\"   (", title(sc), shown_task),
                format!(" of {} words)\nNothing here {} \"{}\". This is {}, cut to {} words.\n\n{}\n\n", max, how, shown_task, whole, max, sc.counts_line()),
            )
        }
    };
    let post = with_past(sc, post);
    let frame = fit_frame(Frame::new(sc, pre, post, max, more), max);
    let secs = vec![Sec::new("Actions (approval)", false), Sec::new("Blocking rules", true), Sec::new("Areas", false)];
    let mut d = Draft::new(sc, frame, secs, max, ceiling);
    // each part in turn until nothing more fits, passing over the rest of a part after MISSES
    // items in a row that don't
    let mut misses = 0;
    for a in &sc.actions {
        if misses >= MISSES || d.full() {
            break;
        }
        let item = Item::Action(a.name.clone());
        let base = format!("{} ({})", a.name, approval(a));
        // counting its rules plans its whole check: only for an action that could still fit
        if !d.could_fit(0, word_count(&base), base.len() + 3, &item) {
            misses += 1;
            continue;
        }
        // an action is never shown freer than it is: its line counts its blocking rules
        let count = match sc.memo.blocking(&a.name).len() {
            0 => String::new(),
            1 => ", 1 blocking rule".to_string(),
            n => format!(", {} blocking rules", n),
        };
        misses = if d.try_add(0, item, vec![format!("{}{}", base, count)], Vec::new(), Vec::new()) { 0 } else { misses + 1 };
    }
    let mut blocks: Vec<&Constraint> = sc.guards.iter().copied().filter(|c| c.severity == Severity::Block).collect();
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    misses = 0;
    for c in blocks {
        if misses >= MISSES || d.full() {
            break;
        }
        let added = d.try_add(1, Item::Guard(c.id.clone()), vec![format!("{}{} {}", c.id, unverified(ont, TKind::Guardrail, &c.id), one_line(&c.name))], Vec::new(), Vec::new());
        misses = if added { 0 } else { misses + 1 };
    }
    misses = 0;
    for (area, list) in &sc.areas {
        if misses >= MISSES || d.full() {
            break;
        }
        let best = sc.most_linked(list, AREA_NAMES);
        let names: Vec<&str> = best.iter().map(|t| t.name.as_str()).collect();
        let also: Vec<Item> = best.iter().map(|t| Item::Entity(t.name.clone())).collect();
        let item = Item::Area(area.clone());
        let added = d.try_add(2, item.clone(), vec![format!("{} ({}): {}", area, list.len(), names.join(", "))], also, Vec::new()) || d.try_add(2, item, vec![format!("{} ({})", area, list.len())], Vec::new(), Vec::new());
        misses = if added { 0 } else { misses + 1 };
    }
    d.render()
}

/// The header's "Past review" line (preview `review-by@1`, #77), before the blank line that ends
/// the header: the review dates past among what is in scope (the area asked, or the whole space),
/// at most five named, two when compact. Counted in the header's words, as the rest of it is.
fn with_past(sc: &Scope, post: String) -> String {
    if !crate::review_dates::is_on(sc.ont) {
        return post;
    }
    let past = crate::review_dates::past(sc.ont);
    if past.is_empty() {
        return post;
    }
    let past = if sc.area.is_some() {
        let mut tops: HashSet<(&'static str, String)> = HashSet::new();
        tops.extend(sc.types.iter().map(|t| ("entity", t.name.clone())));
        tops.extend(sc.guards.iter().map(|c| ("guardrail", c.id.clone())));
        tops.extend(sc.actions.iter().map(|a| ("action", a.name.clone())));
        tops.extend(sc.metrics.iter().map(|m| ("metric", m.name.clone())));
        tops.extend(sc.functions.iter().map(|f| ("function", f.name.clone())));
        tops.extend(sc.words.iter().map(|i| ("word", sc.ont.glossary[*i].term.clone())));
        crate::review_dates::within(&past, &tops)
    } else {
        past
    };
    let Some(line) = crate::review_dates::line(&past, if sc.compact { 2 } else { 5 }) else { return post };
    match post.strip_suffix('\n') {
        Some(head) if head.ends_with('\n') => format!("{}{}\n\n", head, line),
        _ => format!("{}{}\n", post, line),
    }
}

/// A header and footer longer than the budget (only a space with a very long name, or areas with
/// very long names, could do it) give up their calls for more, all but the first.
fn fit_frame(mut frame: Frame, max: usize) -> Frame {
    let over = |f: &Frame| f.head_w + word_count(&f.footer(&Tally::default())) > max;
    while frame.more.len() > 1 && over(&frame) {
        frame.more.pop();
    }
    // compact, the line about a top action that didn't fit goes before the frame passes the budget
    if frame.top_action.is_some() && over(&frame) {
        frame.top_action = None;
    }
    frame
}

// ---------- the rows a task names (#69) ----------

/// One row the task names: its entity, its key, the task's words its key or name holds (by their
/// place in the task's words), and the row as the caller may read it.
#[derive(Debug, Clone)]
struct RowHit {
    entity: String,
    key: String,
    words: Vec<usize>,
    rec: Record,
}

impl RowHit {
    fn item(&self) -> Item {
        Item::Row { entity: self.entity.clone(), key: self.key.clone() }
    }
}

/// A value as a row's line writes it: text as written, a number or a yes/no as JSON says it, a
/// list or a map as compact JSON; on one line, with no control or direction characters. `None` for
/// an empty value.
fn value_text(v: &Json) -> Option<String> {
    let t = match v {
        Json::Null => return None,
        Json::String(s) => s.clone(),
        // a number field reads as a float: 75, not 75.0
        Json::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    };
    let t = one_line(&clean(&t));
    (!t.is_empty()).then_some(t)
}

/// The value of the field called `name` in a row, the name's capitals ignored.
fn field<'r>(rec: &'r Record, name: &str) -> Option<(&'r String, &'r Json)> {
    rec.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))
}

/// A row's key as `instances(type, key)` finds it: a composite key's values joined with `|`, else
/// its key field, else its `id` or `name`.
fn row_key(t: &TypeDef, rec: &Record) -> Option<String> {
    if t.composite_key() {
        let k = crate::rules::composite_key_of(rec, t);
        return (!k.trim_matches('|').is_empty()).then_some(k);
    }
    t.key_property().into_iter().chain(["id".to_string(), "name".to_string()]).find_map(|f| field(rec, &f).and_then(|(_, v)| value_text(v)))
}

/// Which of the task's words name a definition in scope, by its name (an action, entity, word,
/// guardrail, metric, function or source, as the caller reads it): such a word is about that
/// definition, so it names no row. "order" in "refund an order" is the entity Order and the action
/// refund_order, not a promotion called "Welcome 20% off your first order".
fn named_by_definitions(sc: &Scope, words: &[String]) -> Vec<bool> {
    let ont = sc.ont;
    let mut names: Vec<&str> = Vec::new();
    names.extend(sc.actions.iter().map(|a| a.name.as_str()));
    names.extend(sc.types.iter().map(|t| t.name.as_str()));
    names.extend(sc.words.iter().map(|&i| ont.glossary[i].term.as_str()));
    names.extend(sc.guards.iter().flat_map(|c| [c.id.as_str(), c.name.as_str()]));
    names.extend(sc.metrics.iter().map(|m| m.name.as_str()));
    names.extend(sc.functions.iter().map(|f| f.name.as_str()));
    names.extend(sc.sources.iter().map(|s| s.connection.as_str()));
    let mut out = vec![false; words.len()];
    for n in names {
        for t in text_words(&ont.seen(n)) {
            for (i, w) in words.iter().enumerate() {
                out[i] |= word_match(w, &t);
            }
        }
        if out.iter().all(|x| *x) {
            break;
        }
    }
    out
}

/// The rows the task names: for each entity in scope whose rows are read here (as `instances`
/// reads them: inline, csv and Markdown notes, parquet and duckdb with the feature), each row whose
/// key, `name`, `title` or `id` holds one of the task's words as a whole word, capitals ignored.
/// A row is read as the caller may read it before anything else is done with it: the columns of a
/// private field and a private link out (the public view's `hidden_columns`, the same keys
/// `private::hidden_keys` gives `instances`; csv rows keep columns no field declares, so a public
/// view alone hides none), then personal and restricted values masked (`data::mask_rows`). So a
/// hidden or masked value is never matched, and never shown. A kind that picks its parent's rows
/// and a parent whose rows are its kinds' are passed over (the row is matched once, by the entity
/// that holds it), and so are sample rows, which are not the real ones. Only the task's words that
/// name no definition are matched (`named_by_definitions`); when every word names one, no row is
/// read. Of the rows that match, those holding the most task words are kept (a row holding fewer
/// is a weaker match, left out and not counted), in the files' order; the first `MAX_ROWS` are
/// kept and the rest counted by entity. An entity with more than `MAX_SEARCHED` rows is not read
/// (its name is returned, and `Left out:` says so), so a summary stays quick beside a large file.
fn named_rows(sc: &Scope, data: &DataLayer, words: &[String]) -> (Vec<RowHit>, Vec<(String, usize)>, Vec<String>) {
    let ont = sc.ont;
    let defined = named_by_definitions(sc, words);
    if defined.iter().all(|d| *d) {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let mut all: Vec<RowHit> = Vec::new();
    let mut big: Vec<String> = Vec::new();
    for t in &sc.types {
        if t.is_where_kind() || t.rows_are_kinds() || !data.is_local(t) || data.sample_note(&t.name).is_some() {
            continue;
        }
        // a large file is not read for a summary: it says so instead (`unsearched`)
        if data.rows_over(t, MAX_SEARCHED) {
            big.push(ont.seen(&t.name).to_string());
            continue;
        }
        let Ok(mut rows) = data.instances(&t.name) else { continue };
        if let Some(hidden) = ont.hidden_columns.get(&t.name) {
            crate::private::strip_keys(&mut rows, hidden);
        }
        crate::data::mask_rows(ont, &t.name, &mut rows);
        let mut seen: HashSet<String> = HashSet::new();
        for rec in rows {
            let Some(key) = row_key(t, &rec) else { continue };
            if !seen.insert(key.to_lowercase()) {
                continue;
            }
            let mut texts: Vec<String> = vec![key.clone()];
            for f in ["name", "title", "id"] {
                if let Some(v) = field(&rec, f).and_then(|(_, v)| value_text(v)) {
                    if !texts.contains(&v) {
                        texts.push(v);
                    }
                }
            }
            let have: Vec<String> = texts.iter().flat_map(|x| text_words(x)).collect();
            let hit: Vec<usize> = words.iter().enumerate().filter(|(i, w)| !defined[*i] && have.iter().any(|h| h == *w)).map(|(i, _)| i).collect();
            if !hit.is_empty() {
                all.push(RowHit { entity: t.name.clone(), key, words: hit, rec });
            }
        }
    }
    // the rows holding the most task words, in the files' order
    let most = all.iter().map(|h| h.words.len()).max().unwrap_or(0);
    all.retain(|h| h.words.len() == most);
    let rest = all.split_off(all.len().min(MAX_ROWS));
    let mut more: Vec<(String, usize)> = Vec::new();
    for h in rest {
        match more.iter_mut().find(|(e, _)| *e == h.entity) {
            Some((_, n)) => *n += 1,
            None => more.push((h.entity, 1)),
        }
    }
    (all, more, big)
}

/// The entities whose rows a task's words were not looked for in, being over `MAX_SEARCHED`
/// rows: "the rows of Product, over 10,000, which a summary doesn't search".
fn unsearched(big: &[String]) -> Option<String> {
    let names = match big {
        [] => return None,
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {}", init.join(", "), last),
    };
    let each = if big.len() > 1 { " each" } else { "" };
    Some(format!("the rows of {}, over {}{}, which a summary doesn't search", names, grouped(MAX_SEARCHED), each))
}

/// A row's lines: `Routine restock-report: Restock report · schedule: every Monday 8am`, its key,
/// its name (or title), then with `short` up to `ROW_SHORT` short fields in the entity's order;
/// and up to `long` long fields on lines of their own (`  steps: 1. Export low stock. …`), each cut
/// at a word near `LONG_CHARS`. Only the fields the entity (or a parent of it) declares are shown:
/// a column no field names is not part of the ontology.
fn row_lines(ont: &Ontology, h: &RowHit, short: bool, long: usize) -> Vec<String> {
    let Some(t) = ont.type_(&h.entity) else { return Vec::new() };
    let mut declared: Vec<String> = Vec::new();
    for n in ont.self_and_ancestors(&t.name) {
        if let Some(x) = ont.types.get(&n) {
            declared.extend(x.properties.keys().map(|k| k.to_lowercase()));
        }
    }
    let keys: Vec<String> = t.key_properties().iter().map(|k| k.to_lowercase()).collect();
    let name = ["name", "title"].iter().find_map(|f| field(&h.rec, f).filter(|(k, _)| !keys.contains(&k.to_lowercase())).and_then(|(k, v)| value_text(v).map(|v| (k.to_lowercase(), v))));
    let mut shorts: Vec<String> = Vec::new();
    let mut longs: Vec<String> = Vec::new();
    for (k, v) in &h.rec {
        let low = k.to_lowercase();
        if keys.contains(&low) || name.as_ref().is_some_and(|(n, _)| *n == low) || !declared.contains(&low) {
            continue;
        }
        let Some(text) = value_text(v) else { continue };
        if text.chars().count() < SHORT_CHARS {
            if short && shorts.len() < ROW_SHORT {
                shorts.push(format!("{}: {}", k, text));
            }
        } else if longs.len() < long {
            longs.push(format!("  {}: {}", k, cut_at_word(&text, LONG_CHARS)));
        }
    }
    let mut parts: Vec<String> = name.map(|(_, n)| cap(&n, BRIEF, 80)).into_iter().collect();
    parts.extend(shorts);
    let head = format!("{} {}", t.name, cap(&one_line(&clean(&h.key)), BRIEF, 80));
    let mut lines = vec![if parts.is_empty() { head } else { format!("{}: {}", head, parts.join(" · ")) }];
    lines.extend(longs);
    lines
}

/// At most about `max` characters of `s`, cut at the last word that fits, with "…" when cut.
fn cut_at_word(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    let cut = match head.rfind(char::is_whitespace) {
        Some(i) if i > 0 => &head[..i],
        _ => head.as_str(),
    };
    format!("{}…", cut.trim_end())
}

// ---------- how each thing is written ----------

/// " [UNVERIFIED]" for a definition graded proposed (nobody has reviewed it), as `summary` marks it.
fn unverified(ont: &Ontology, k: TKind, name: &str) -> &'static str {
    if is_proposed(ont, k, name) {
        " [UNVERIFIED]"
    } else {
        ""
    }
}

fn is_proposed(ont: &Ontology, k: TKind, name: &str) -> bool {
    ont.graded.has_file && ont.grade_of(k, name).grade == Some(Grade::Proposed)
}

fn approval(a: &ActionDef) -> String {
    // "by amount" for a list that picks by its inputs (format 5, M7); the name for one entry
    let w = one_line(&crate::approvals::summary_words(a));
    if w.is_empty() {
        "none".to_string()
    } else {
        w
    }
}

/// `refund_order(order: Order, rma: Return)` and `  approval: Support Lead`; compact (#37), the
/// inputs' names alone: `refund_order(order, rma)`.
fn action_head(a: &ActionDef, compact: bool) -> Vec<String> {
    let inputs: Vec<String> = a.inputs.iter().map(|(k, v)| if compact { k.to_string() } else { format!("{}: {}", k, v) }).collect();
    vec![format!("{}({})", a.name, inputs.join(", ")), format!("  approval: {}", approval(a))]
}

/// `RT-001 (block) 30-day return window`; by its id alone (`RT-001 (block)`) when it is written
/// elsewhere in the answer. A proposed rule keeps its mark either way.
fn rule_text(ont: &Ontology, c: &Constraint, full: bool) -> String {
    let mark = unverified(ont, TKind::Guardrail, &c.id);
    if full {
        format!("{} ({}){} {}", c.id, c.severity, mark, one_line(&c.name))
    } else {
        format!("{} ({}){}", c.id, c.severity, mark)
    }
}

/// A rule on its own line, with what it applies to: `PR-005 (block, discounted_by) First-order codes only`.
fn rule_alone(ont: &Ontology, c: &Constraint) -> String {
    format!("{} ({}, {}){} {}", c.id, c.severity, c.applies_to, unverified(ont, TKind::Guardrail, &c.id), one_line(&c.name))
}

/// The rules under an action (`checks:`) or an entity (`rules:`), one a line, the ids lined up;
/// a rule `written` elsewhere in the answer by its id alone.
fn rule_lines(ont: &Ontology, rules: &[&Constraint], written: &dyn Fn(&str) -> bool, label: &str, cont: &str) -> Vec<String> {
    rules
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let text = rule_text(ont, c, !written(&c.id));
            if i == 0 {
                format!("  {}: {}", label, text)
            } else {
                format!("{}{}", cont, text)
            }
        })
        .collect()
}

/// `  checks: 7 blocking, 1 unverified, not shown: constraints_for("ship_parcel")`: rules counted
/// and not shown keep their mark, as a count.
fn counted(ont: &Ontology, label: &str, rules: &[&Constraint], name: &str) -> String {
    format!("  {}: {} blocking{}, not shown: constraints_for({})", label, rules.len(), unverified_count(ont, rules), json!(name))
}

/// `  +2 warnings: constraints_for("refund_order")`: the warnings an action runs that its lines
/// don't show, so its `checks:` never reads as complete when it isn't. None when all are shown.
fn rest_line(ont: &Ontology, name: &str, rest: &[&Constraint]) -> Option<String> {
    match rest.len() {
        0 => None,
        n => Some(format!("  +{} warning{}{}: constraints_for({})", n, if n == 1 { "" } else { "s" }, unverified_count(ont, rest), json!(name))),
    }
}

/// ", 1 unverified" for the rules among these graded proposed, or nothing.
fn unverified_count(ont: &Ontology, rules: &[&Constraint]) -> String {
    match rules.iter().filter(|c| is_proposed(ont, TKind::Guardrail, &c.id)).count() {
        0 => String::new(),
        n => format!(", {} unverified", n),
    }
}

/// `Order: One checkout. key order_id. links: Customer, PaymentMethod · binding unverified`.
fn entity_line(ont: &Ontology, t: &TypeDef) -> String {
    let mut name = t.name.clone();
    if let Some(p) = &t.parent {
        name.push_str(&format!(" (a kind of {})", p));
    }
    let mut parts: Vec<String> = Vec::new();
    let d = brief(&t.description, BRIEF);
    if !d.is_empty() {
        parts.push(d);
    }
    let keys = t.key_properties();
    if !keys.is_empty() {
        parts.push(format!("key {}", keys.join(", ")));
    }
    let mut linked: Vec<&str> = Vec::new();
    for other in ont.outgoing(&t.name).into_iter().map(|r| r.to.as_str()).chain(ont.incoming(&t.name).into_iter().map(|r| r.from.as_str())) {
        if other != t.name && !linked.contains(&other) {
            linked.push(other);
        }
    }
    if !linked.is_empty() {
        let more = if linked.len() > LINKS_SHOWN { format!(" (+{})", linked.len() - LINKS_SHOWN) } else { String::new() };
        parts.push(format!("links: {}{}", linked[..linked.len().min(LINKS_SHOWN)].join(", "), more));
    }
    let mut line = if parts.is_empty() { name } else { format!("{}: {}", name, sentences(&parts)) };
    if is_proposed(ont, TKind::Binding, &t.name) {
        line.push_str(" · binding unverified");
    }
    // the description that would have said so is cut to its first sentence
    if !t.masked_fields().is_empty() {
        line.push_str(" · personal fields");
    }
    if t.source.as_ref().and_then(|b| ont.sources.get(&b.connection)).is_some_and(|s| crate::learn::is_from_user(&s.kind)) {
        line.push_str(" · [file from the user]");
    }
    line
}

/// `"basket" -> Order`, with where the word means it and its mark.
fn word_entry(ont: &Ontology, i: usize) -> String {
    let g = &ont.glossary[i];
    let scope = g.scope.as_deref().map(|s| format!(" (in {})", s.trim())).unwrap_or_default();
    format!("\"{}\" -> {}{}{}", one_line(&g.term), g.means, scope, unverified(ont, TKind::Term, &g.term))
}

/// `success (per day) [transactional]: The one number the business is run on: paid orders`.
fn metric_entry(ont: &Ontology, m: &MetricDef) -> String {
    let mut tags: Vec<String> = Ontology::basis_words(m).into_iter().collect();
    if is_proposed(ont, TKind::Metric, &m.name) {
        tags.push("UNVERIFIED".to_string());
    }
    let grain = if m.grain.is_empty() { String::new() } else { format!(" (per {})", m.grain.words()) };
    let tags = if tags.is_empty() { String::new() } else { format!(" [{}]", tags.join(" · ")) };
    with_brief(format!("{}{}{}", m.name, grain, tags), &m.description)
}

/// `forecast_success(study_id: string) → forecast: json: Projects revenue …`.
fn function_entry(f: &FunctionDef) -> String {
    let io = |m: &indexmap::IndexMap<String, String>| m.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ");
    let head = if f.outputs.is_empty() { format!("{}({})", f.name, io(&f.inputs)) } else { format!("{}({}) → {}", f.name, io(&f.inputs), io(&f.outputs)) };
    with_brief(head, &f.description)
}

/// `shop_files (csv): Product, Variant, …`: the entities in scope it feeds, or its description
/// when it feeds none.
fn source_entry(sc: &Scope, s: &SourceDef) -> String {
    let fed: Vec<&str> = sc.types.iter().filter(|t| t.source.as_ref().is_some_and(|b| b.connection == s.connection)).map(|t| t.name.as_str()).collect();
    let what = if fed.is_empty() {
        brief(&s.description, BRIEF)
    } else {
        let more = if fed.len() > LINKS_SHOWN { format!(" (+{})", fed.len() - LINKS_SHOWN) } else { String::new() };
        format!("{}{}", fed[..fed.len().min(LINKS_SHOWN)].join(", "), more)
    };
    let mut line = if what.is_empty() { format!("{} ({})", s.connection, s.kind) } else { format!("{} ({}): {}", s.connection, s.kind, what) };
    // a website: the account it is signed in as and how many pages, as the full summary says
    line.push_str(&crate::site::read(s).map(|x| crate::site::summary_tail(&x)).unwrap_or_default());
    // a system that isn't there yet says so, as every binding on it does
    if let Some(st) = s.status.as_deref().map(str::trim).filter(|st| !st.is_empty() && !st.eq_ignore_ascii_case("live")) {
        line.push_str(&format!(" · {}", st));
    }
    line
}

fn with_brief(head: String, description: &str) -> String {
    let d = brief(description, BRIEF);
    if d.is_empty() {
        head
    } else {
        format!("{}: {}", head, d)
    }
}

// ---------- small words ----------

/// Whitespace of any kind as one space.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A description's first sentence, at most `max` words (cut with "…"), with no full stop.
fn brief(text: &str, max: usize) -> String {
    let t = one_line(text);
    let first = match t.find(". ") {
        Some(i) => &t[..i],
        None => t.trim_end_matches('.'),
    };
    let words: Vec<&str> = first.split_whitespace().collect();
    if words.len() <= max {
        words.join(" ")
    } else {
        format!("{}…", words[..max].join(" "))
    }
}

/// Parts joined as sentences: ". " between them, or a space after one cut with "…".
fn sentences(parts: &[String]) -> String {
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.push_str(if out.ends_with('…') { " " } else { ". " });
        }
        out.push_str(p);
    }
    out
}

/// At most `words` words and about `chars` characters of `s`, with "…" when cut.
fn cap(s: &str, words: usize, chars: usize) -> String {
    let all: Vec<&str> = s.split_whitespace().collect();
    let mut out = all[..all.len().min(words)].join(" ");
    let mut cut = all.len() > words;
    if out.chars().count() > chars {
        out = out.chars().take(chars).collect::<String>().trim_end().to_string();
        cut = true;
    }
    if cut {
        out.push('…');
    }
    out
}

/// "1 link", "212 links", "3 entities" (as `ontology::plural`, which is private there).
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{TrustBook, TrustRecord};
    use std::path::{Path, PathBuf};

    /// The MCP's ceiling (`mcp::CEILING`).
    const CEIL: usize = 24 * 1024;

    /// The guardrails an action's check runs (or an entity's) that block, asked of the space
    /// itself rather than the memo.
    fn blocking_of<'o>(ont: &'o Ontology, name: &str) -> Vec<&'o Constraint> {
        ont.constraints_for(name).into_iter().filter(|c| c.severity == Severity::Block).collect()
    }

    fn folder(rel: &str) -> Ontology {
        Ontology::from_raw(crate::loader::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap())
    }

    /// A space written to a temp folder from (path, text) pairs.
    fn space(tag: &str, files: &[(&str, &str)]) -> (PathBuf, Ontology) {
        let d = std::env::temp_dir().join(format!("lorefile-task-unit-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        (d, ont)
    }

    fn answer(ont: &Ontology, area: Option<&str>, task: Option<&str>, max_words: Option<usize>) -> String {
        match summary(ont, &DataLayer::new(ont), &Ask { area, task, max_words, ..Default::default() }, CEIL) {
            Some(Ok(text)) => text,
            other => panic!("expected an answer for area {:?}, task {:?}, max {:?}: {:?}", area, task, max_words, other),
        }
    }

    /// The count the header states: `(412 of 500 words)`.
    fn stated(text: &str) -> (usize, usize) {
        let first = text.lines().next().unwrap();
        let tail = &first[first.rfind('(').unwrap() + 1..];
        let mut w = tail.split_whitespace();
        let n = w.next().unwrap().parse().unwrap();
        assert_eq!(w.next(), Some("of"), "{}", first);
        (n, w.next().unwrap().parse().unwrap())
    }

    /// Every action an answer shows comes with all its blocking rules, or with their count and the
    /// call that lists them; in the short summary, with their count. And a rule on a line of its
    /// own is one no shown action runs.
    fn assert_protected(ont: &Ontology, text: &str) {
        let lines: Vec<&str> = text.lines().collect();
        let shown: Vec<&str> = ont.actions.keys().filter(|a| text.contains(&format!("\n  {}(", a))).map(|a| a.as_str()).collect();
        let mut section = "";
        for (i, l) in lines.iter().enumerate() {
            if !l.is_empty() && !l.starts_with(' ') {
                section = l;
                continue;
            }
            // a rule on a line of its own: no shown action runs it, unless it is blocking and the
            // action counts its blocking rules without showing them
            if let Some(id) = l.split_whitespace().next().filter(|_| section == "Rules") {
                let block = ont.constraint(id).is_some_and(|c| c.severity == Severity::Block);
                for a in shown.iter().filter(|a| ont.constraints_for(a).iter().any(|c| c.id == id)) {
                    let counted = text.contains(&format!(", not shown: constraints_for({})", json!(a)));
                    assert!(block && counted, "{} is on its own line, but {} runs it:\n{}", id, a, text);
                }
            }
            for a in ont.actions.values() {
                let blocking = blocking_of(ont, &a.name);
                if section == "Actions" && l.starts_with(&format!("  {}(", a.name)) {
                    let block: Vec<&str> = lines[i + 1..].iter().take_while(|x| x.starts_with("    ")).copied().collect();
                    // `checks: 8 blocking[, 1 unverified], not shown: constraints_for("…")`
                    let (head, tail) = (format!("checks: {} blocking,", blocking.len()), format!(", not shown: constraints_for({})", json!(a.name)));
                    let unverified = blocking.iter().filter(|c| is_proposed(ont, TKind::Guardrail, &c.id)).count();
                    let compact = |x: &str| x.starts_with(&head) && x.ends_with(&tail) && (unverified > 0) == x.contains(" unverified,");
                    // every warning it runs is listed under it or counted on its last line
                    let warnings = ont.constraints_for(&a.name).iter().filter(|c| c.severity != Severity::Block).count();
                    let listed = block.iter().filter(|x| x.contains(" (warn)") || x.contains(" (info)")).count();
                    let counted: usize = block.iter().find_map(|x| x.trim().strip_prefix('+').and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse().ok())).unwrap_or(0);
                    assert_eq!(listed + counted, warnings, "{}'s warnings:\n{}", a.name, text);
                    if blocking.is_empty() {
                        assert!(block.iter().any(|x| x.trim() == "checks: 0 blocking"), "{} says it has no blocking rule:\n{}", a.name, text);
                    } else if !block.iter().any(|x| compact(x.trim())) {
                        for c in &blocking {
                            let at = format!("{} (block)", c.id);
                            assert!(block.iter().any(|x| x.trim().trim_start_matches("checks: ").starts_with(&at)), "{} is shown without {}:\n{}", a.name, c.id, text);
                        }
                    }
                }
                if section == "Actions (approval)" && l.starts_with(&format!("  {} (", a.name)) {
                    match blocking.len() {
                        0 => assert!(!l.contains("blocking rule"), "{}", l),
                        1 => assert!(l.ends_with(", 1 blocking rule"), "{}", l),
                        n => assert!(l.ends_with(&format!(", {} blocking rules", n)), "{}", l),
                    }
                }
            }
        }
    }

    /// Within both limits, a whole answer, and the header's count is the real one.
    fn assert_fits(text: &str, max: usize, ceiling: usize, what: &str) {
        let (n, of) = stated(text);
        assert_eq!(n, word_count(text), "{}: the header's count is not the real count:\n{}", what, text);
        assert_eq!(of, max, "{}", what);
        assert!(n <= max, "{}: {} words over a budget of {}:\n{}", what, n, max, text);
        assert!(text.len() <= ceiling, "{}: {} bytes over a ceiling of {}", what, text.len(), ceiling);
        let tail: Vec<&str> = text.trim_end().lines().rev().take(2).collect();
        assert!(tail[0].starts_with("More: ") && tail[1].starts_with("Left out: "), "{}: not a whole answer:\n{}", what, text);
    }

    #[test]
    fn with_neither_task_nor_max_words_the_caller_answers_as_today() {
        let ont = folder("examples/ecommerce");
        assert!(summary(&ont, &DataLayer::new(&ont), &Ask::default(), CEIL).is_none());
        assert!(summary(&ont, &DataLayer::new(&ont), &Ask { area: Some("Fulfilment"), ..Default::default() }, CEIL).is_none());
        assert!(summary(&ont, &DataLayer::new(&ont), &Ask { max_words: Some(300), ..Default::default() }, CEIL).is_some());
        assert!(summary(&ont, &DataLayer::new(&ont), &Ask { task: Some("refund"), ..Default::default() }, CEIL).is_some());
    }

    #[test]
    fn no_word_limit_written_as_the_largest_number_gives_everything_and_never_overflows() {
        // `usize::MAX` is how a library caller writes "no limit": a debug build once panicked adding
        // the slack to it, and a release build wrapped round and said less
        let ont = folder("examples/ecommerce");
        for task in [None, Some("refund an order")] {
            let all = answer(&ont, None, task, Some(usize::MAX));
            let big = answer(&ont, None, task, Some(1_000_000));
            assert_eq!(all.lines().skip(1).collect::<Vec<_>>(), big.lines().skip(1).collect::<Vec<_>>(), "{:?}", task);
            assert_eq!(stated(&all).1, usize::MAX);
        }
    }

    #[test]
    fn fifty_words_answer_and_an_empty_task_and_an_unknown_area_are_refused_in_words() {
        let ont = folder("examples/ecommerce");
        let refused = |a: Ask| match summary(&ont, &DataLayer::new(&ont), &a, CEIL) {
            Some(Err(e)) => e,
            other => panic!("expected a refusal: {:?}", other),
        };
        // 50 and 99 words answer now, compact (#37)
        assert_fits(&answer(&ont, None, None, Some(50)), 50, CEIL, "50 words");
        assert_fits(&answer(&ont, None, Some("refund"), Some(99)), 99, CEIL, "99 words");
        assert!(refused(Ask { task: Some("   "), ..Default::default() }).starts_with("task is empty"));
        assert!(refused(Ask { task: Some("   "), max_words: Some(50), ..Default::default() }).starts_with("task is empty"));
        assert_eq!(refused(Ask { area: Some("Nowhere"), task: Some("refund"), ..Default::default() }), ont.find_area("Nowhere").unwrap_err());
        assert_eq!(refused(Ask { area: Some("Nowhere"), max_words: Some(10), ..Default::default() }), ont.find_area("Nowhere").unwrap_err());
        assert_fits(&answer(&ont, None, None, Some(FULL_WORDS)), FULL_WORDS, CEIL, "100 words");
    }

    // --- a budget under 100 words (#37) ---

    #[test]
    fn a_budget_of_100_or_more_reads_as_before() {
        let ont = folder("examples/ecommerce");
        // 0.4.1's answer, byte for byte
        let was = "# lumen-ecommerce · for: \"refund an order\"   (99 of 100 words)\n\nActions\n  refund_order(order: Order, rma: Return, payment_method: PaymentMethod, customer: Customer)\n    approval: Support Lead and Risk, Risk, Support Lead or nobody, by customer.fraud_flag and rma.refund_amount_usd\n    checks: 7 blocking, not shown: constraints_for(\"refund_order\")\n    +2 warnings: constraints_for(\"refund_order\")\n  cancel_order(order: Order)\n    approval: nobody or Support Lead, by order.total_usd\n    checks: EC-001 (block) Only unshipped orders can be cancelled\n    +1 warning: constraints_for(\"cancel_order\")\nWords\n  \"chargeback refund\" -> refund_order\n\nLeft out: 12 entities, 3 actions, 21 blocking rules, 4 other rules, 9 words, 2 metrics, 2 functions, 6 sources, 4 areas, every field.\nMore: constraints_for(\"refund_order\"), describe(\"Order\"), summary(area=\"Customers & orders\")\n";
        assert_eq!(answer(&ont, None, Some("refund an order"), Some(100)), was);
        // one word less: the compact footer
        let text = answer(&ont, None, Some("refund an order"), Some(99));
        assert!(compact_left(text.lines().rev().nth(1).unwrap()).is_some(), "{}", text);
    }

    /// A compact `Left out:` line read back: (actions, the rest), from `Left out: 2 actions, 61
    /// more.`, `Left out: 1 action.` or `Left out: 63 more.`.
    fn compact_left(line: &str) -> Option<(usize, usize)> {
        let rest = line.strip_prefix("Left out: ")?.strip_suffix('.')?;
        let num = |s: &str| s.split_whitespace().next()?.parse::<usize>().ok();
        // "2 actions", then "3 matching rows" (#69), then "61 more", each only when it isn't 0
        let (mut actions, mut others, mut at) = (0, 0, 0);
        for part in rest.split(", ") {
            let n = num(part)?;
            let kind = if part.ends_with(" action") || part.ends_with(" actions") {
                0
            } else if part.ends_with(" matching row") || part.ends_with(" matching rows") {
                1
            } else if part.ends_with(" more") {
                2
            } else {
                return None;
            };
            if kind < at {
                return None;
            }
            at = kind + 1;
            if kind == 0 { actions = n } else { others += n }
        }
        Some((actions, others))
    }

    #[test]
    fn a_budget_under_40_is_answered_as_40_and_says_so() {
        let ont = folder("examples/ecommerce");
        for task in [None, Some("refund an order"), Some("juggle penguins")] {
            for max in [0, 1, 20, 39] {
                let what = format!("{:?} at {}", task, max);
                let text = answer(&ont, None, task, Some(max));
                assert!(text.lines().next().unwrap().ends_with(" of 40 words, the least)"), "{}:\n{}", what, text);
                assert_fits(&text, SMALLEST_WORDS, CEIL, &what);
                assert_protected(&ont, &text);
            }
            let text = answer(&ont, None, task, Some(40));
            assert!(text.lines().next().unwrap().ends_with(" of 40 words)"), "{}", text);
        }
    }

    #[test]
    fn the_compact_frame_alone_never_passes_40() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut folders: Vec<String> = Vec::new();
        for top in ["examples", "packs"] {
            folders.extend(std::fs::read_dir(root.join(top)).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().join("ontology.yaml").exists()).map(|e| format!("{}/{}", top, e.file_name().to_string_lossy())));
        }
        let twelve = "please refund the order and email the customer about their late parcel";
        assert_eq!(word_count(twelve), 12);
        for f in &folders {
            let ont = folder(f);
            let longest = ont.area_groups().keys().max_by_key(|a| (word_count(a), a.len())).cloned();
            for area in [None, longest.as_deref()] {
                for task in [None, Some(twelve), Some("juggle penguins")] {
                    let what = format!("{} · area {:?} · task {:?}", f, area, task);
                    let text = answer(&ont, area, task, Some(SMALLEST_WORDS));
                    assert_fits(&text, SMALLEST_WORDS, CEIL, &what);
                    // the header (up to the first blank line) and the two footer lines
                    let lines: Vec<&str> = text.lines().collect();
                    let head: usize = lines.iter().take_while(|l| !l.is_empty()).map(|l| word_count(l)).sum();
                    let foot: usize = lines.iter().rev().take(2).map(|l| word_count(l)).sum();
                    assert!(head + foot <= SMALLEST_WORDS, "{}: the frame is {} words:\n{}", what, head + foot, text);
                }
            }
        }
    }

    #[test]
    fn the_compact_footer_is_one_total_and_one_call() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, Some("refund an order"), Some(60));
        let tail: Vec<&str> = text.trim_end().lines().rev().take(2).collect();
        assert!(compact_left(tail[1]).is_some(), "{}", text);
        assert_eq!(tail[0], "More: constraints_for(\"refund_order\")", "{}", text);
        // the total is what the full line's nine counts add up to, for the same shown items, with
        // the actions said apart (the review of 0.4.2, ont S3)
        let mut sc = Scope::new(&ont, None);
        let full = Frame::new(&sc, String::new(), String::new(), 60, vec!["a()".into(), "b()".into()]);
        sc.compact = true;
        let compact = Frame::new(&sc, String::new(), String::new(), 60, vec!["a()".into(), "b()".into()]);
        for shown in [Tally::default(), Tally { entities: 2, actions: 1, blocking: 3, words: 1, ..Default::default() }, Tally { actions: 5, ..Default::default() }] {
            let words = full.footer(&shown);
            let parts: Vec<&str> = words.lines().next().unwrap().trim_start_matches("Left out: ").trim_end_matches('.').split(", ").collect();
            let num = |p: &str| p.split_whitespace().next().and_then(|n| n.parse::<usize>().ok());
            let sum: usize = parts.iter().filter_map(|p| num(p)).sum();
            let actions: usize = parts.iter().filter(|p| p.ends_with(" action") || p.ends_with(" actions")).filter_map(|p| num(p)).sum();
            let left = match (actions, sum - actions) {
                (0, rest) => format!("{} more", rest),
                (1, 0) => "1 action".to_string(),
                (a, 0) => format!("{} actions", a),
                (1, rest) => format!("1 action, {} more", rest),
                (a, rest) => format!("{} actions, {} more", a, rest),
            };
            assert_eq!(compact.footer(&shown), format!("Left out: {}.\nMore: a()\n", left), "{}", words);
        }
    }

    #[test]
    fn a_compact_answer_says_how_many_actions_it_left_out() {
        let ont = folder("examples/ecommerce");
        let all = ont.actions.len();
        for (task, max) in [(None, 40), (None, 60), (Some("refund an order"), 60), (Some("refund an order"), 99)] {
            let text = answer(&ont, None, task, Some(max));
            assert_fits(&text, max, CEIL, &format!("{:?} at {}", task, max));
            // an action line starts two spaces in with the action's name
            let shown = ont.actions.keys().filter(|a| text.lines().any(|l| l.strip_prefix("  ").is_some_and(|l| l.starts_with(&format!("{}(", a)) || l.starts_with(&format!("{} (", a))))).count();
            let foot = text.lines().rev().nth(1).unwrap();
            let (left, _) = compact_left(foot).unwrap_or_else(|| panic!("{}", text));
            assert_eq!(left, all - shown, "{:?} at {}: {} of {} actions shown:\n{}", task, max, shown, all, text);
        }
        // the review's case: 40 words, no task, three of the five actions shown
        let text = answer(&ont, None, None, Some(40));
        assert!(text.contains("\nLeft out: 2 actions, ") || !text.contains("Actions (approval)"), "{}", text);
    }

    #[test]
    fn compact_leaves_out_private_and_retired_counts() {
        let ont = folder("examples/ecommerce");
        let counted = vec!["1 private entity".to_string(), "2 retired words".to_string()];
        let ask = |max: usize| summary(&ont, &DataLayer::new(&ont), &Ask { task: Some("refund an order"), max_words: Some(max), left_out: &counted, ..Default::default() }, CEIL).unwrap().unwrap();
        let text = ask(60);
        assert!(!text.contains("private") && !text.contains("retired"), "{}", text);
        let text = ask(100);
        assert!(text.contains("1 private entity") && text.contains("2 retired words"), "{}", text);
    }

    #[test]
    fn a_compact_action_names_its_inputs_without_types() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, Some("refund an order"), Some(60));
        assert!(text.contains("\n  refund_order(order, rma, payment_method, customer)\n"), "{}", text);
        assert_protected(&ont, &text);
        let text = answer(&ont, None, Some("refund an order"), Some(100));
        assert!(text.contains("\n  refund_order(order: Order, rma: Return, payment_method: PaymentMethod, customer: Customer)\n"), "{}", text);
    }

    #[test]
    fn a_lower_action_never_stands_in_for_the_top_one() {
        // the top action's approver is a long name: it can't fit in 40 words; a small one could
        let (d, ont) = space(
            "stand-in",
            &[
                ("ontology.yaml", "name: shop\nformat: 5\n"),
                ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties: { order_id: { type: string, key: true, description: id }, total: { type: number, description: t } }\n"),
                ("actions/refund_order.yaml", "action: refund_order\ndescription: Refund an order.\ninputs: { order: Order }\napprovals: [{ by: the store manager on duty together with the regional finance director and the owner of the whole shop }]\n"),
                ("actions/refund_note.yaml", "action: refund_note\ndescription: Note a refund.\ninputs: { order: Order }\n"),
                ("constraints/refunds.yaml", "constraints:\n  - { id: RF-1, name: Only orders that were paid can be refunded at all, applies_to: refund_order, rule: 'order.total > 0', severity: block }\n"),
            ],
        );
        let text = answer(&ont, None, Some("refund an order"), Some(40));
        assert_fits(&text, 40, CEIL, "40 words");
        assert!(!text.contains("refund_order(") && !text.contains("refund_note("), "no action stands in for the top one:\n{}", text);
        // and the answer says the top one didn't fit, so no action list reads as none at all
        assert!(text.ends_with("\nActions: refund_order does not fit here.\nLeft out: 2 actions, 1 more.\nMore: constraints_for(\"refund_order\")\n"), "{}", text);
        // from 100 words up, as before: the top action is there
        let text = answer(&ont, None, Some("refund an order"), Some(100));
        assert!(text.contains("\n  refund_order(order: Order)\n"), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_action_under_100_still_has_its_blocking_rules_or_their_count() {
        let (d, ont) = depot();
        let text = answer(&ont, None, Some("ship a parcel"), Some(60));
        assert_fits(&text, 60, CEIL, "depot at 60");
        assert_protected(&ont, &text);
        if text.contains("ship_parcel(") {
            assert!(text.contains("\n  ship_parcel(parcel)\n    approval: Depot lead\n    checks: 8 blocking, not shown: constraints_for(\"ship_parcel\")\n"), "{}", text);
        }
        assert!(!text.contains("S-1"), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_compact_no_match_says_so() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, Some("juggle penguins"), Some(60));
        assert_eq!(text.lines().nth(1), Some("Nothing matches; this is the whole space."), "{}", text);
        let text = answer(&ont, Some("Fulfilment"), Some("juggle penguins"), Some(60));
        assert_eq!(text.lines().nth(1), Some("Nothing matches; this is all of Fulfilment."), "{}", text);
        assert_fits(&text, 60, CEIL, "no match in an area");
    }

    #[test]
    fn task_words_drop_short_words_and_the_stop_list() {
        assert_eq!(task_words("refund an order"), vec!["refund", "order"]);
        assert_eq!(task_words("How can you plan THE refunds for our orders, please? Refunds!"), vec!["plan", "refunds", "orders"]);
        assert!(task_words("an it to").is_empty());
        assert_eq!(word_count("# a ·  b\n  c\t(1 of 2 words)"), 9);
    }

    #[test]
    fn an_does_not_match_plan_and_refunds_matches_refund_order() {
        assert!(!matches("an", "plan"));
        assert!(!matches("an", "an plan"), "a word under three letters matches nothing");
        assert!(!matches("lan", "plan"), "never inside another word");
        assert!(matches("refunds", "refund_order"));
        assert!(matches("refund", "refunded orders"));
        assert!(matches("order", "OrderLine"), "camelCase names split");
        assert!(matches("lines", "OrderLine"));
        assert!(!matches("ord", "order"), "the shorter needs four letters");
        assert!(matches("sku", "SKU"), "the same word matches at three letters");
        assert!(matches("004", "OR-004"));
        assert!(!matches("line", "pipeline"));
        // and in a space: "an order" finds the order, not the plan
        let (d, ont) = space(
            "an",
            &[
                ("ontology.yaml", "name: t\nformat: 5\n"),
                ("types/plan.yaml", "entity: Plan\ndescription: A pricing plan.\nproperties: { plan_id: { type: string, key: true, description: id } }\n"),
                ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties: { order_id: { type: string, key: true, description: id } }\n"),
            ],
        );
        let text = answer(&ont, None, Some("an order"), Some(200));
        assert!(text.contains("\n  Order: One checkout"), "{}", text);
        assert!(!text.contains("  Plan:"), "{}", text);
        let text = answer(&ont, None, Some("an"), Some(200));
        assert!(text.lines().nth(1).unwrap().starts_with("Nothing here matches \"an\""), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refund_an_order_names_the_action_its_approver_and_each_blocking_rule_and_no_marketing_metric() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, Some("refund an order"), None);
        assert_fits(&text, DEFAULT_WORDS, CEIL, "refund an order");
        assert!(text.starts_with("# lumen-ecommerce · for: \"refund an order\"   ("), "{}", text);
        assert!(text.contains("\n  refund_order(order: Order, rma: Return, payment_method: PaymentMethod, customer: Customer)\n"), "{}", text);
        assert!(text.contains("    approval: Support Lead and Risk, Risk, Support Lead or nobody, by customer.fraud_flag and rma.refund_amount_usd\n"), "{}", text);
        let blocking = blocking_of(&ont, "refund_order");
        assert!(blocking.len() >= 5, "{:?}", blocking.iter().map(|c| &c.id).collect::<Vec<_>>());
        for c in blocking {
            assert!(text.contains(&format!("{} (block) {}", c.id, c.name)), "{} missing:\n{}", c.id, text);
        }
        // the marketing metric is not named, and no metric is
        assert!(!text.contains("paid_performance"), "{}", text);
        assert!(!text.contains("\nMetrics\n"), "{}", text);
        assert_protected(&ont, &text);
        assert!(text.contains("\"chargeback refund\" -> refund_order"), "a word that means the action: {}", text);
        assert!(text.contains("More: constraints_for(\"refund_order\"), describe(\"Order\")"), "{}", text);
    }

    #[test]
    fn never_more_words_than_asked_on_every_example_and_pack() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut folders: Vec<String> = Vec::new();
        for top in ["examples", "packs"] {
            let mut here: Vec<String> = std::fs::read_dir(root.join(top)).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().join("ontology.yaml").exists()).map(|e| format!("{}/{}", top, e.file_name().to_string_lossy())).collect();
            here.sort();
            folders.extend(here);
        }
        assert!(folders.len() >= 15, "{:?}", folders);
        for f in &folders {
            let ont = folder(f);
            // a task the space itself suggests (its first action, in words), one that matches
            // across most spaces, and one that matches nothing
            let own = ont.actions.keys().next().map(|a| a.replace('_', " ")).unwrap_or_else(|| "customer".into());
            let first_area = ont.area_groups().keys().next().cloned();
            for max in [40, 41, 60, 99, 100, 300, 600, 2000] {
                for task in [None, Some(own.as_str()), Some("refund an order"), Some("juggle penguins")] {
                    for area in [None, first_area.as_deref()] {
                        let what = format!("{} · area {:?} · task {:?} · {} words", f, area, task, max);
                        let text = answer(&ont, area, task, Some(max));
                        assert_fits(&text, max, CEIL, &what);
                        assert_protected(&ont, &text);
                    }
                }
            }
            // a task alone is cut to 600
            let text = answer(&ont, None, Some(own.as_str()), None);
            assert_fits(&text, DEFAULT_WORDS, CEIL, f);
            // and the byte ceiling holds when it is the tighter limit
            for task in [None, Some(own.as_str())] {
                let text = summary(&ont, &DataLayer::new(&ont), &Ask { task, max_words: Some(2000), ..Default::default() }, 1500).unwrap().unwrap();
                assert_fits(&text, 2000, 1500, &format!("{} under 1500 bytes", f));
            }
        }
    }

    /// A depot whose one action runs eight long blocking rules: more than 100 words of them.
    fn depot() -> (PathBuf, Ontology) {
        let rules: String = (1..=8).map(|i| format!("  - {{ id: S-{}, name: rule {} says the parcel must weigh more than nothing at all before it leaves the depot, applies_to: ship_parcel, rule: 'parcel.weight_kg > 0', severity: block }}\n", i, i)).collect();
        space(
            "depot",
            &[
                ("ontology.yaml", "name: depot\nformat: 5\nareas:\n  - name: Depot\n    entities: [Parcel]\n"),
                ("types/parcel.yaml", "entity: Parcel\ndescription: One box that leaves the depot.\nproperties: { parcel_id: { type: string, key: true, description: id }, weight_kg: { type: number, description: w } }\n"),
                ("actions/ship_parcel.yaml", "action: ship_parcel\ndescription: Send a parcel on its way.\ninputs: { parcel: Parcel }\napprovals: [{ by: Depot lead }]\n"),
                ("constraints/ship.yaml", &format!("constraints:\n{}", rules)),
            ],
        )
    }

    #[test]
    fn a_budget_too_small_for_an_actions_rules_gives_their_count_and_the_call() {
        let (d, mut ont) = depot();
        let text = answer(&ont, None, Some("ship a parcel"), Some(100));
        assert_fits(&text, 100, CEIL, "depot at 100");
        assert!(text.contains("\n  ship_parcel(parcel: Parcel)\n    approval: Depot lead\n    checks: 8 blocking, not shown: constraints_for(\"ship_parcel\")\n"), "{}", text);
        // no rule of it on a line of its own either, which would read as "these are all"
        assert!(!text.contains("S-1"), "{}", text);
        assert_protected(&ont, &text);
        // a rule nobody has reviewed keeps its mark in the count
        let of = crate::trust::fingerprint(&crate::trust::things(&ont, TKind::Guardrail)["S-3"]);
        let mut book = TrustBook::default();
        book.guardrails.insert("S-3".into(), TrustRecord { accepted_by: None, accepted_at: None, grade: Grade::Proposed, by: "agent via MCP".into(), at: "2026-12-01".into(), of, against: None, note: None });
        ont.set_trust(Some(book));
        let text = answer(&ont, None, Some("ship a parcel"), Some(100));
        assert!(text.contains("\n    checks: 8 blocking, 1 unverified, not shown: constraints_for(\"ship_parcel\")\n"), "{}", text);
        assert_protected(&ont, &text);
        ont.set_trust(None);
        // with room, every rule is there in full
        let text = answer(&ont, None, Some("ship a parcel"), Some(2000));
        assert!(!text.contains("not shown"), "{}", text);
        for i in 1..=8 {
            assert!(text.contains(&format!("S-{} (block) rule {} says", i, i)), "{}", text);
        }
        assert_protected(&ont, &text);
        // the short summary counts them on the action's line
        let text = answer(&ont, None, None, Some(100));
        assert!(text.contains("\n  ship_parcel (Depot lead), 8 blocking rules\n"), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_task_with_no_hit_says_so_and_stays_within_the_budget() {
        let ont = folder("examples/ecommerce");
        for max in [100, 300] {
            let text = answer(&ont, None, Some("juggle penguins"), Some(max));
            assert_fits(&text, max, CEIL, "no hit");
            assert!(text.starts_with("# lumen-ecommerce · for: \"juggle penguins\"   ("), "{}", text);
            assert_eq!(text.lines().nth(1).unwrap(), format!("Nothing here matches \"juggle penguins\". This is the whole space, cut to {} words.", max));
            assert!(text.contains("More: summary(task=\"…\")"), "{}", text);
            assert_protected(&ont, &text);
        }
        let text = answer(&ont, None, Some("juggle penguins"), Some(300));
        assert!(text.contains("\nActions (approval)\n") && text.contains("\nBlocking rules\n"), "the short summary follows: {}", text);
        // a very long task is shortened where the answer repeats it
        let long = "juggle ".repeat(40);
        let text = answer(&ont, None, Some(&long), Some(100));
        assert_fits(&text, 100, CEIL, "a long task");
        assert!(text.lines().next().unwrap().contains("juggle juggle…\""), "{}", text);
    }

    #[test]
    fn area_and_task_look_only_inside_the_area() {
        let ont = folder("examples/ecommerce");
        // "ship" names Shipment, in the area; "order" names Order, which is not
        let text = answer(&ont, Some("fulfilment"), Some("ship an order"), Some(300));
        assert_fits(&text, 300, CEIL, "fulfilment");
        let mut lines = text.lines();
        assert!(lines.next().unwrap().starts_with("# lumen-ecommerce · Fulfilment · for: \"ship an order\""), "{}", text);
        assert_eq!(lines.next().unwrap(), "Nothing here is named for: order", "{}", text);
        assert!(text.contains("\n  Shipment: One parcel for one order."), "{}", text);
        assert!(!text.contains("refund_order") && !text.contains("cancel_order"), "{}", text);
        assert!(!text.lines().any(|l| l.starts_with("  Order:") || l.starts_with("  Return:")), "{}", text);
        assert!(text.contains("More: constraints_for(\"reroute_shipment\"), describe(\"Shipment\"), summary(area=\"Fulfilment\")"), "{}", text);
        // the source names only what it feeds in the area
        assert!(text.contains("  shop_files (csv): Shipment\n"), "{}", text);
        // Left out counts the area's things only: its two entities, one action and six rules
        assert!(text.contains("\n  Carrier: ") && text.contains("Left out: every field."), "{}", text);
        // in Fulfilment "refund an order" is only in a description ("one parcel for one order"):
        // no answer about the task, and the area cut to the budget
        let text = answer(&ont, Some("fulfilment"), Some("refund an order"), Some(300));
        assert_eq!(text.lines().nth(1).unwrap(), "Nothing here is named for \"refund an order\". This is the whole of Fulfilment, cut to 300 words.", "{}", text);
        // rerouting a parcel matches in Fulfilment, and nothing in Marketing: no match there, and
        // the area cut to the budget
        assert!(answer(&ont, None, Some("reroute a parcel"), Some(200)).contains("  reroute_shipment("));
        let text = answer(&ont, Some("Marketing"), Some("reroute a parcel"), Some(200));
        assert_eq!(text.lines().nth(1).unwrap(), "Nothing here matches \"reroute a parcel\". This is the whole of Marketing, cut to 200 words.");
        assert!(text.contains("\n1 entity · "), "{}", text);
        assert!(!text.contains("reroute_shipment") && !text.contains("Shipment"), "{}", text);
    }

    #[test]
    fn the_short_summary_lists_actions_with_approval_blocking_rules_and_areas() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, None, Some(300));
        assert_fits(&text, 300, CEIL, "short");
        let mut lines = text.lines();
        assert!(lines.next().unwrap().starts_with("# lumen-ecommerce · short summary   ("));
        assert_eq!(lines.next().unwrap(), "12 entities · 13 links · 26 rules · 5 actions · 6 data sources");
        assert!(text.contains("\n  refund_order (Support Lead and Risk, Risk, Support Lead or nobody, by customer.fraud_flag and rma.refund_amount_usd), 7 blocking rules\n"), "{}", text);
        assert!(text.contains("\nBlocking rules\n  EC-001 Only unshipped orders can be cancelled · EC-004 Refunds need a paid order · "), "{}", text);
        assert!(text.contains("\nAreas\n  Customers & orders (5): Order, Customer, OrderLine\n"), "{}", text);
        assert!(text.contains("\nMore: summary(task=\"…\"), summary(area=\"Customers & orders\"), describe(\"Order\")\n"), "{}", text);
        assert!(!text.contains("History"), "{}", text);
        assert_protected(&ont, &text);
        // an area alone: its own counts, and the area in full as a call
        let text = answer(&ont, Some("Fulfilment"), None, Some(200));
        assert!(text.starts_with("# lumen-ecommerce · Fulfilment · short summary"), "{}", text);
        assert!(text.contains("\n2 entities · "), "{}", text);
        assert!(text.contains("More: summary(task=\"…\"), summary(area=\"Fulfilment\"), describe(\"Shipment\")"), "{}", text);
        assert!(!text.contains("refund_order"), "{}", text);
    }

    #[test]
    fn a_proposed_definition_keeps_its_mark_under_the_smallest_budget_that_shows_it() {
        let (d, mut ont) = space(
            "marks",
            &[
                ("ontology.yaml", "name: depot\nformat: 5\n"),
                ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
                ("types/parcel.yaml", "entity: Parcel\ndescription: One box that leaves the depot.\nproperties: { parcel_id: { type: string, key: true, description: id }, weight_kg: { type: number, description: w } }\nsource: { connection: wh, table: parcels, key: parcel_id }\n"),
                ("actions/ship_parcel.yaml", "action: ship_parcel\ndescription: Send a parcel on its way.\ninputs: { parcel: Parcel }\napprovals: [{ by: Depot lead }]\n"),
                ("constraints/ship.yaml", "constraints:\n  - { id: S-1, name: a parcel weighs something, applies_to: ship_parcel, rule: 'parcel.weight_kg > 0', severity: block }\n"),
                ("glossary.yaml", "terms:\n  - { term: box, means: Parcel }\n"),
                ("logic/m.yaml", "metrics:\n  - metric: parcels_shipped\n    description: Parcels that left the depot.\n    source: { connection: wh, table: parcels, measure: count }\n"),
            ],
        );
        // an agent proposed all four, and nobody has reviewed them
        let mut book = TrustBook::default();
        for (k, name) in [(TKind::Guardrail, "S-1"), (TKind::Binding, "Parcel"), (TKind::Term, "box"), (TKind::Metric, "parcels_shipped")] {
            let of = crate::trust::fingerprint(&crate::trust::things(&ont, k)[name]);
            let rec = TrustRecord { accepted_by: None, accepted_at: None, grade: Grade::Proposed, by: "agent via MCP".into(), at: "2026-12-01".into(), of, against: None, note: None };
            crate::trust::entries_mut(&mut book, k).insert(name.to_string(), rec);
        }
        ont.set_trust(Some(book));
        let smallest = |task: Option<&str>, shows: &dyn Fn(&str) -> bool| -> String {
            (FULL_WORDS..=400).map(|max| answer(&ont, None, task, Some(max))).find(|t| shows(t)).unwrap_or_else(|| panic!("never shown:\n{}", answer(&ont, None, task, Some(400))))
        };
        let line_of = |text: &str, needle: &str| -> String { text.lines().find(|l| l.contains(needle)).unwrap_or_default().to_string() };
        let task = Some("ship a parcel");
        let t = smallest(task, &|t| t.contains("S-1 (block)"));
        assert!(line_of(&t, "S-1 (block)").contains("S-1 (block) [UNVERIFIED] a parcel weighs something"), "{}", t);
        let t = smallest(task, &|t| t.contains("\n  Parcel:"));
        assert!(line_of(&t, "  Parcel:").ends_with(" · binding unverified"), "{}", t);
        let t = smallest(task, &|t| t.contains("\"box\""));
        assert!(t.contains("\"box\" -> Parcel [UNVERIFIED]"), "{}", t);
        let t = smallest(task, &|t| t.contains("  parcels_shipped"));
        assert!(line_of(&t, "  parcels_shipped").starts_with("  parcels_shipped [UNVERIFIED]: Parcels that left the depot"), "{}", t);
        let t = smallest(None, &|t| t.contains("S-1"));
        assert!(t.contains("S-1 [UNVERIFIED] a parcel weighs something"), "{}", t);
        // with no trust.yaml there is no mark at all
        ont.set_trust(None);
        assert!(!answer(&ont, None, task, Some(2000)).contains("nverified"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rule_goes_under_the_shown_action_that_runs_it_even_when_it_outscores_the_action() {
        // CT-003 and CT-005 match "supplier" by name; approve_contract, which runs them, is only a
        // hop from Supplier, so it comes later: they go on lines of their own, then move up
        let ont = folder("examples/supply-chain");
        let text = answer(&ont, None, Some("reorder stock from a supplier"), Some(600));
        assert_fits(&text, 600, CEIL, "supply chain");
        assert!(text.contains("\n  approve_contract("), "{}", text);
        assert!(text.contains("            CT-003 (block) Contract must belong to the named supplier\n"), "{}", text);
        assert!(text.contains("            CT-004 (warn) Large contracts need a tier-1 supplier\n"), "{}", text);
        assert!(!text.contains("CT-003 (block, "), "{}", text);
        assert_protected(&ont, &text);
        // with less room the action is left out, and its rules keep their own lines
        let text = answer(&ont, None, Some("reorder stock from a supplier"), Some(250));
        assert!(!text.contains("\n  approve_contract(") && text.contains("  CT-003 (block, approve_contract) "), "{}", text);
        assert_protected(&ont, &text);
    }

    #[test]
    fn a_task_word_nothing_is_named_for_is_said_and_a_description_alone_is_no_answer() {
        // decision D2: send_message takes Project, which "client" matches; the floor keeps it
        let ont = folder("packs/personal");
        let text = answer(&ont, None, Some("email a client"), Some(150));
        assert_fits(&text, 150, CEIL, "email a client");
        assert_eq!(text.lines().nth(1).unwrap(), "Nothing here is named for: email", "{}", text);
        assert!(text.contains("\n  send_message(account: Account, project: Project?)\n    approval: "), "{}", text);
        assert_protected(&ont, &text);
        // "send" is only in descriptions ("sending goods back"), "newsletter" nowhere: no answer
        // about the task, and the short summary
        let eco = folder("examples/ecommerce");
        let text = answer(&eco, None, Some("send a newsletter"), Some(300));
        assert_fits(&text, 300, CEIL, "newsletter");
        assert_eq!(text.lines().nth(1).unwrap(), "Nothing here is named for \"send a newsletter\". This is the whole space, cut to 300 words.", "{}", text);
        assert!(!text.contains("  refund_order(") && text.contains("\nActions (approval)\n"), "{}", text);
        // decision D3: three letters count in names, also-called words and tags only
        let text = answer(&eco, None, Some("add a new one"), Some(200));
        assert!(text.lines().nth(1).unwrap().starts_with("Nothing here "), "{}", text);
        let text = answer(&eco, None, Some("check the SKU"), Some(150));
        assert!(text.contains("\n  Variant: ") && text.contains("\"SKU\" -> Variant"), "{}", text);
        assert!(text.contains("describe(\"Variant\")"), "{}", text);
        let text = answer(&eco, None, Some("process an RMA"), Some(150));
        assert!(text.contains("\n  Return: ") && text.contains("\"RMA\" -> Return"), "{}", text);
        // a metric named by an also-called word is what the task asks for (tier 2)
        let st = folder("packs/stripe");
        let text = answer(&st, None, Some("what is our MRR"), Some(150));
        assert_fits(&text, 150, CEIL, "MRR");
        assert!(text.contains("\nMetrics\n  stripe_mrr "), "{}", text);
        assert!(text.contains("describe(\"stripe_mrr\")"), "{}", text);
        // and in a space of one's own: a three-letter word in a description is no match
        let (d, ont) = space(
            "new",
            &[
                ("ontology.yaml", "name: t\nformat: 5\n"),
                ("types/thing.yaml", "entity: Thing\ndescription: A new one we add.\nproperties: { thing_id: { type: string, key: true, description: id } }\n"),
            ],
        );
        let text = answer(&ont, None, Some("add new"), Some(150));
        assert!(text.lines().nth(1).unwrap().starts_with("Nothing here matches \"add new\""), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_task_answer_says_what_it_leaves_out_of_each_line() {
        // warnings an action runs that aren't shown are counted with the call
        let eco = folder("examples/ecommerce");
        let text = answer(&eco, None, Some("refund an order"), Some(200));
        assert_fits(&text, 200, CEIL, "refund at 200");
        assert!(text.contains("\n    +2 warnings: constraints_for(\"refund_order\")\n"), "{}", text);
        let text = answer(&eco, None, Some("refund an order"), Some(2000));
        assert!(text.contains("            RT-003 (warn) ") && !text.contains("warnings: constraints_for(\"refund_order\")"), "with room, every warning is shown:\n{}", text);
        // personal and restricted fields are marked on the entity's line
        let crm = folder("packs/crm");
        let text = answer(&crm, None, Some("email a contact"), Some(250));
        let line = text.lines().find(|l| l.starts_with("  CrmContact: ")).unwrap_or_default();
        assert!(line.ends_with(" · personal fields"), "{}", text);
        // a website source says who it is signed in as and how many pages it maps
        let (d, ont) = space(
            "site",
            &[
                ("ontology.yaml", "name: t\nformat: 5\n"),
                ("sources/social.yaml", "connection: social\nkind: website\ndescription: Our social account.\nurl: https://social.example\naccount: Acme Shop\npages:\n  post: /posts/*\n  reply: /posts/*/replies/*\n"),
                ("types/post.yaml", "entity: Post\ndescription: One post.\nproperties: { post_id: { type: string, key: true, description: id } }\nsource: { connection: social, table: post, key: post_id }\n"),
            ],
        );
        let text = answer(&ont, None, Some("a post"), Some(200));
        assert!(text.contains("\n  social (website): Post · signed in as Acme Shop · 2 pages\n"), "{}", text);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_echoed_task_has_no_control_or_direction_characters() {
        let ont = folder("examples/ecommerce");
        let text = answer(&ont, None, Some("refund\u{202E} an\u{0} order\u{2066}\nnow"), Some(200));
        let first = text.lines().next().unwrap();
        assert!(first.contains("for: \"refund an order now\""), "{}", first);
        assert!(!text.chars().any(|c| (c.is_control() && c != '\n') || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')), "{:?}", text);
        // a task of nothing but such characters is empty, and refused in words
        for task in ["", "   ", "\u{202E}\u{200F}", "\u{0}\t"] {
            match summary(&ont, &DataLayer::new(&ont), &Ask { task: Some(task), ..Default::default() }, CEIL) {
                Some(Err(e)) => assert!(e.starts_with("task is empty"), "{}", e),
                other => panic!("{:?} was not refused: {:?}", task, other),
            }
        }
    }

    #[test]
    fn a_large_space_stays_within_both_limits_and_says_what_it_left_out() {
        // 12 areas of 50 linked entities, an action on every fifth with three blocking rules and a warning
        let mut files: Vec<(String, String)> = Vec::new();
        let mut man = String::from("name: big\nformat: 5\nareas:\n");
        let mut rules = String::from("constraints:\n");
        for a in 0..12 {
            let names: Vec<String> = (0..50).map(|i| format!("Thing{}x{}", a, i)).collect();
            man.push_str(&format!("  - name: Area {}\n    entities: [{}]\n", a, names.join(", ")));
            for i in 0..50 {
                files.push((format!("types/t{}_{}.yaml", a, i), format!("entity: Thing{}x{}\ndescription: An order thing, number {}.\nproperties: {{ id: {{ type: string, key: true, description: id }} }}\nrelationships:\n  next_one: {{ to: Thing{}x{}, cardinality: many-to-one, description: n }}\n", a, i, i, a, (i + 1) % 50)));
                if i % 5 == 0 {
                    files.push((format!("actions/a{}_{}.yaml", a, i), format!("action: refund_order_{}_{}\ndescription: Refund it.\ninputs: {{ thing: Thing{}x{} }}\napprovals: [{{ by: \"Lead {}\" }}]\n", a, i, a, i, a)));
                    for r in 0..4 {
                        rules.push_str(&format!("  - {{ id: R-{}-{}-{}, name: order rule {}, applies_to: refund_order_{}_{}, rule: 'thing.id != \"\"', severity: {} }}\n", a, i, r, r, a, i, if r < 3 { "block" } else { "warn" }));
                    }
                }
            }
        }
        files.push(("ontology.yaml".into(), man));
        files.push(("constraints/all.yaml".into(), rules));
        let refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
        let (d, ont) = space("big", &refs);
        assert_eq!((ont.types.len(), ont.actions.len()), (600, 120));
        for (task, max) in [(Some("refund an order"), 100), (Some("refund an order"), 2000), (None, 600), (Some("thing"), 100_000), (Some("zebra"), 300)] {
            let text = answer(&ont, None, task, Some(max));
            assert_fits(&text, max, CEIL, &format!("big · {:?} · {}", task, max));
            assert_protected(&ont, &text);
        }
        let text = answer(&ont, None, Some("refund an order"), Some(600));
        assert!(text.contains("\nLeft out: 600 entities, "), "{}", text);
        // a budget past the ceiling is cut by the ceiling, still whole
        let text = answer(&ont, None, Some("thing"), Some(100_000));
        assert!(text.len() > CEIL - 2000, "{}", text.len());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The engineer review's worst case (`gen_big.py`): `n` entities in areas of 40, every name
    /// and description holding "order" and "refund", an action per entity taking three entities,
    /// three blocking rules per action and one per entity, a glossary word per entity.
    fn gen_big(tag: &str, n: usize) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-task-scale-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for sub in ["types", "actions", "constraints", "relationships"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        let words = ["order", "refund", "customer", "payment", "shipment", "invoice", "ticket", "account", "booking", "flight"];
        let cap = |w: &str| format!("{}{}", w[..1].to_uppercase(), &w[1..]);
        let nm = |k: usize| format!("{}{}", cap(words[k % 10]), k);
        std::fs::write(d.join("ontology.yaml"), "name: big\nversion: 0.1.0\nformat: 5\ndescription: A big space for timing.\n").unwrap();
        let mut terms = String::from("terms:\n");
        for i in 0..n {
            let w = words[i % 10];
            std::fs::write(d.join(format!("types/e{}.yaml", i)), format!("entity: {}\narea: Area {}\ndescription: The {} number {}, with a refund and an order in its words.\ntags: [{}, order]\nproperties:\n  id: {{ type: string, key: true }}\n  status: string\n  amount: number\n", nm(i), i / 40, w, i, w)).unwrap();
            if i > 0 {
                std::fs::write(d.join(format!("relationships/r{}.yaml", i)), format!("relationship: rel_{}\nfrom: {}\nto: {}{}\ncardinality: many-to-one\n", i, nm(i), cap(words[(i / 2) % 10]), i / 2)).unwrap();
            }
            std::fs::write(d.join(format!("actions/a{}.yaml", i)), format!("action: refund_{}_{}\ndescription: Refund the {} of an order, number {}.\ninputs:\n  x: {}\n  y: {}\n  z: {}\napprovals: [{{ by: \"Lead {}\" }}]\ntags: [refund]\n", w, i, w, i, nm(i), nm((i * 7 + 1) % n), nm(0), i)).unwrap();
            let mut cs = String::from("constraints:\n");
            for k in 0..3 {
                cs.push_str(&format!("  - id: R{}-{}\n    name: Refund order rule {} of {}\n    applies_to: refund_{}_{}\n    rule: x.amount >= {}.0\n    severity: block\n    rationale: Refund an order only when it holds.\n", i, k, k, i, w, i, k));
            }
            cs.push_str(&format!("  - id: E{}\n    name: Order entity rule {}\n    applies_to: {}\n    rule: amount >= 0.0\n    severity: block\n    rationale: An order amount.\n", i, i, nm(i)));
            std::fs::write(d.join(format!("constraints/c{}.yaml", i)), cs).unwrap();
            terms.push_str(&format!("  - term: refund word {}\n    means: {}\n    description: An order refund word.\n", i, nm(i)));
        }
        std::fs::write(d.join("glossary.yaml"), terms).unwrap();
        d
    }

    /// Run alone, in release: `cargo test --release --no-default-features --lib
    /// task::tests::a_task_on_a_large_space -- --ignored --nocapture`. Every call within a second
    /// (`LOREFILE_BUDGET_FACTOR` scales it, as in tests/scale.rs; a debug build gets 15 times).
    #[test]
    #[ignore]
    fn a_task_on_a_large_space_where_every_name_matches_takes_well_under_a_second() {
        let n: usize = std::env::var("LOREFILE_TASK_SCALE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
        let factor: f64 = std::env::var("LOREFILE_BUDGET_FACTOR").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let limit = factor * if cfg!(debug_assertions) { 15.0 } else { 1.0 };
        let d = gen_big("big", n);
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        assert_eq!(ont.types.len(), n);
        let mut worst = 0.0f64;
        for (area, task, max) in [
            (None, None, Some(100)),
            (None, Some("zzzzqq"), None),
            (None, Some("refund an order"), Some(100)),
            (None, Some("refund an order"), None),
            (None, Some("handle a booking"), Some(300)),
            (None, Some("Order0"), Some(300)),
            (None, Some("Ticket46"), Some(300)),
            (None, Some("amount rule"), Some(300)),
            (Some("Area 3"), Some("refund"), Some(300)),
            (None, Some("refund an order"), Some(2000)),
        ] {
            let t = std::time::Instant::now();
            let text = answer(&ont, area, task, max);
            let secs = t.elapsed().as_secs_f64();
            println!("{:>7.3}s  {:>5} words  area {:?} task {:?} max {:?}", secs, word_count(&text), area, task, max);
            assert_fits(&text, max.unwrap_or(DEFAULT_WORDS), CEIL, &format!("{:?} {:?}", task, max));
            worst = worst.max(secs);
        }
        let _ = std::fs::remove_dir_all(&d);
        assert!(worst < limit, "the slowest call took {:.2}s, over {:.2}s", worst, limit);
    }

    // ---------- rows the task names (#69) ----------

    /// A shop with routines kept inline: three named for a report, one for invoices.
    fn routines(tag: &str) -> (PathBuf, Ontology) {
        space(
            tag,
            &[
                ("ontology.yaml", "name: acme-shop\nformat: 5\ndescription: A small online shop.\n"),
                (
                    "types/routine.yaml",
                    "entity: Routine\ndescription: Something that happens on a schedule.\nproperties:\n  routine_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\n  schedule: { type: string, description: In words. }\n  steps: { type: string, description: What it does. }\ninstances:\n  - { routine_id: restock-report, name: Restock report, schedule: every Monday 8am, steps: \"1. Export low stock. 2. Email the supplier. 3. Log the order.\" }\n  - { routine_id: sales-report, name: Weekly sales report, schedule: every Friday }\n  - { routine_id: tax-report, name: Quarterly tax report }\n  - { routine_id: stock-count, title: Stock count, schedule: monthly }\n  - { routine_id: invoices, name: Send invoices, steps: The restock report goes out first. }\n",
                ),
                ("actions/run_routine.yaml", "action: run_routine\ndescription: Run one of the routines now.\ninputs:\n  routine: Routine\napprovals:\n  - by: Sam\n"),
            ],
        )
    }

    fn rows_for(ont: &Ontology, task: &str) -> (Vec<RowHit>, Vec<(String, usize)>) {
        let sc = Scope::new(ont, None);
        let (hits, more, _) = named_rows(&sc, &DataLayer::new(ont), &task_words(task));
        (hits, more)
    }

    #[test]
    fn a_row_is_named_by_whole_words_of_its_key_or_name_capitals_ignored() {
        let (d, ont) = routines("rows-match");
        let keys = |task: &str| rows_for(&ont, task).0.into_iter().map(|h| h.key).collect::<Vec<_>>();
        // the rows holding the most task words: "restock" and "report" beat "report" alone
        assert_eq!(keys("the RESTOCK report"), vec!["restock-report"]);
        assert_eq!(keys("every report"), vec!["restock-report", "sales-report", "tax-report"]);
        // a word that names a definition names no row: "routine" is the entity, "run" the action
        assert!(keys("run the routine").is_empty());
        assert_eq!(keys("run the tax report"), vec!["tax-report"]);
        // a part of a word is no word: "rest" names nothing, "stock" names the key `stock-count`
        assert!(keys("rest").is_empty());
        assert_eq!(keys("stock"), vec!["stock-count"]);
        // a `title` names a row as a `name` does
        assert_eq!(keys("count the stock"), vec!["stock-count"]);
        // a word in another field (the invoices' steps) names nothing
        assert_eq!(keys("goes out first"), Vec::<String>::new());
        // at most three; the rest counted by entity
        let (shown, more) = rows_for(&ont, "every report");
        assert_eq!(shown.len(), 3);
        assert!(more.is_empty(), "{:?}", more);
        let (_, more) = rows_for(&ont, "report or stock or invoices");
        assert_eq!(more, vec![("Routine".to_string(), 2)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_row_counts_against_the_budget_and_is_cut_before_it_overflows() {
        let (d, ont) = routines("rows-budget");
        let full = answer(&ont, None, Some("run the restock report"), Some(300));
        assert_fits(&full, 300, CEIL, "300");
        assert!(full.contains("\nRows\n  Routine restock-report: Restock report · schedule: every Monday 8am\n    steps: 1. Export low stock. 2. Email the supplier. 3. Log the order.\n"), "{}", full);
        // the two other reports hold "report" only: a weaker match, not shown and not counted
        assert!(!full.contains("sales-report") && !full.contains("tax-report"), "{}", full);
        let left = full.lines().find(|l| l.starts_with("Left out: ")).unwrap();
        assert!(left.ends_with("every other row.") && !left.contains("matching row"), "{}", left);
        // three that tie, each in full, and every row shown is counted
        let three = answer(&ont, None, Some("every report"), Some(300));
        assert!(three.contains("\n  Routine sales-report: Weekly sales report · schedule: every Friday\n") && three.contains("\n  Routine tax-report: Quarterly tax report\n"), "{}", three);
        // every budget from the least up: within it, and a row shown is whole or cut to its first line
        for max in (40..=160).step_by(4) {
            let text = answer(&ont, None, Some("run the restock report"), Some(max));
            assert_fits(&text, max, CEIL, &max.to_string());
            for l in text.lines().filter(|l| l.starts_with("  Routine ")) {
                assert!(l.starts_with("  Routine restock-report: Restock report"), "{}: {}", max, text);
            }
            // compact: key and name only
            if max < FULL_WORDS {
                assert!(!text.contains("schedule:") && !text.contains("steps:"), "{}: {}", max, text);
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_long_value_is_cut_at_a_word() {
        assert_eq!(cut_at_word("one two three", 20), "one two three");
        assert_eq!(cut_at_word("one two three four", 10), "one two…");
        assert_eq!(cut_at_word("abcdefghijkl", 5), "abcde…");
    }
}
