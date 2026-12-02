//! A summary that fits a word budget and a task (#12, specs/2026-12-02-format-4-agent-features.md,
//! Step A). From a compiled space and three options (an area, a task, a number of words) to text:
//! the task's words matched word by word against names, also-called words, tags and descriptions,
//! one hop out from each hit, then filled tier by tier until the budget is spent. Nothing here
//! reads or writes a file, and no option adds file content: it is format 4 throughout.


use crate::ontology::{grouped, in_area, snake, Ontology};
use crate::schema::{ActionDef, Constraint, FunctionDef, Grade, MetricDef, Severity, SourceDef, TypeDef};
use crate::trust::Kind as TKind;
use serde_json::json;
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
}

/// The budget of a task asked with no `max_words` (decision 4).
pub const DEFAULT_WORDS: usize = 600;
/// The smallest budget: room for the header, what was left out and the calls for more (decision 7).
pub const MIN_WORDS: usize = 100;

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
/// Where the second rule under `checks: ` and `rules: ` starts, so the ids line up.
const CHECKS_CONT: &str = "          ";
const RULES_CONT: &str = "         ";

// ---------- the public calls ----------

/// `None` when neither `task` nor `max_words` is given: the caller answers exactly as today.
/// `Some(Err(sentence))` for a refusal: max_words under 100, an area that isn't there (the same
/// words `summary_area` uses), an empty task. `Some(Ok(text))` otherwise. `ceiling` is a byte limit
/// on top (the MCP's ~6,000-token CEILING): the answer never passes either limit, and stays a whole
/// answer (header, items, footer).
pub fn summary(ont: &Ontology, ask: &Ask, ceiling: usize) -> Option<Result<String, String>> {
    if ask.task.is_none() && ask.max_words.is_none() {
        return None;
    }
    if let Some(n) = ask.max_words.filter(|n| *n < MIN_WORDS) {
        return Some(Err(format!("max_words is {}, and a summary needs at least {} words to say what it left out: ask for {} or more.", n, MIN_WORDS, MIN_WORDS)));
    }
    let task = match ask.task.map(str::trim) {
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
    let max = ask.max_words.unwrap_or(DEFAULT_WORDS);
    let sc = Scope::new(ont, area);
    Some(Ok(match task {
        Some(t) => task_summary(&sc, t, max, ceiling),
        None => short_summary(&sc, None, max, ceiling),
    }))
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
fn word_match(a: &str, b: &str) -> bool {
    let (la, lb) = (a.chars().count(), b.chars().count());
    if a == b {
        return la >= 3;
    }
    let (short, long, ls) = if la <= lb { (a, b, la) } else { (b, a, lb) };
    ls >= 4 && long.starts_with(short)
}

/// One definition's texts, split into words once: its names (and also-called words), its tags,
/// its descriptions.
struct Fields {
    names: Vec<String>,
    tags: Vec<String>,
    descs: Vec<String>,
}

impl Fields {
    fn new<'t>(names: impl IntoIterator<Item = &'t str>, tags: impl IntoIterator<Item = &'t str>, descs: impl IntoIterator<Item = &'t str>) -> Fields {
        let split = |it: &mut dyn Iterator<Item = &'t str>| -> Vec<String> { it.flat_map(text_words).collect() };
        Fields { names: split(&mut names.into_iter()), tags: split(&mut tags.into_iter()), descs: split(&mut descs.into_iter()) }
    }

    /// Per task word: 3 for a name or an also-called word, 2 for a tag, 1 for a description, the
    /// best of the three; added up over the task's words.
    fn score(&self, task: &[String]) -> u32 {
        let any = |list: &[String], w: &str| list.iter().any(|t| word_match(w, t));
        task.iter()
            .map(|w| {
                if any(&self.names, w) {
                    3
                } else if any(&self.tags, w) {
                    2
                } else if any(&self.descs, w) {
                    1
                } else {
                    0
                }
            })
            .sum()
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
}

impl Item {
    /// Within one tier, which kind goes first when two scores tie.
    fn rank(&self) -> u8 {
        match self {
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
        let areas: Vec<(String, Vec<&TypeDef>)> = ont.area_groups().into_iter().filter(|(a, _)| area.as_deref().is_none_or(|w| in_area(a, w))).collect();
        let inside: HashSet<&str> = areas.iter().flat_map(|(_, v)| v.iter().map(|t| t.name.as_str())).collect();
        let types: Vec<&TypeDef> = ont.types.values().filter(|t| inside.contains(t.name.as_str())).collect();
        let guards: Vec<&Constraint> = ont.constraints.values().filter(|c| whole || ont.guard_entities(c).iter().any(|e| inside.contains(e.as_str()))).collect();
        let actions: Vec<&ActionDef> = ont.actions.values().filter(|a| whole || a.input_entities().iter().any(|(_, t)| inside.contains(t.as_str()))).collect();
        let metrics: Vec<&MetricDef> = ont.metrics.values().filter(|m| whole || crate::plane::metric_entities(m, ont).iter().any(|e| inside.contains(e.as_str()))).collect();
        let functions: Vec<&FunctionDef> = ont
            .functions
            .values()
            .filter(|f| whole || f.inputs.values().chain(f.outputs.values()).any(|t| inside.contains(t.as_str())) || f.writes_back_all().iter().any(|w| inside.contains(w.entity.as_str())))
            .collect();
        let action_names: HashSet<&str> = actions.iter().map(|a| a.name.as_str()).collect();
        let words: Vec<usize> = ont
            .glossary
            .iter()
            .enumerate()
            .filter(|(_, g)| whole || ont.type_(&g.means).is_some_and(|t| inside.contains(t.name.as_str())) || ont.action(&g.means).is_some_and(|a| action_names.contains(a.name.as_str())))
            .map(|(i, _)| i)
            .collect();
        // a source is in an area when it feeds something there, as the area summary says
        let feeds = |s: &SourceDef| -> bool {
            types.iter().any(|t| t.source.as_ref().is_some_and(|x| x.connection == s.connection))
                || metrics.iter().any(|m| m.source.as_ref().is_some_and(|x| x.connection == s.connection) || m.variants.iter().any(|v| v.source.connection == s.connection))
                || functions.iter().any(|f| f.runs.as_ref().is_some_and(|r| r.kind == "mcp" && (r.server == s.connection || Some(r.server.as_str()) == s.server.as_deref())))
        };
        let sources: Vec<&SourceDef> = ont.sources.values().filter(|s| whole || feeds(s)).collect();
        let mut has: HashSet<Item> = HashSet::new();
        has.extend(types.iter().map(|t| Item::Entity(t.name.clone())));
        has.extend(actions.iter().map(|a| Item::Action(a.name.clone())));
        has.extend(guards.iter().map(|c| Item::Guard(c.id.clone())));
        has.extend(metrics.iter().map(|m| Item::Metric(m.name.clone())));
        has.extend(functions.iter().map(|f| Item::Function(f.name.clone())));
        has.extend(words.iter().map(|i| Item::Word(*i)));
        has.extend(sources.iter().map(|s| Item::Source(s.connection.clone())));
        has.extend(areas.iter().map(|(a, _)| Item::Area(a.clone())));
        Scope { ont, area, types, actions, guards, metrics, functions, words, sources, areas, has, memo: Memo::new(ont) }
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
}

impl Frame {
    fn new(sc: &Scope, pre: String, post: String, max: usize, more: Vec<String>) -> Frame {
        let head_w = word_count(&format!("{}0{}", pre, post));
        let head_b = pre.len() + max.to_string().len() + post.len();
        let fields = sc.types.iter().any(|t| !t.properties.is_empty());
        Frame { pre, post, head_w, head_b, more, fields, totals: sc.totals() }
    }

    /// `Left out: …` and `More: …`, for what is shown so far.
    fn footer(&self, shown: &Tally) -> String {
        let t = &self.totals;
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
        if self.fields {
            parts.push("every field".to_string());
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

/// The header's start for the space (and the area, when one was asked).
fn title(sc: &Scope) -> String {
    let name = cap(&sc.ont.manifest.name, 6, 80);
    match &sc.area {
        Some(a) => format!("# {} · {}", name, a),
        None => format!("# {}", name),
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

    /// The part's words and bytes with `dn` more entries of `dw` words and `db` bytes in all.
    fn size(&self, dn: usize, dw: usize, db: usize) -> (usize, usize) {
        let (n, w, b) = (self.entries.len() + dn, self.w + dw, self.b + db);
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
    tally: Tally,
    max: usize,
    ceiling: usize,
}

impl<'s, 'a> Draft<'s, 'a> {
    fn new(sc: &'s Scope<'a>, frame: Frame, secs: Vec<Sec>, max: usize, ceiling: usize) -> Draft<'s, 'a> {
        Draft { sc, frame, secs, shown: HashSet::new(), areas_shown: HashSet::new(), tally: Tally::default(), max, ceiling }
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
            }
        }
        t.areas += areas.len();
        (t, areas)
    }

    /// The whole answer's words and bytes (the header's count at its widest), with part `sec`
    /// grown by `dn` entries, `dw` words and `db` bytes, and `tally` shown.
    fn measure(&self, sec: usize, dn: usize, dw: usize, db: usize, tally: &Tally) -> (usize, usize) {
        // the header, and the blank line between the items and the footer
        let (mut w, mut b) = (self.frame.head_w, self.frame.head_b + 1);
        for (i, s) in self.secs.iter().enumerate() {
            let (sw, sb) = if i == sec { s.size(dn, dw, db) } else { s.size(0, 0, 0) };
            w += sw;
            b += sb;
        }
        let foot = self.frame.footer(tally);
        (w + word_count(&foot), b + foot.len())
    }

    /// Within both limits?
    fn fits(&self, sec: usize, dn: usize, dw: usize, db: usize, tally: &Tally) -> bool {
        let (w, b) = self.measure(sec, dn, dw, db, tally);
        w <= self.max && b <= self.ceiling
    }

    fn commit(&mut self, tally: Tally, areas: Vec<String>, items: impl IntoIterator<Item = Item>) {
        self.tally = tally;
        self.areas_shown.extend(areas);
        self.shown.extend(items);
    }

    /// Put an item in part `sec`, whole, if the answer still fits; `also` are the things its lines
    /// name too (an action's rules, an area's entities).
    fn try_add(&mut self, sec: usize, item: Item, lines: Vec<String>, also: Vec<Item>) -> bool {
        let (dw, db) = self.secs[sec].entry_size(&lines);
        let (tally, areas) = self.after(std::iter::once(&item).chain(also.iter()));
        if !self.fits(sec, 1, dw, db, &tally) {
            return false;
        }
        self.commit(tally, areas, std::iter::once(item.clone()).chain(also));
        let s = &mut self.secs[sec];
        s.entries.push(Entry { item, lines });
        s.w += dw;
        s.b += db;
        true
    }

    /// Add a line under entry `idx` of part `sec` (a warning under the action that runs it), if
    /// the answer still fits.
    fn try_attach(&mut self, sec: usize, idx: usize, line: String, item: Item) -> bool {
        let (dw, db) = (word_count(&line), line.len() + 3);
        let (tally, areas) = self.after(std::iter::once(&item));
        if !self.fits(sec, 0, dw, db, &tally) {
            return false;
        }
        self.commit(tally, areas, std::iter::once(item));
        let s = &mut self.secs[sec];
        s.entries[idx].lines.push(line);
        s.w += dw;
        s.b += db;
        true
    }

    fn render(&self) -> String {
        let mut body = String::new();
        for s in &self.secs {
            s.write(&mut body);
        }
        let text = self.frame.finish(&format!("{}\n{}", body, self.frame.footer(&self.tally)));
        // what the filling counted is what was written: the same words, and no more bytes
        let (w, b) = self.measure(usize::MAX, 0, 0, 0, &self.tally);
        debug_assert_eq!(word_count(&text), w, "{}", text);
        debug_assert!(text.len() <= b && b - text.len() <= self.max.to_string().len(), "{} bytes counted, {} written", b, text.len());
        text
    }
}

// ---------- the task: hits, one hop, tiers ----------

/// One thing the task reaches: its tier (1 first), its score in half points (a hop is half its
/// parent's), and where it stands in the files.
#[derive(Debug, Clone)]
struct Cand {
    item: Item,
    tier: u8,
    score: u32,
    order: usize,
}

/// Every definition the task's words reach, best first: scored hits, then one hop from each hit at
/// half its score, not followed further. Only those scoring at least a quarter of the best hit
/// are kept, so one word of a two-word task in one description ("orders", in a marketing
/// metric's) doesn't pull in half the space beside the action named for the task. Empty: no hit.
fn rank(sc: &Scope, words: &[String]) -> Vec<Cand> {
    let ont = sc.ont;
    if words.is_empty() {
        return Vec::new();
    }
    // the glossary words that mean each entity or action: its also-called words
    let mut also: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, g) in ont.glossary.iter().enumerate() {
        if let Some(name) = ont.type_(&g.means).map(|t| t.name.clone()).or_else(|| ont.action(&g.means).map(|a| a.name.clone())) {
            also.entry(name).or_default().push(i);
        }
    }
    let also_of = |name: &str| -> Vec<&str> { also.get(name).into_iter().flatten().map(|&i| ont.glossary[i].term.as_str()).collect() };

    let mut order: HashMap<Item, usize> = HashMap::new();
    let mut hits: HashMap<Item, u32> = HashMap::new();
    let mut hit = |item: Item, f: Fields, order: &mut HashMap<Item, usize>| {
        let n = order.len();
        order.insert(item.clone(), n);
        let s = f.score(words);
        if s > 0 {
            hits.insert(item, 2 * s);
        }
    };
    for a in &sc.actions {
        let names = std::iter::once(a.name.as_str()).chain(also_of(&a.name));
        hit(Item::Action(a.name.clone()), Fields::new(names, a.tags.iter().map(|s| s.as_str()), [a.description.as_str()]), &mut order);
    }
    for t in &sc.types {
        let names = std::iter::once(t.name.as_str()).chain(also_of(&t.name));
        hit(Item::Entity(t.name.clone()), Fields::new(names, t.tags.iter().map(|s| s.as_str()), [t.description.as_str()]), &mut order);
    }
    for &i in &sc.words {
        let g = &ont.glossary[i];
        hit(Item::Word(i), Fields::new([g.term.as_str()], [], [g.description.as_str()]), &mut order);
    }
    for c in &sc.guards {
        hit(Item::Guard(c.id.clone()), Fields::new([c.id.as_str(), c.name.as_str()], c.tags.iter().map(|s| s.as_str()), [c.description.as_str(), c.rationale.as_str()]), &mut order);
    }
    for m in &sc.metrics {
        hit(Item::Metric(m.name.clone()), Fields::new([m.name.as_str()], m.tags.iter().map(|s| s.as_str()), [m.description.as_str()]), &mut order);
    }
    for f in &sc.functions {
        hit(Item::Function(f.name.clone()), Fields::new([f.name.as_str()], f.tags.iter().map(|s| s.as_str()), [f.description.as_str()]), &mut order);
    }
    for s in &sc.sources {
        hit(Item::Source(s.connection.clone()), Fields::new([s.connection.as_str()], [], [s.description.as_str()]), &mut order);
    }
    let Some(best) = hits.values().copied().max() else { return Vec::new() };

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
                // its blocking rules are part of its item; the others are hops
                sc.memo.rules(n).iter().filter(|c| c.severity != Severity::Block).for_each(|c| hop(Item::Guard(c.id.clone()), s));
            }
            Item::Entity(n) => {
                sc.memo.actions_taking(n).into_iter().for_each(|a| hop(Item::Action(a.to_string()), s));
                sc.memo.rules(n).iter().filter(|c| c.severity != Severity::Block).for_each(|c| hop(Item::Guard(c.id.clone()), s));
                if let Some(b) = ont.types.get(n).and_then(|t| t.source.as_ref()) {
                    hop(Item::Source(b.connection.clone()), s);
                }
                // the words that mean it, as "return" -> Refund
                also.get(n).into_iter().flatten().for_each(|&i| hop(Item::Word(i), s));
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
                }
            }
            _ => {}
        }
    }

    let mut out: Vec<Cand> = Vec::new();
    let all: HashSet<&Item> = hits.keys().chain(hops.keys()).collect();
    for item in all {
        let h = hits.get(item).copied().unwrap_or(0);
        let p = hops.get(item).copied().unwrap_or(0);
        let score = h.max(p);
        if score * 4 < best {
            continue;
        }
        let is_hit = h >= p;
        let tier = match item {
            Item::Action(_) if is_hit => 1,
            Item::Entity(_) if is_hit => 2,
            Item::Word(_) => 3,
            Item::Action(_) | Item::Entity(_) | Item::Guard(_) => 4,
            _ => 5,
        };
        out.push(Cand { item: item.clone(), tier, score, order: order.get(item).copied().unwrap_or(usize::MAX) });
    }
    out.sort_by_key(|c| (c.tier, Reverse(c.score), c.item.rank(), c.order));
    out
}

/// The parts of a task's answer, in the order they are written.
const ACT: usize = 0;
const ENT: usize = 1;
const RULES: usize = 2;
const WORDS: usize = 3;
const METRICS: usize = 4;
const FUNCTIONS: usize = 5;
const SOURCES: usize = 6;

/// A task with hits: what bears on it, tier by tier, best score first, whole items only.
fn task_summary(sc: &Scope, task: &str, max: usize, ceiling: usize) -> String {
    let ont = sc.ont;
    let cands = rank(sc, &task_words(task));
    if cands.is_empty() {
        return short_summary(sc, Some(task), max, ceiling);
    }
    // the calls for more, chosen from what the task reaches before anything is filled
    let mut more: Vec<String> = Vec::new();
    if let Some(a) = cands.iter().find_map(|c| match &c.item {
        Item::Action(n) if !sc.memo.rules(n).is_empty() => Some(n),
        _ => None,
    }) {
        more.push(format!("constraints_for({})", json!(a)));
    }
    let top_entity = cands.iter().find_map(|c| match &c.item {
        Item::Entity(n) => Some(n.as_str()),
        _ => None,
    });
    let top = top_entity.map(|s| s.to_string()).or_else(|| {
        cands.first().map(|c| match &c.item {
            Item::Word(i) => ont.glossary[*i].means.clone(),
            Item::Action(n) | Item::Entity(n) | Item::Guard(n) | Item::Metric(n) | Item::Function(n) | Item::Source(n) | Item::Area(n) => n.clone(),
        })
    });
    if let Some(t) = &top {
        more.push(format!("describe({})", json!(t)));
    }
    more.extend(area_call(sc, top_entity));

    let shown_task = cap(task, TASK_SHOWN, 120);
    let pre = format!("{} · for: \"{}\"   (", title(sc), shown_task);
    let post = format!(" of {} words)\n\n", max);
    let frame = fit_frame(Frame::new(sc, pre, post, max, more), max);
    let secs = vec![
        Sec::new("Actions", false),
        Sec::new("Entities", false),
        Sec::new("Rules", false),
        Sec::new("Words", true),
        Sec::new("Metrics", false),
        Sec::new("Functions", false),
        Sec::new("Sources", false),
    ];
    let mut d = Draft::new(sc, frame, secs, max, ceiling);
    // a rule that an action or entity still to come would write waits for it, so it is written
    // under it in full rather than on a line of its own with only its id under the action
    let mut waiting: Vec<(Item, &Item)> = Vec::new();
    for (k, c) in cands.iter().enumerate() {
        if d.shown.contains(&c.item) {
            continue;
        }
        let item = c.item.clone();
        match &c.item {
            Item::Action(n) | Item::Entity(n) => {
                if matches!(c.item, Item::Action(_)) {
                    d.add_action(n);
                } else {
                    d.add_entity(n);
                }
                let mine: Vec<&Item> = waiting.iter().filter(|(w, _)| *w == c.item).map(|(_, g)| *g).collect();
                waiting.retain(|(w, _)| *w != c.item);
                for g in mine {
                    d.place_guard(g);
                }
            }
            Item::Guard(id) => {
                let block = ont.constraint(id).is_some_and(|g| g.severity == Severity::Block);
                let writer = cands[k + 1..].iter().map(|c2| &c2.item).find(|it| {
                    !d.shown.contains(*it)
                        && match it {
                            Item::Action(a) => sc.memo.rules(a).iter().any(|x| x.id == *id),
                            Item::Entity(e) => block && sc.memo.rules(e).iter().any(|x| x.id == *id),
                            _ => false,
                        }
                });
                match writer {
                    Some(w) => waiting.push((w.clone(), &c.item)),
                    None => d.place_guard(&c.item),
                }
            }
            Item::Word(i) => {
                d.try_add(WORDS, item, vec![word_entry(ont, *i)], Vec::new());
            }
            Item::Metric(n) => {
                if let Some(m) = ont.metrics.get(n) {
                    d.try_add(METRICS, item, vec![metric_entry(ont, m)], Vec::new());
                }
            }
            Item::Function(n) => {
                if let Some(f) = ont.functions.get(n) {
                    d.try_add(FUNCTIONS, item, vec![function_entry(f)], Vec::new());
                }
            }
            Item::Source(n) => {
                if let Some(s) = ont.sources.get(n) {
                    d.try_add(SOURCES, item, vec![source_entry(sc, s)], Vec::new());
                }
            }
            Item::Area(_) => {}
        }
    }
    // each action and entity is shown only by its own turn, so nothing should still wait; if
    // anything does, it gets its line now rather than being lost
    for (_, g) in waiting {
        d.place_guard(g);
    }
    d.render()
}

impl Draft<'_, '_> {
    /// An action never goes in alone: in full with its blocking rules, or with their count and the
    /// call that lists them, or not at all.
    fn add_action(&mut self, name: &str) {
        let (ont, sc) = (self.sc.ont, self.sc);
        let Some(a) = ont.action(name) else { return };
        let item = Item::Action(a.name.clone());
        let rules = sc.memo.blocking(name);
        let ids: Vec<Item> = rules.iter().map(|r| Item::Guard(r.id.clone())).collect();
        let mut lines = action_head(a);
        lines.extend(rule_lines(ont, &rules, &self.shown, "checks", CHECKS_CONT));
        if rules.is_empty() {
            lines.push("  checks: 0 blocking".to_string());
        }
        if !self.try_add(ACT, item.clone(), lines, ids) && !rules.is_empty() {
            let mut lines = action_head(a);
            lines.push(format!("  checks: {} blocking, not shown: constraints_for({})", rules.len(), json!(a.name)));
            self.try_add(ACT, item, lines, Vec::new());
        }
    }

    /// An entity with the blocking rules on it, or with their count and the call that lists them.
    fn add_entity(&mut self, name: &str) {
        let (ont, sc) = (self.sc.ont, self.sc);
        let Some(t) = ont.types.get(name) else { return };
        let item = Item::Entity(t.name.clone());
        let rules = sc.memo.blocking(name);
        let ids: Vec<Item> = rules.iter().map(|r| Item::Guard(r.id.clone())).collect();
        let mut lines = vec![entity_line(ont, t)];
        lines.extend(rule_lines(ont, &rules, &self.shown, "rules", RULES_CONT));
        if !self.try_add(ENT, item.clone(), lines, ids) && !rules.is_empty() {
            let lines = vec![entity_line(ont, t), format!("  rules: {} blocking, not shown: constraints_for({})", rules.len(), json!(t.name))];
            self.try_add(ENT, item, lines, Vec::new());
        }
    }

    /// A guardrail on its own: a warning under the shown action that runs it, a blocking rule a
    /// shown action runs nowhere else (it is there already, or counted with the call that lists
    /// it, and a line of its own would contradict "not shown"), anything else under Rules.
    fn place_guard(&mut self, item: &Item) {
        let (ont, sc) = (self.sc.ont, self.sc);
        let Item::Guard(id) = item else { return };
        let Some(g) = ont.constraint(id) else { return };
        if self.shown.contains(item) {
            return;
        }
        let under = self.secs[ACT].entries.iter().position(|e| matches!(&e.item, Item::Action(a) if sc.memo.rules(a).iter().any(|x| x.id == *id)));
        match (under, g.severity) {
            (Some(_), Severity::Block) => {}
            (Some(i), _) => {
                self.try_attach(ACT, i, format!("{}{}", CHECKS_CONT, rule_text(ont, g, true)), item.clone());
            }
            (None, _) => {
                self.try_add(RULES, item.clone(), vec![rule_alone(ont, g)], Vec::new());
            }
        }
    }
}

/// No task, or a task that matches nothing: the whole space (or area) cut to the budget by
/// importance. Actions with who approves them, then the blocking rules, then the areas.
fn short_summary(sc: &Scope, task: Option<&str>, max: usize, ceiling: usize) -> String {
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

    let (pre, post) = match task {
        None => (format!("{} · short summary   (", title(sc)), format!(" of {} words)\n{}\n\n", max, sc.counts_line())),
        Some(t) => {
            let shown_task = cap(t, TASK_SHOWN, 120);
            let whole = match &sc.area {
                Some(a) => format!("the whole of {}", a),
                None => "the whole space".to_string(),
            };
            (
                format!("{} · for: \"{}\"   (", title(sc), shown_task),
                format!(" of {} words)\nNothing here matches \"{}\". This is {}, cut to {} words.\n\n{}\n\n", max, shown_task, whole, max, sc.counts_line()),
            )
        }
    };
    let frame = fit_frame(Frame::new(sc, pre, post, max, more), max);
    let secs = vec![Sec::new("Actions (approval)", false), Sec::new("Blocking rules", true), Sec::new("Areas", false)];
    let mut d = Draft::new(sc, frame, secs, max, ceiling);
    for a in &sc.actions {
        // an action is never shown freer than it is: its line counts its blocking rules
        let n = sc.memo.blocking(&a.name).len();
        let count = match n {
            0 => String::new(),
            1 => ", 1 blocking rule".to_string(),
            _ => format!(", {} blocking rules", n),
        };
        d.try_add(0, Item::Action(a.name.clone()), vec![format!("{} ({}){}", a.name, approval(a), count)], Vec::new());
    }
    let mut blocks: Vec<&Constraint> = sc.guards.iter().copied().filter(|c| c.severity == Severity::Block).collect();
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    for c in blocks {
        d.try_add(1, Item::Guard(c.id.clone()), vec![format!("{}{} {}", c.id, unverified(ont, TKind::Guardrail, &c.id), one_line(&c.name))], Vec::new());
    }
    for (area, list) in &sc.areas {
        let best = sc.most_linked(list, AREA_NAMES);
        let names: Vec<&str> = best.iter().map(|t| t.name.as_str()).collect();
        let also: Vec<Item> = best.iter().map(|t| Item::Entity(t.name.clone())).collect();
        let item = Item::Area(area.clone());
        if !d.try_add(2, item.clone(), vec![format!("{} ({}): {}", area, list.len(), names.join(", "))], also) {
            d.try_add(2, item, vec![format!("{} ({})", area, list.len())], Vec::new());
        }
    }
    d.render()
}

/// A header and footer longer than the budget (only a space with a very long name, or areas with
/// very long names, could do it) give up their calls for more, all but the first.
fn fit_frame(mut frame: Frame, max: usize) -> Frame {
    while frame.more.len() > 1 && frame.head_w + word_count(&frame.footer(&Tally::default())) > max {
        frame.more.pop();
    }
    frame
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
    let w = one_line(&a.requires_approval_from);
    if w.is_empty() {
        "none".to_string()
    } else {
        w
    }
}

/// `refund_order(order: Order, rma: Return)` and `  approval: Support Lead`.
fn action_head(a: &ActionDef) -> Vec<String> {
    let inputs: Vec<String> = a.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect();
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

/// The rules under an action (`checks:`) or an entity (`rules:`), one a line, the ids lined up.
fn rule_lines(ont: &Ontology, rules: &[&Constraint], shown: &HashSet<Item>, label: &str, cont: &str) -> Vec<String> {
    rules
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let text = rule_text(ont, c, !shown.contains(&Item::Guard(c.id.clone())));
            if i == 0 {
                format!("  {}: {}", label, text)
            } else {
                format!("{}{}", cont, text)
            }
        })
        .collect()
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
        match summary(ont, &Ask { area, task, max_words }, CEIL) {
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
            if let Some(id) = l.split_whitespace().next().filter(|_| section == "Rules") {
                assert!(!shown.iter().any(|a| ont.constraints_for(a).iter().any(|c| c.id == id)), "{} is on its own line, but a shown action runs it:\n{}", id, text);
            }
            for a in ont.actions.values() {
                let blocking = blocking_of(ont, &a.name);
                if section == "Actions" && l.starts_with(&format!("  {}(", a.name)) {
                    let block: Vec<&str> = lines[i + 1..].iter().take_while(|x| x.starts_with("    ")).copied().collect();
                    let compact = format!("checks: {} blocking, not shown: constraints_for({})", blocking.len(), json!(a.name));
                    if blocking.is_empty() {
                        assert!(block.iter().any(|x| x.trim() == "checks: 0 blocking"), "{} says it has no blocking rule:\n{}", a.name, text);
                    } else if !block.iter().any(|x| x.trim() == compact) {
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
        assert!(summary(&ont, &Ask::default(), CEIL).is_none());
        assert!(summary(&ont, &Ask { area: Some("Fulfilment"), ..Default::default() }, CEIL).is_none());
        assert!(summary(&ont, &Ask { max_words: Some(300), ..Default::default() }, CEIL).is_some());
        assert!(summary(&ont, &Ask { task: Some("refund"), ..Default::default() }, CEIL).is_some());
    }

    #[test]
    fn fifty_words_an_empty_task_and_an_unknown_area_are_refused_in_words() {
        let ont = folder("examples/ecommerce");
        let refused = |a: Ask| match summary(&ont, &a, CEIL) {
            Some(Err(e)) => e,
            other => panic!("expected a refusal: {:?}", other),
        };
        let e = refused(Ask { max_words: Some(50), ..Default::default() });
        assert!(e.contains("a summary needs at least 100 words to say what it left out"), "{}", e);
        assert!(e.starts_with("max_words is 50"), "{}", e);
        assert!(refused(Ask { task: Some("refund"), max_words: Some(99), ..Default::default() }).contains("at least 100 words"));
        assert!(refused(Ask { task: Some("   "), ..Default::default() }).starts_with("task is empty"));
        assert_eq!(refused(Ask { area: Some("Nowhere"), task: Some("refund"), ..Default::default() }), ont.find_area("Nowhere").unwrap_err());
        // 100 is the least it takes
        assert_fits(&answer(&ont, None, None, Some(MIN_WORDS)), MIN_WORDS, CEIL, "100 words");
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
                ("ontology.yaml", "name: t\n"),
                ("types/plan.yaml", "type: Plan\ndescription: A pricing plan.\nproperties: { plan_id: { type: string, key: true, description: id } }\n"),
                ("types/order.yaml", "type: Order\ndescription: One checkout.\nproperties: { order_id: { type: string, key: true, description: id } }\n"),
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
        assert!(text.contains("\n  refund_order(order: Order, rma: Return, payment_method: PaymentMethod)\n"), "{}", text);
        assert!(text.contains("    approval: Support Lead above $500; Risk if the customer is fraud-flagged\n"), "{}", text);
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
            for max in [100, 300, 600, 2000] {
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
                let text = summary(&ont, &Ask { task, max_words: Some(2000), ..Default::default() }, 1500).unwrap().unwrap();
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
                ("ontology.yaml", "name: depot\ndomains:\n  - name: Depot\n    types: [Parcel]\n"),
                ("types/parcel.yaml", "type: Parcel\ndescription: One box that leaves the depot.\nproperties: { parcel_id: { type: string, key: true, description: id }, weight_kg: { type: number, description: w } }\n"),
                ("actions/ship_parcel.yaml", "action: ship_parcel\ndescription: Send a parcel on its way.\ninputs: { parcel: Parcel }\nrequires_approval_from: Depot lead\n"),
                ("constraints/ship.yaml", &format!("constraints:\n{}", rules)),
            ],
        )
    }

    #[test]
    fn a_budget_too_small_for_an_actions_rules_gives_their_count_and_the_call() {
        let (d, ont) = depot();
        let text = answer(&ont, None, Some("ship a parcel"), Some(100));
        assert_fits(&text, 100, CEIL, "depot at 100");
        assert!(text.contains("\n  ship_parcel(parcel: Parcel)\n    approval: Depot lead\n    checks: 8 blocking, not shown: constraints_for(\"ship_parcel\")\n"), "{}", text);
        // no rule of it on a line of its own either, which would read as "these are all"
        assert!(!text.contains("S-1"), "{}", text);
        assert_protected(&ont, &text);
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
        let text = answer(&ont, Some("fulfilment"), Some("refund an order"), Some(300));
        assert_fits(&text, 300, CEIL, "fulfilment");
        assert!(text.starts_with("# lumen-ecommerce · Fulfilment · for: \"refund an order\""), "{}", text);
        assert!(text.contains("\n  Shipment: One parcel for one order."), "{}", text);
        assert!(!text.contains("refund_order"), "{}", text);
        assert!(!text.lines().any(|l| l.starts_with("  Order:") || l.starts_with("  Return:")), "{}", text);
        assert!(text.contains("More: constraints_for(\"reroute_shipment\"), describe(\"Shipment\"), summary(area=\"Fulfilment\")"), "{}", text);
        // the source names only what it feeds in the area
        assert!(text.contains("  shop_files (csv): Shipment\n"), "{}", text);
        // Left out counts the area's things only
        assert!(text.contains("Left out: 1 entity, every field."), "{}", text);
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
        assert_eq!(lines.next().unwrap(), "12 entities · 13 links · 25 rules · 5 actions · 6 data sources");
        assert!(text.contains("\n  refund_order (Support Lead above $500; Risk if the customer is fraud-flagged), 6 blocking rules\n"), "{}", text);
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
                ("ontology.yaml", "name: depot\n"),
                ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
                ("types/parcel.yaml", "type: Parcel\ndescription: One box that leaves the depot.\nproperties: { parcel_id: { type: string, key: true, description: id }, weight_kg: { type: number, description: w } }\nsource: { connection: wh, table: parcels, key: parcel_id }\n"),
                ("actions/ship_parcel.yaml", "action: ship_parcel\ndescription: Send a parcel on its way.\ninputs: { parcel: Parcel }\nrequires_approval_from: Depot lead\n"),
                ("constraints/ship.yaml", "constraints:\n  - { id: S-1, name: a parcel weighs something, applies_to: ship_parcel, rule: 'parcel.weight_kg > 0', severity: block }\n"),
                ("glossary.yaml", "terms:\n  - { term: box, means: Parcel }\n"),
                ("logic/m.yaml", "metrics:\n  - metric: parcels_shipped\n    description: Parcels that left the depot.\n    source: { connection: wh, table: parcels, measure: count }\n"),
            ],
        );
        // an agent proposed all four, and nobody has reviewed them
        let mut book = TrustBook::default();
        for (k, name) in [(TKind::Guardrail, "S-1"), (TKind::Binding, "Parcel"), (TKind::Term, "box"), (TKind::Metric, "parcels_shipped")] {
            let of = crate::trust::fingerprint(&crate::trust::things(&ont, k)[name]);
            let rec = TrustRecord { grade: Grade::Proposed, by: "agent via MCP".into(), at: "2026-12-01".into(), of, against: None, note: None };
            crate::trust::entries_mut(&mut book, k).insert(name.to_string(), rec);
        }
        ont.set_trust(Some(book));
        let smallest = |task: Option<&str>, shows: &dyn Fn(&str) -> bool| -> String {
            (MIN_WORDS..=400).map(|max| answer(&ont, None, task, Some(max))).find(|t| shows(t)).unwrap_or_else(|| panic!("never shown:\n{}", answer(&ont, None, task, Some(400))))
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
        // hop from Supplier, so it comes later
        let ont = folder("examples/supply-chain");
        let text = answer(&ont, None, Some("reorder stock from a supplier"), Some(250));
        assert_fits(&text, 250, CEIL, "supply chain");
        assert!(text.contains("            CT-003 (block) Contract must belong to the named supplier\n"), "{}", text);
        assert!(!text.contains("\nRules\n"), "{}", text);
        assert_protected(&ont, &text);
    }

    #[test]
    fn a_large_space_stays_within_both_limits_and_says_what_it_left_out() {
        // 12 areas of 50 linked entities, an action on every fifth with three blocking rules and a warning
        let mut files: Vec<(String, String)> = Vec::new();
        let mut man = String::from("name: big\ndomains:\n");
        let mut rules = String::from("constraints:\n");
        for a in 0..12 {
            let names: Vec<String> = (0..50).map(|i| format!("Thing{}x{}", a, i)).collect();
            man.push_str(&format!("  - name: Area {}\n    types: [{}]\n", a, names.join(", ")));
            for i in 0..50 {
                files.push((format!("types/t{}_{}.yaml", a, i), format!("type: Thing{}x{}\ndescription: An order thing, number {}.\nproperties: {{ id: {{ type: string, key: true, description: id }} }}\nrelationships:\n  next_one: {{ to: Thing{}x{}, cardinality: many-to-one, description: n }}\n", a, i, i, a, (i + 1) % 50)));
                if i % 5 == 0 {
                    files.push((format!("actions/a{}_{}.yaml", a, i), format!("action: refund_order_{}_{}\ndescription: Refund it.\ninputs: {{ thing: Thing{}x{} }}\nrequires_approval_from: Lead {}\n", a, i, a, i, a)));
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
}
