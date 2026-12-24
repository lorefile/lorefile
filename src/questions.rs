//! Known questions (preview `known-questions@1`, 0.4.22, `specs/2026-12-16-known-questions.md`): the
//! questions a business really asks, each with the recipe that answers it and the name of the person who
//! checked it. A file whose top key is `questions:` (by habit `logic/questions.yaml`) holds them, and the
//! `questions:` section of `trust.yaml` holds their grades, both behind the preview.
//!
//! ```yaml
//! questions:
//!   - question: open_issues_by_agreement
//!     asks: Which agreements have an open issue?
//!     answer: List every Agreement that has at least one AgreementIssue whose status is open. …
//!     uses: [Agreement, AgreementIssue.status, Partner.name]
//!     run: { connection: acme_warehouse, sql: "select …" }
//! ```
//!
//! A recipe may also be up to six calls on MCP servers, in order (`run: { connection, steps: [{ tool, params, keep }] }`,
//! 0.4.37): what one call keeps passes to the next in words (`from step 1`), never in a template language.
//!
//! Lorefile keeps the recipe. It never runs it, never holds a login and never fetches a row: no code path
//! here reads `run`, but to show it and check its shape. Only a person makes a recipe checked, through the
//! check flow a metric has (`record_check`, confirmed on the page). A check lapses when anything it uses
//! changes (the fingerprint covers each used definition's), and the words "Checked answer" are said only
//! when it stands and is not past its re-check date.

use crate::ontology::Ontology;
use crate::schema::{Decision, Grade, Retired, TypeDef};
use crate::trust::{Kind as TKind, Status};
use crate::validate::{Diag, Level, Subject};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;

/// The preview's name, as `preview:` holds it.
pub const PREVIEW: &str = "known-questions";

/// The kind a preview adds keys to, in `preview::KINDS`, and the subject a diagnostic names.
pub const KIND: &str = "question";

/// What the page and every answer say under a recipe.
pub const KEEPER: &str = "Lorefile keeps this recipe. It never runs it.";

/// One known question.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionDef {
    /// A short name, as a metric has one: `describe("open_issues_by_agreement")` opens it.
    #[serde(rename = "question")]
    pub name: String,
    /// The question, as a person asks it.
    pub asks: String,
    /// Other ways people ask the same thing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_asked: Vec<String>,
    /// The recipe in plain words: which rows, which filter, what to show. Never a result.
    pub answer: String,
    /// The definitions the recipe reads: entities, fields (`Entity.field`), links, metrics, functions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// The parts a person may change, each with a sentence; written `{{name}}` in the recipe.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, String>,
    /// What the AI runs with its own login: a query for a source, or a tool on another MCP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caveats: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decided: Vec<Decision>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired: Option<Retired>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub extra: IndexMap<String, Yaml>,
    /// When a person should check it again: a date, `2027-03-01`. Part of this preview.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::schema::scalar_opt")]
    pub review_by: Option<String>,
    #[serde(skip_deserializing)]
    pub file: String,
}

/// What the AI runs with its own login: `{connection, sql}`, `{connection, tool, params}`, or (0.4.37)
/// `{connection, steps}`: several calls, in order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub connection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, Yaml>,
    /// Several calls, in order (0.4.37, `MAX_STEPS` at most), each a tool on an MCP source: the run's own, unless the
    /// step names another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
}

/// One call of a known question's `run.steps` (0.4.37), shaped as an action's `runs.steps` (`schema::RunStep`), with
/// `params` as a run has them. What passes from one step to the next is said in words (`keep`, "from step 1"), never
/// in a template language: Lorefile runs none of it, the AI reads and follows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, Yaml>,
    /// What to keep from this call for a later step, in plain words: "the newest study's study_id".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keep: String,
    /// Another MCP source than the run's own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// The most steps a known question's `run` holds (0.4.37): a recipe a small model can follow.
pub const MAX_STEPS: usize = 6;
/// The Lorefile `run.steps` came in: an older copy refuses a questions file that has them (W153 says so).
pub const STEPS_SINCE: &str = "0.4.37";

impl Run {
    /// The source a step calls: its own `connection`, else the run's.
    pub fn step_connection<'a>(&'a self, s: &'a Step) -> &'a str {
        match s.connection.trim() {
            "" => self.connection.trim(),
            c => c,
        }
    }

    /// Every source the run calls: the run's own, then each step's own, once each.
    pub fn connections(&self) -> Vec<&str> {
        let mut out = vec![self.connection.trim()];
        for s in &self.steps {
            let c = self.step_connection(s);
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }
}

/// A file of known questions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionsFile {
    #[serde(default)]
    pub questions: Vec<QuestionDef>,
}

/// Every key a known question has: what the preview gates, and what `set_question` may change.
pub const KEYS: [&str; 15] = ["question", "asks", "also_asked", "answer", "uses", "params", "run", "owner", "caveats", "tags", "decided", "private", "retired", "extra", "review_by"];

/// The keys a person may change and keep a check: the words around the recipe.
pub const WORDS: [&str; 6] = ["asks", "also_asked", "caveats", "owner", "tags", "decided"];

/// The space turns the preview on (any revision).
pub fn is_on(ont: &Ontology) -> bool {
    ont.previews_on.iter().any(|n| n.name == PREVIEW)
}

// ---------------------------------------------------------------------------
// What a question uses
// ---------------------------------------------------------------------------

/// One name in `uses`, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Used {
    Entity(String),
    /// The entity and the field.
    Field(String, String),
    /// The entity it starts at and the link.
    Link(String, String),
    Metric(String),
    Function(String),
}

impl Used {
    /// The entity whose rows this reads, for a field or a link its entity's.
    pub fn entity(&self) -> Option<&str> {
        match self {
            Used::Entity(e) | Used::Field(e, _) | Used::Link(e, _) => Some(e),
            _ => None,
        }
    }

    /// The kind as JSON says it.
    pub fn kind(&self) -> &'static str {
        match self {
            Used::Entity(_) => "entity",
            Used::Field(..) => "field",
            Used::Link(..) => "link",
            Used::Metric(_) => "metric",
            Used::Function(_) => "function",
        }
    }

    /// What the self-test compares: an entity or a metric (a field or a link counts as its entity, a
    /// function as nothing: two right queries may read different columns).
    pub fn compared(&self) -> Option<String> {
        match self {
            Used::Entity(e) | Used::Field(e, _) | Used::Link(e, _) => Some(e.clone()),
            Used::Metric(m) => Some(m.clone()),
            Used::Function(_) => None,
        }
    }
}

/// A name as `uses` writes it, resolved against the space: an entity, `Entity.field`, `Entity.link`, a
/// metric or a function. Names are matched as written; an entity also in any case.
pub fn resolve(ont: &Ontology, name: &str) -> Option<Used> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    if let Some(m) = ont.metrics.get(n) {
        return Some(Used::Metric(m.name.clone()));
    }
    if let Some(f) = ont.functions.get(n) {
        return Some(Used::Function(f.name.clone()));
    }
    if let Some((e, rest)) = n.split_once('.') {
        let t = entity(ont, e)?;
        if t.properties.contains_key(rest) {
            return Some(Used::Field(t.name.clone(), rest.to_string()));
        }
        if ont.outgoing(&t.name).iter().any(|r| r.name == rest) {
            return Some(Used::Link(t.name.clone(), rest.to_string()));
        }
        return None;
    }
    entity(ont, n).map(|t| Used::Entity(t.name.clone()))
}

/// An entity by its name as written, or in another case (never by an also-called word: `uses` is exact).
fn entity<'o>(ont: &'o Ontology, name: &str) -> Option<&'o TypeDef> {
    ont.types.get(name).or_else(|| ont.types.values().find(|t| t.name.eq_ignore_ascii_case(name)))
}

/// What a wrong name in `uses` is told: for `Entity.field`, the fields of that entity spelled most like
/// it; else the names in the space spelled most like it.
pub fn near(ont: &Ontology, name: &str, n: usize) -> Vec<String> {
    let name = name.trim();
    if let Some((e, f)) = name.split_once('.') {
        if let Some(t) = entity(ont, e) {
            let links: Vec<String> = ont.outgoing(&t.name).iter().map(|r| r.name.clone()).collect();
            let names: Vec<&str> = t.properties.keys().map(|s| s.as_str()).chain(links.iter().map(|s| s.as_str())).collect();
            return crate::ontology::nearest(f, names, n).into_iter().map(|x| format!("{}.{}", t.name, x)).collect();
        }
    }
    let names = ont.types.keys().chain(ont.metrics.keys()).chain(ont.functions.keys());
    crate::ontology::nearest(name, names.map(|s| s.as_str()), n)
}

/// Every name in `uses` that resolves, in order.
pub fn used(ont: &Ontology, q: &QuestionDef) -> Vec<Used> {
    q.uses.iter().filter_map(|u| resolve(ont, u)).collect()
}

/// The area of a question: the area of the first entity it uses.
pub fn area_of(ont: &Ontology, q: &QuestionDef) -> Option<String> {
    used(ont, q).iter().find_map(|u| u.entity().map(str::to_string)).and_then(|e| ont.domain_of(&e))
}

// ---------------------------------------------------------------------------
// The fingerprint: a check covers the recipe and each definition it uses
// ---------------------------------------------------------------------------

/// The key under which a question's graded value carries the fingerprints of what it uses (never
/// written to a file), as a metric's carries the sources it reads.
pub const READS: &str = "reads";

/// Every question as it is graded (`trust::things` for `Kind::Question`): its keys but `file`, `extra`
/// and `review_by`, and under `reads` the fingerprint of each definition it uses: a metric's or a
/// function's recipe (its words left out), an entity's data binding (for a field or a link, its entity's).
/// Changing what it uses ends a check (decision 5); a review date or an icon never does.
pub fn graded_values(ont: &Ontology) -> IndexMap<String, Json> {
    let mut out = IndexMap::new();
    if ont.questions.is_empty() {
        return out;
    }
    let bindings = crate::trust::things(ont, TKind::Binding);
    let metrics = crate::trust::things(ont, TKind::Metric);
    let functions = crate::trust::things(ont, TKind::Function);
    for q in ont.questions.values() {
        let mut v = serde_json::to_value(q).unwrap_or(Json::Null);
        if let Some(m) = v.as_object_mut() {
            for k in ["file", "extra", "review_by"] {
                m.remove(k);
            }
        }
        let mut reads = serde_json::Map::new();
        for u in used(ont, q) {
            let (key, value) = match &u {
                Used::Metric(m) => (m.clone(), metrics.get(m).map(|v| crate::trust::recipe(TKind::Metric, v))),
                Used::Function(f) => (f.clone(), functions.get(f).map(|v| crate::trust::recipe(TKind::Function, v))),
                other => {
                    let e = other.entity().unwrap_or_default().to_string();
                    (e.clone(), Some(bindings.get(&e).cloned().unwrap_or(Json::Null)))
                }
            };
            reads.insert(key, json!(value.map(|v| crate::trust::fingerprint(&v)).unwrap_or_default()));
            // a field or a link it names is part of what it reads (0.4.22 review): its type, key, values and unit,
            // or a link's target, cardinality and the column it joins on. Their words are not.
            if let Some((k, part)) = part_of(ont, &u) {
                reads.insert(k, json!(crate::trust::fingerprint(&part)));
            }
        }
        v[READS] = Json::Object(reads);
        out.insert(q.name.clone(), v);
    }
    out
}

/// What a check covers of a field or a link a question names, keyed `Entity.name`: never its words.
fn part_of(ont: &Ontology, u: &Used) -> Option<(String, Json)> {
    match u {
        Used::Field(e, f) => {
            // as one form: `status: string` and `status: { type: string, description: … }` are the same field
            let spec = ont.types.get(e)?.properties.get(f)?.normalize();
            let mut j = serde_json::to_value(&spec).ok()?;
            if let Some(o) = j.as_object_mut() {
                o.retain(|k, _| matches!(k.as_str(), "type" | "key" | "required" | "values" | "unit"));
            }
            Some((format!("{e}.{f}"), j))
        }
        Used::Link(e, l) => {
            let r = ont.relationships.iter().find(|r| r.from == *e && r.name == *l)?;
            Some((format!("{e}.{l}"), json!({ "to": r.to, "cardinality": r.cardinality, "via": r.via, "source": r.source, "resolved": r.resolved })))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Where a question stands, and the sentence an AI says first
// ---------------------------------------------------------------------------

/// Where one known question stands: what the page sorts by, what Needs you counts and what picks the
/// sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Checked, the check stands and is not past its date: "Checked answer".
    Checked,
    /// Checked, the check stands, past its re-check date.
    Past,
    /// Was checked; something it uses (or its recipe) changed since.
    Lapsed,
    /// A person stands behind the words; nobody checked the result.
    Accepted,
    /// An AI saved it and nobody looked.
    Proposed,
    /// No grade that counts and no check to lapse: changed since a person accepted it, or never graded.
    Ungraded,
}

impl State {
    /// The id JSON carries.
    pub fn id(&self) -> &'static str {
        match self {
            State::Checked => "checked",
            State::Past => "past",
            State::Lapsed => "lapsed",
            State::Accepted => "accepted",
            State::Proposed => "proposed",
            State::Ungraded => "ungraded",
        }
    }
}

/// "1 Dec 2026" from "2026-12-01"; anything else as it is.
pub fn long_date(at: &str) -> String {
    chrono::NaiveDate::parse_from_str(at.trim(), "%Y-%m-%d").map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| at.trim().to_string())
}

/// The review date, when it is a date and before today.
pub fn past_date(q: &QuestionDef) -> Option<String> {
    let d = q.review_by.as_deref().map(str::trim).filter(|d| !d.is_empty())?;
    let day = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()?;
    (day < crate::review_dates::today()).then(|| d.to_string())
}

/// A question's grade, from the space's resolved grades.
pub fn status(ont: &Ontology, name: &str) -> Status {
    ont.graded.get(TKind::Question, name)
}

/// Where a question stands.
pub fn state(ont: &Ontology, q: &QuestionDef) -> State {
    let st = status(ont, &q.name);
    match (st.grade, st.record.as_ref()) {
        (Some(Grade::Checked), _) if past_date(q).is_some() => State::Past,
        (Some(Grade::Checked), _) => State::Checked,
        (Some(Grade::Accepted), _) => State::Accepted,
        (Some(Grade::Proposed), _) => State::Proposed,
        (None, Some(r)) if st.changed && r.grade == Grade::Checked => State::Lapsed,
        _ => State::Ungraded,
    }
}

/// What changed since a check, in words: "AgreementIssue's data changed on 9 Dec". Each used definition
/// whose own grade was given after the check, or that changed since its own grade; when none is found,
/// `None` (its recipe, or something it uses, changed behind Lorefile's back).
pub fn lapse_cause(ont: &Ontology, q: &QuestionDef) -> Option<(String, String)> {
    let st = status(ont, &q.name);
    let checked_at = st.record.as_ref().map(|r| r.at.trim().to_string()).unwrap_or_default();
    for u in used(ont, q) {
        let (k, name, words) = match &u {
            Used::Metric(m) => (TKind::Metric, m.clone(), format!("metric {m}")),
            Used::Function(f) => (TKind::Function, f.clone(), format!("function {f}")),
            other => {
                let e = other.entity().unwrap_or_default().to_string();
                (TKind::Binding, e.clone(), format!("{e}'s data"))
            }
        };
        let dep = ont.graded.get(k, &name);
        match dep.record.as_ref() {
            Some(r) if dep.changed || r.at.trim() > checked_at.as_str() => return Some((name, format!("{} changed on {}", words, crate::trust::short_date(&r.at)))),
            _ => {}
        }
    }
    None
}

/// The sentence an AI says first, for one known question (Part 4's fixed forms).
pub fn say(ont: &Ontology, q: &QuestionDef) -> String {
    let st = status(ont, &q.name);
    let Some(r) = st.record.as_ref() else {
        return "Known question, not reviewed. Nobody has accepted or checked this recipe.".into();
    };
    let who = crate::trust::who_said(&r.by);
    let when = long_date(&r.at);
    match state(ont, q) {
        State::Checked => {
            let against = r.against.as_deref().map(str::trim).filter(|a| !a.is_empty()).map(|a| format!(" against {a}")).unwrap_or_default();
            let by = q.review_by.as_deref().map(str::trim).filter(|d| !d.is_empty()).map(|d| format!(" Re-check by {}.", long_date(d))).unwrap_or_default();
            format!("Checked answer. {who} checked this recipe on {when}{against}.{by}")
        }
        State::Past => format!("Checked by {who} on {when}. Past its re-check date ({}).", long_date(q.review_by.as_deref().unwrap_or_default())),
        State::Lapsed => match lapse_cause(ont, q) {
            Some((_, cause)) => format!("Was checked by {who} on {when}. {cause}, so the check no longer stands."),
            None => format!("Was checked by {who} on {when}. Its recipe or something it uses changed since, so the check no longer stands."),
        },
        State::Accepted => format!("Known question, accepted by {who} on {when}. Nobody has checked its result against real rows."),
        State::Proposed if crate::trust::imported_by_person(r) => format!("Known question, not reviewed. {who} imported this recipe on {when} and nobody has reviewed it."),
        State::Proposed => format!("Known question, not reviewed. An AI saved this recipe on {when} and no person has looked at it."),
        State::Ungraded => format!("Known question, changed since {who} {} it on {when}. No person has reviewed the new version.", if r.grade == Grade::Proposed { "saved" } else { "accepted" }),
    }
}

/// What an AI is told to do with a question's recipe (`how`).
pub fn how(ont: &Ontology, q: &QuestionDef) -> String {
    let checked = state(ont, q) == State::Checked;
    let change = if q.params.is_empty() { "Change nothing in it." } else { "Change only the params." };
    let run = match &q.run {
        // several calls (0.4.37): in order, each on its own MCP server, what one keeps carried to the next
        Some(r) if !r.steps.is_empty() => format!("Follow `run.steps` in order, calling each step's tool on its MCP server with your own login. Pass on what a step says to keep: a param that says `from step N` is a value you take from that step's answer, never the words themselves. If you don't have a step's server, tell the person what its `connect` says. {}", change),
        Some(r) if r.tool.is_some() => format!("Call `{}` on {} with your own login, as `run` says. {}", r.tool.as_deref().unwrap_or_default(), r.connection, change),
        Some(r) => format!("Run `run` with your own login for {}. {}", r.connection, change),
        None => match used(ont, q).into_iter().find_map(|u| if let Used::Metric(m) = u { Some(m) } else { None }) {
            Some(m) => format!("Its recipe is metric {m}'s: describe(\"{m}\") gives its source. Apply `answer` on top of it."),
            None => "It has no query: build one from `answer` and the definitions in `uses`, and say you built it.".into(),
        },
    };
    if checked {
        format!("{run} If you change anything else, say \"Based on a checked answer, changed: …\" instead of \"Checked answer\".")
    } else {
        format!("{run} Start with the `say` sentence: this recipe is not a checked answer.")
    }
}

// ---------------------------------------------------------------------------
// The checks (E045 to E047, W187 to W193)
// ---------------------------------------------------------------------------

/// Words a question starts with ("Which agreements…", "How many…").
const QUESTION_WORDS: [&str; 30] = [
    "which", "what", "who", "whom", "whose", "when", "where", "why", "how", "is", "are", "was", "were", "do", "does", "did", "can", "could", "should", "will", "would", "has", "have", "had", "list", "show", "give", "tell", "find", "name",
];

/// Whether `asks` reads as a question people ask: it ends in "?" or starts with a question word, and it
/// doesn't start with an order ("Record…", "Keep…", "Always…", the starts W184 knows).
pub fn is_question(asks: &str) -> bool {
    let t = asks.trim();
    if t.is_empty() {
        return false;
    }
    let first = t.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let order = crate::decisions::RULE_STARTS.iter().any(|s| {
        let words: Vec<&str> = s.split(' ').collect();
        let have: Vec<String> = t.split_whitespace().take(words.len()).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_lowercase().replace('’', "'")).collect();
        have.len() == words.len() && have.iter().zip(&words).all(|(a, b)| a == b)
    });
    if order {
        return false;
    }
    t.ends_with('?') || t.ends_with('？') || QUESTION_WORDS.contains(&first.as_str())
}

/// A question's text without capitals and punctuation: what W189 and `match: "same"` compare.
pub fn plain(text: &str) -> String {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The `{{name}}` placeholders a text holds.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        let name = after[..j].trim().to_string();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
        rest = &after[j + 2..];
    }
    out
}

/// A statement's text with its comments and quoted parts taken out, and whether a `;` sits in it with more of the
/// statement after it (a last `;`, or one followed only by comments, is the statement's end).
fn bare_sql(sql: &str) -> (String, bool) {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::new();
    let mut semis: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' | '"' | '`' => {
                i += 1;
                while i < chars.len() && chars[i] != c {
                    i += 1;
                }
                i += 1;
                out.push(' ');
            }
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                out.push(' ');
            }
            // `/*! … */` is code to MySQL, never a comment (0.4.22 review)
            '/' if chars.get(i + 1) == Some(&'*') && chars.get(i + 2) != Some(&'!') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
                out.push(' ');
            }
            ';' => {
                semis.push(out.len());
                out.push(' ');
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    let semicolon = semis.iter().any(|&p| !out[p..].trim().is_empty());
    (out, semicolon)
}

/// Words that write, never inside a query that only reads.
/// Not `replace`: in a `select` it is a string function, or BigQuery's `SELECT * REPLACE` (0.4.22 review).
const WRITES: [&str; 15] = ["insert", "update", "delete", "merge", "drop", "create", "alter", "truncate", "grant", "revoke", "copy", "call", "execute", "exec", "attach"];

/// Whether a recipe's query is one statement that only reads: it starts with `select` or `with` (as the
/// `query` tool asks), holds one statement (a `;` only at the end), and no word in it writes. `Err` says
/// what is wrong.
pub fn read_only(sql: &str) -> Result<(), String> {
    let t = sql.trim();
    let (bare, semicolon) = bare_sql(t);
    if bare.trim().is_empty() {
        return Err("it is empty".into());
    }
    if semicolon {
        return Err("it holds more than one statement".into());
    }
    let words: Vec<String> = bare.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(|w| w.to_ascii_lowercase()).collect();
    match words.first().map(String::as_str) {
        Some("select") | Some("with") => {}
        Some(w) => return Err(format!("it starts with `{w}`, not `select` or `with`")),
        None => return Err("it is empty".into()),
    }
    // `{{partner}}` reads as a word too; a placeholder is never a writing word
    if let Some(w) = words.iter().find(|w| WRITES.contains(&w.as_str())) {
        return Err(format!("it holds `{w}`, which writes"));
    }
    // `replace` reads as a function or `SELECT * REPLACE`; `REPLACE INTO` (SQLite, MySQL) writes (0.4.22 review)
    if words.windows(2).any(|p| p[0] == "replace" && p[1] == "into") {
        return Err("it holds `replace into`, which writes".into());
    }
    Ok(())
}

/// What in a recipe looks like a value from the data or a secret (W192): an email address, a password,
/// a token or a key. Each as `(where, why)`.
pub fn values_in_recipe(q: &QuestionDef) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let mut texts: Vec<(String, String)> = vec![("`answer`".into(), q.answer.clone())];
    // how people ask is said back too (W187 quotes `asks`): an email or a key there is as wrong (0.4.22 review)
    texts.push(("`asks`".into(), q.asks.clone()));
    for (i, a) in q.also_asked.iter().enumerate() {
        texts.push((format!("`also_asked` {}", i + 1), a.clone()));
    }
    if !q.caveats.trim().is_empty() {
        texts.push(("`caveats`".into(), q.caveats.clone()));
    }
    if let Some(r) = &q.run {
        if let Some(s) = &r.sql {
            texts.push(("`run.sql`".into(), s.clone()));
        }
        for (k, v) in &r.params {
            texts.push((format!("`run.params.{k}`"), crate::ontology::yaml_words(v)));
        }
        // each step's params and words (0.4.37)
        for (i, s) in r.steps.iter().enumerate() {
            for (k, v) in &s.params {
                texts.push((format!("step {}'s `params.{k}`", i + 1), crate::ontology::yaml_words(v)));
            }
            for (k, t) in [("keep", &s.keep), ("description", &s.description)] {
                if !t.trim().is_empty() {
                    texts.push((format!("step {}'s `{k}`", i + 1), t.clone()));
                }
            }
        }
    }
    for (k, v) in &q.params {
        texts.push((format!("param `{k}`"), v.clone()));
    }
    for (at, text) in texts {
        let email = text.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '(' | ')' | ',' | '<' | '>' | '=')).any(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.');
            w.contains('@') && w.split('@').nth(1).is_some_and(|d| d.contains('.') && !d.starts_with('.')) && !w.starts_with('@')
        });
        if email {
            out.push((at.clone(), "holds an email address"));
            continue;
        }
        if let Some(why) = text.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '(' | ')' | ',')).find_map(crate::sheets::secret_value).or_else(|| crate::sheets::secret_value(&text)) {
            out.push((at, why));
        }
    }
    out
}

fn diag(level: Level, code: &'static str, q: &QuestionDef, message: String) -> Diag {
    Diag { level, code, message, file: q.file.clone(), subject: Some(Subject { kind: KIND, name: q.name.clone() }), pair: None }
}

/// What is wrong with a run's `steps` (0.4.37), as (code, words after "known question X's"): `steps` beside a query or
/// a tool, or more than `MAX_STEPS` (E046); a step whose own source isn't here (E008); a step on a source that is not
/// an MCP server, or that names no tool (E012), as for a binding. A step that calls the run's own source when that
/// source isn't here is E046's, said once for the run. `validate` and the save ops (`add_question`, `set_question`)
/// both read it, so a save is refused for what a check would call an error.
pub fn step_problems(ont: &Ontology, r: &Run) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if r.steps.is_empty() {
        return out;
    }
    let given = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
    let also: Vec<&str> = [("sql", given(&r.sql)), ("tool", given(&r.tool)), ("params", !r.params.is_empty())].into_iter().filter(|(_, on)| *on).map(|(k, _)| k).collect();
    if !also.is_empty() {
        out.push(("E046", format!("`run` has `steps` and also `{}`. Keep one: the steps, each with its own `tool` and `params`, or a single query or tool.", also.join("` and `"))));
    }
    if r.steps.len() > MAX_STEPS {
        out.push(("E046", format!("`run` has {} steps, and a known question has {MAX_STEPS} at most. Join some, or split it into two known questions.", r.steps.len())));
    }
    for (i, s) in r.steps.iter().enumerate() {
        let n = i + 1;
        let c = r.step_connection(s);
        match ont.sources.get(c) {
            None if s.connection.trim().is_empty() => {}
            None => out.push(("E008", format!("step {n} uses unknown connection `{c}`. Name a source under `sources/`, or leave the step's `connection` out to call the run's."))),
            Some(src) if !crate::mcp_source::is_mcp(src) => out.push(("E012", format!("step {n} runs on `{c}`, which is not an MCP source. Each step calls a tool on a `kind: mcp` source."))),
            Some(_) if s.tool.trim().is_empty() => out.push(("E012", format!("step {n} uses MCP source `{c}` but names no `tool`. Say which tool it calls."))),
            Some(_) => {}
        }
    }
    out
}

/// E045 to E047 and W187 to W193 (and E008 and E012 for a run's steps, 0.4.37): what is wrong with each known
/// question, each with the fix an AI hears when it saves (`fix_for`). Nothing when the space has none.
pub fn checks(ont: &Ontology) -> Vec<Diag> {
    let mut out = Vec::new();
    let retired = crate::retired::all(ont);
    // the plain words of each question's `asks` and `also_asked`, for W189
    let mut asked: Vec<(String, &str)> = Vec::new();
    for q in ont.questions.values() {
        let name = &q.name;
        // E045: `uses` names something that isn't here, or nothing at all
        if q.uses.is_empty() {
            out.push(diag(Level::Error, "E045", q, format!("known question {name} says no `uses`. Name the definitions its recipe reads: entities, fields (`Entity.field`), metrics or functions.")));
        }
        for u in &q.uses {
            if resolve(ont, u).is_some() {
                continue;
            }
            let near = near(ont, u, 1);
            let message = match u.split_once('.') {
                Some((e, f)) if entity(ont, e).is_some() => {
                    let e = entity(ont, e).map(|t| t.name.clone()).unwrap_or_default();
                    let guess = near.first().map(|n| format!(" Did you mean `{}`?", n.rsplit_once('.').map(|(_, b)| b).unwrap_or(n))).unwrap_or_default();
                    format!("known question {name} uses `{u}`: no field `{e}.{f}`.{guess}")
                }
                Some((e, _)) => format!("known question {name} uses `{u}`: there is no entity `{e}` here.{}", near_words(&near)),
                None => format!("known question {name} uses `{u}`, which is not a definition here.{}", near_words(&near)),
            };
            out.push(diag(Level::Error, "E045", q, message));
        }
        // E046: what to run, and where
        if let Some(r) = &q.run {
            let conn = r.connection.trim();
            if conn.is_empty() || !ont.sources.contains_key(conn) {
                out.push(diag(Level::Error, "E046", q, format!("known question {name} runs on `{conn}`, which is not a source here. Name a source under `sources/` in `run.connection`.")));
            }
            if r.steps.is_empty() {
                match (r.sql.as_deref().map(str::trim).filter(|s| !s.is_empty()), r.tool.as_deref().map(str::trim).filter(|s| !s.is_empty())) {
                    (Some(_), Some(_)) => out.push(diag(Level::Error, "E046", q, format!("known question {name}'s `run` has both `sql` and `tool`. Keep one: a query for the source, or a tool on another MCP server."))),
                    (None, None) => out.push(diag(Level::Error, "E046", q, format!("known question {name}'s `run` says neither `sql` nor `tool`. Give the query (`sql`), or the tool and its `params`, or take `run` out."))),
                    _ => {}
                }
            }
            // steps (0.4.37): E046 for the run's shape, E008 and E012 for each step's source, as for a binding
            for (code, why) in step_problems(ont, r) {
                out.push(diag(Level::Error, code, q, format!("known question {name}'s {why}")));
            }
            // E047: the query only reads
            if let Some(sql) = r.sql.as_deref().filter(|s| !s.trim().is_empty()) {
                if let Err(why) = read_only(sql) {
                    out.push(diag(Level::Error, "E047", q, format!("known question {name}'s query is not one statement that only reads: {why}. A known question's query only reads. Take the rest out.")));
                }
            }
        }
        // W187: not a question
        if !is_question(&q.asks) {
            out.push(diag(Level::Warning, "W187", q, format!("known question {name} asks \"{}\", which is not a question people ask", cut(q.asks.trim(), 120))));
        }
        // W188: no recipe
        let names_metric = used(ont, q).iter().any(|u| matches!(u, Used::Metric(_)));
        if q.run.is_none() && !names_metric && q.answer.split_whitespace().count() < 12 {
            out.push(diag(Level::Warning, "W188", q, format!("known question {name} has no recipe: no `run`, no metric in `uses`, and `answer` is under 12 words")));
        }
        // W190: params and placeholders agree
        let mut written: Vec<String> = placeholders(&q.answer);
        if let Some(r) = &q.run {
            // a step's params, and what it keeps, may name a param too (0.4.37)
            let steps = r.steps.iter().flat_map(|s| s.params.values().map(crate::ontology::yaml_words).chain([s.keep.clone(), s.description.clone()]));
            for p in r.sql.iter().map(|s| placeholders(s)).chain(r.params.values().map(|v| placeholders(&crate::ontology::yaml_words(v)))).chain(steps.map(|t| placeholders(&t))) {
                for x in p {
                    if !written.contains(&x) {
                        written.push(x);
                    }
                }
            }
        }
        for p in written.iter().filter(|p| !q.params.contains_key(p.as_str())) {
            out.push(diag(Level::Warning, "W190", q, format!("known question {name} uses `{{{{{p}}}}}` and `params` doesn't say what it is")));
        }
        for p in q.params.keys().filter(|p| !written.contains(p)) {
            out.push(diag(Level::Warning, "W190", q, format!("known question {name} has the param `{p}`, which its recipe never uses (`{{{{{p}}}}}`)")));
        }
        // W191: the query reads another source than its entities are bound to
        if let Some(r) = &q.run {
            let conn = r.connection.trim();
            // with steps (0.4.37), any source a step calls is one it reads
            let reads = r.connections();
            for e in used(ont, q).iter().filter_map(|u| u.entity()).collect::<std::collections::BTreeSet<_>>() {
                if let Some(b) = ont.types.get(e).and_then(|t| t.source.as_ref()) {
                    if !b.connection.trim().is_empty() && !reads.contains(&b.connection.trim()) && ont.sources.contains_key(conn) {
                        out.push(diag(Level::Warning, "W191", q, format!("known question {name}'s query reads `{conn}`; {e} is bound to `{}`", b.connection.trim())));
                    }
                }
            }
        }
        // W192: values from the data, or secrets, in the recipe
        for (at, why) in values_in_recipe(q) {
            out.push(diag(Level::Warning, "W192", q, format!("known question {name}: {at} {why}")));
        }
        // W193: uses a retired definition
        for u in &q.uses {
            let Some(r) = retired.iter().find(|r| r.name == u.trim()) else { continue };
            let instead = r.retired.successor.as_deref().map(|s| format!(" Use `{s}` instead.")).unwrap_or_default();
            out.push(diag(Level::Warning, "W193", q, format!("known question {name} uses `{}`, which was retired on {}.{instead}", u.trim(), long_date(&r.retired.since))));
        }
        for text in std::iter::once(q.asks.as_str()).chain(q.also_asked.iter().map(String::as_str)) {
            let p = plain(text);
            if !p.is_empty() {
                asked.push((p, name.as_str()));
            }
        }
    }
    // W189: two questions ask the same thing (once each pair)
    let mut said: Vec<(String, String)> = Vec::new();
    for (i, (p, a)) in asked.iter().enumerate() {
        for (p2, b) in asked.iter().skip(i + 1) {
            if p == p2 && a != b && !said.iter().any(|(x, y)| (x == a && y == b) || (x == b && y == a)) {
                said.push((a.to_string(), b.to_string()));
                if let Some(q) = ont.questions.get(*b) {
                    out.push(diag(Level::Warning, "W189", q, format!("known questions {a} and {b} ask the same thing (\"{}\")", cut(p, 80))));
                }
            }
        }
    }
    out
}

fn near_words(near: &[String]) -> String {
    match near.first() {
        Some(n) => format!(" Did you mean `{n}`?"),
        None => String::new(),
    }
}

/// At most `n` characters, with "…" when cut.
pub fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>().trim_end())
    }
}

/// The fix an AI hears for each warning (`validate::fix_for`).
pub fn fix_for(d: &Diag) -> Option<String> {
    let name = d.subject.as_ref().map(|s| s.name.as_str()).unwrap_or("the question");
    Some(match d.code {
        "W187" => "This is a rule, not a question people ask. Put a rule in a description or a guardrail. Put something a person must settle in `decided` with `status: open`. Save a known question only for something people ask of the data, in their words.".to_string(),
        "W188" => format!("Say how: which rows, which filter, what to show (`answer`), or give the query that answers it (`run`), or name the metric it reads in `uses`: propose_patch `set_question {{question: {name}, …}}`."),
        "W189" => "Keep one. An AI picks between them at random. Put the other's words in the one you keep, under `also_asked`.".to_string(),
        "W190" => "Add each `{{name}}` to `params` with one sentence, or take it out of the recipe; take out a param the recipe never uses.".to_string(),
        "W191" => "Run the query on the source the entities are bound to, or say in `caveats` why it reads another.".to_string(),
        "W192" => "A recipe holds no values from the data. Make it a parameter (`{{name}}` in the recipe, one sentence in `params`), and never put a password, a token or a key here.".to_string(),
        "W193" => "Use what replaced it: change `uses` and the recipe (propose_patch `set_question`). If the question is no longer asked, retire it too.".to_string(),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// What the tools say about known questions
// ---------------------------------------------------------------------------

/// One question's state and grade, as a list row and `describe` carry it.
pub fn trust_json(ont: &Ontology, q: &QuestionDef) -> Json {
    let st = status(ont, &q.name);
    let mut j = st.to_json(TKind::Question);
    j["state"] = json!(state(ont, q).id());
    j["say"] = json!(say(ont, q));
    if state(ont, q) == State::Lapsed {
        if let Some((on, cause)) = lapse_cause(ont, q) {
            j["changed"] = json!({ "on": on, "words": cause });
        }
    }
    j
}

/// A known question's `run` as `can_answer` and `describe` give it. On an MCP source it carries that source's `connect`
/// block (0.4.37, `mcp_source::connect_block`): what the AI tells the person when it doesn't have the server. With
/// steps, each is numbered (`n`), names the source it calls (its own, else the run's) and carries that source's
/// `connect` block instead. A call whose tool (or an argument it passes) the server didn't list when an AI last sent
/// its tool list carries `tools_note` (0.4.37, `mcp_tools::note`).
pub fn run_json(ont: &Ontology, r: &Run) -> Json {
    let mut j = serde_json::to_value(r).unwrap_or(Json::Null);
    if r.steps.is_empty() {
        if let Some(c) = crate::mcp_source::connect_block(ont, &r.connection) {
            j["connect"] = c;
        }
        // the server didn't list its tool, or an argument it passes, when an AI last looked (0.4.37)
        if let Some(n) = r.tool.as_deref().and_then(|t| crate::mcp_tools::note(ont, &r.connection, t, r.params.keys())) {
            j["tools_note"] = json!(n);
        }
        return j;
    }
    let steps: Vec<Json> = r
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut one = json!({ "n": i + 1 });
            if let Json::Object(m) = serde_json::to_value(s).unwrap_or(Json::Null) {
                for (k, v) in m {
                    one[k] = v;
                }
            }
            let c = r.step_connection(s);
            one["connection"] = json!(c);
            if let Some(b) = crate::mcp_source::connect_block(ont, c) {
                one["connect"] = b;
            }
            if let Some(n) = crate::mcp_tools::note(ont, c, &s.tool, s.params.keys()) {
                one["tools_note"] = json!(n);
            }
            one
        })
        .collect();
    j["steps"] = json!(steps);
    j
}

/// `describe` of a known question: the whole question, its grade with `say`, `past_review`, its
/// decisions, and what it uses with each one's grade.
pub fn describe(ont: &Ontology, name: &str) -> Option<Json> {
    let q = ont.questions.get(name).or_else(|| ont.questions.values().find(|q| q.name.eq_ignore_ascii_case(name)))?;
    let mut j = json!({ "kind": "question", "name": q.name, "asks": q.asks, "answer": q.answer, "uses": q.uses, "file": q.file });
    if !q.also_asked.is_empty() {
        j["also_asked"] = json!(q.also_asked);
    }
    if !q.params.is_empty() {
        j["params"] = json!(q.params);
    }
    if let Some(r) = &q.run {
        // on an MCP server (0.4.37): where a person connects it and how they sign in; steps numbered
        j["run"] = run_json(ont, r);
    }
    for (k, v) in [("owner", &q.owner), ("caveats", &q.caveats)] {
        if !v.trim().is_empty() {
            j[k] = json!(v);
        }
    }
    if !q.tags.is_empty() {
        j["tags"] = json!(q.tags);
    }
    if let Some(a) = area_of(ont, q) {
        j["area"] = json!(a);
    }
    if let Some(d) = &q.review_by {
        j["review_by"] = json!(d);
    }
    if let Some(d) = past_date(q) {
        j["past_review"] = json!(format!("Past its re-check date ({}). A person should run it again and confirm the check.", long_date(&d)));
    }
    if !q.decided.is_empty() {
        j["decided"] = serde_json::to_value(&q.decided).unwrap_or(Json::Null);
    }
    if let Some(r) = &q.retired {
        j["retired"] = serde_json::to_value(r).unwrap_or(Json::Null);
    }
    if !q.extra.is_empty() {
        j["extra"] = serde_json::to_value(&q.extra).unwrap_or(Json::Null);
    }
    j["used"] = json!(uses_rows(ont, q));
    j["trust"] = trust_json(ont, q);
    j["how"] = json!(how(ont, q));
    j["note"] = json!(KEEPER);
    Some(j)
}

/// Each definition a question uses, with its grade, and whether it changed since the question's check.
pub fn uses_rows(ont: &Ontology, q: &QuestionDef) -> Vec<Json> {
    let lapsed = (state(ont, q) == State::Lapsed).then(|| lapse_cause(ont, q)).flatten().map(|(on, _)| on);
    q.uses
        .iter()
        .map(|u| match resolve(ont, u) {
            None => json!({ "name": u, "kind": "missing", "grade": "not here" }),
            Some(x) => {
                let (k, n) = match &x {
                    Used::Metric(m) => (TKind::Metric, m.clone()),
                    Used::Function(f) => (TKind::Function, f.clone()),
                    Used::Link(e, l) => (TKind::Link, format!("{e}.{l}")),
                    other => (TKind::Entity, other.entity().unwrap_or_default().to_string()),
                };
                let mut j = json!({ "name": u, "kind": x.kind(), "grade": ont.graded.get(k, &n).word() });
                if lapsed.as_deref() == x.entity().or(match &x { Used::Metric(m) | Used::Function(m) => Some(m.as_str()), _ => None }) {
                    j["changed"] = json!(true);
                }
                j
            }
        })
        .collect()
}

/// The known questions that use one entity (by itself, a field or a link of it): what `describe` of an
/// entity lists, and the line on its page.
pub fn using_entity<'o>(ont: &'o Ontology, entity: &str) -> Vec<&'o QuestionDef> {
    ont.questions.values().filter(|q| used(ont, q).iter().any(|u| u.entity().is_some_and(|e| e == entity))).collect()
}

/// `describe` of an entity gains `questions`: name, asks, state.
pub fn entity_rows(ont: &Ontology, entity: &str) -> Vec<Json> {
    using_entity(ont, entity).into_iter().map(|q| json!({ "name": q.name, "asks": q.asks, "state": state(ont, q).id() })).collect()
}

/// One row of `list(kind="question")` and the page's list.
pub fn row(ont: &Ontology, q: &QuestionDef) -> Json {
    let st = state(ont, q);
    let mut j = json!({ "name": q.name, "asks": q.asks, "state": st.id(), "grade": status(ont, &q.name).word(), "uses": q.uses, "file": q.file });
    if !q.owner.trim().is_empty() {
        j["owner"] = json!(q.owner);
    }
    if let Some(a) = area_of(ont, q) {
        j["area"] = json!(a);
    }
    if let Some(d) = &q.review_by {
        j["review_by"] = json!(d);
    }
    if let Some(r) = status(ont, &q.name).record {
        j["by"] = json!(crate::trust::who_said(&r.by));
        j["at"] = json!(r.at);
    }
    if st == State::Lapsed {
        if let Some((on, cause)) = lapse_cause(ont, q) {
            j["changed"] = json!({ "on": on, "words": cause });
        }
    }
    j
}

/// The filters `list` and `search` take, applied to one question.
pub fn keep(ont: &Ontology, q: &QuestionDef, area: Option<&str>, owner: Option<&str>, grade: Option<&str>, words: Option<&str>) -> bool {
    let area_ok = area.is_none_or(|a| area_of(ont, q).is_some_and(|x| x.eq_ignore_ascii_case(a.trim()) || x.to_lowercase().starts_with(&format!("{}/", a.trim().to_lowercase()))));
    let owner_ok = owner.is_none_or(|o| q.owner.trim().eq_ignore_ascii_case(o.trim()));
    let grade_ok = grade.is_none_or(|g| {
        let g = g.trim().to_lowercase();
        status(ont, &q.name).word() == g || state(ont, q).id() == g
    });
    let words_ok = words.is_none_or(|w| {
        let hay = format!("{} {} {} {}", q.name, ont.seen(&q.asks), q.also_asked.join(" "), ont.seen(&q.answer)).to_lowercase();
        w.to_lowercase().split_whitespace().all(|x| hay.contains(x))
    });
    area_ok && owner_ok && grade_ok && words_ok
}

/// How many questions stand where: what `summary`'s line, Needs you and the page's sidebar count.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Counts {
    pub total: usize,
    pub checked: usize,
    /// Lapsed: a re-check is needed.
    pub recheck: usize,
    /// Checked, past its date.
    pub past: usize,
    pub accepted: usize,
    pub proposed: usize,
}

pub fn counts(ont: &Ontology) -> Counts {
    let mut c = Counts::default();
    for q in ont.questions.values() {
        c.total += 1;
        match state(ont, q) {
            State::Checked => c.checked += 1,
            State::Past => c.past += 1,
            State::Lapsed => c.recheck += 1,
            State::Accepted => c.accepted += 1,
            State::Proposed | State::Ungraded => c.proposed += 1,
        }
    }
    c
}

/// The known questions an AI saved and nobody reviewed, and those changed since a person accepted them: what
/// Needs you's "in use, not reviewed" counts (a lapsed check has its own group, and a question nobody ever
/// graded is no more in use than any ungraded definition).
pub fn in_use(ont: &Ontology) -> usize {
    ont.questions.values().filter(|q| match state(ont, q) {
        State::Proposed => true,
        State::Ungraded => status(ont, &q.name).record.is_some(),
        _ => false,
    }).count()
}

/// What `summary`'s line tells an AI to do first.
pub const ASK_FIRST: &str = "Before you answer a question about numbers or rows, call can_answer.";
/// What it says instead to a caller that isn't offered `can_answer` (`--tools core` or `stable`, 0.4.37 review): a tool
/// it has, and not to call its answer a checked one.
pub const ASK_FIRST_WITHOUT: &str = "`can_answer`, which reads them, is not offered here: before you answer a question about numbers or rows, call `where_is` for where the rows live, and say your answer is not a checked one.";

/// `summary`'s line: "Known questions: 12 (7 checked, 2 need a re-check). Before you answer a question
/// about numbers or rows, call can_answer." `None` with the preview off or no question.
pub fn summary_line(ont: &Ontology) -> Option<String> {
    if !is_on(ont) || ont.questions.is_empty() {
        return None;
    }
    let c = counts(ont);
    let mut parts = vec![format!("{} checked", c.checked)];
    if c.recheck > 0 {
        parts.push(format!("{} need{} a re-check", c.recheck, if c.recheck == 1 { "s" } else { "" }));
    }
    if c.past > 0 {
        parts.push(format!("{} past {} re-check date", c.past, if c.past == 1 { "its" } else { "their" }));
    }
    Some(format!("Known questions: {} ({}). {}", c.total, parts.join(", "), ASK_FIRST))
}

/// The two counted groups Needs you gains: the questions whose check lapsed, one row per cause ("Partner
/// changed: 3 known questions"), and those past their re-check date.
pub fn needs(ont: &Ontology) -> (Vec<Json>, Vec<Json>) {
    let mut by_cause: IndexMap<String, Vec<Json>> = IndexMap::new();
    let mut past = Vec::new();
    for q in ont.questions.values() {
        match state(ont, q) {
            State::Lapsed => {
                let cause = lapse_cause(ont, q).map(|(on, _)| format!("{on} changed")).unwrap_or_else(|| "Its recipe or something it uses changed".into());
                by_cause.entry(cause).or_default().push(json!({ "name": q.name, "asks": q.asks, "say": say(ont, q) }));
            }
            State::Past => past.push(json!({ "name": q.name, "asks": q.asks, "review_by": q.review_by, "say": say(ont, q) })),
            _ => {}
        }
    }
    let recheck = by_cause.into_iter().map(|(cause, qs)| json!({ "cause": cause, "count": qs.len(), "questions": qs })).collect();
    (recheck, past)
}

/// The fields no column feeds, read from W133 lines a check already made (`can_answer`'s `no_column`: it
/// reads no file itself): (entity, field).
pub fn no_column(ont: &Ontology, diags: &[Diag]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in diags.iter().filter(|d| d.code == "W133") {
        let Some(entity) = d.subject.as_ref().filter(|s| s.kind == "entity").map(|s| s.name.clone()) else { continue };
        let Some(rest) = d.message.split_once(" has no column").map(|(_, r)| r.trim_start_matches('s').trim()) else { continue };
        let list = rest.split(", so ").next().unwrap_or("");
        for part in list.split(", ") {
            let part = part.trim();
            let field = match part.split_once(" (for ") {
                Some((_, f)) => f.trim_end_matches(')').trim().to_string(),
                None => part.to_string(),
            };
            if ont.types.get(&entity).is_some_and(|t| t.properties.contains_key(&field)) {
                out.push((entity.clone(), field));
            }
        }
    }
    out
}

/// The self-test's list (`list(kind="question", test=true)`): the checked questions, the words only, no
/// recipes. Each in the words of its first `also_asked` when it has one, so the wording differs.
pub fn test_list(ont: &Ontology) -> Json {
    // a retired one is no answer, so no test (0.4.22 review)
    let qs: Vec<&QuestionDef> = ont.questions.values().filter(|q| q.retired.is_none() && state(ont, q) == State::Checked).collect();
    let items: Vec<Json> = qs.iter().enumerate().map(|(i, q)| json!({ "n": i + 1, "ask": q.also_asked.first().cloned().unwrap_or_else(|| q.asks.clone()) })).collect();
    let how = "For each: decide which definitions you would use, then call can_answer(question, uses=[…], test=true). Don't open the question first. At the end, say how many you got right and what you missed.";
    json!({ "test": true, "count": items.len(), "questions": items, "how": how, "note": "The words only: no recipes, no names. Nothing is kept: the result is in this chat." })
}

// ---------------------------------------------------------------------------
// The save ops: add_question and set_question
// ---------------------------------------------------------------------------

fn y(k: &str) -> Yaml {
    Yaml::String(k.to_string())
}

/// A field of an op, as text.
fn text_of(body: &Json, k: &str) -> String {
    body.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}

/// One key of an op as the YAML a question holds, checked: `Ok(None)` when it is empty (or null).
fn value_of(ont: &Ontology, k: &str, v: &Json) -> Result<Option<Yaml>, String> {
    let empty = v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()) || v.as_array().is_some_and(|a| a.is_empty()) || v.as_object().is_some_and(|o| o.is_empty());
    if empty {
        return Ok(None);
    }
    let list = |v: &Json| -> Result<Vec<String>, String> {
        match v {
            Json::String(s) => Ok(vec![s.trim().to_string()]),
            Json::Array(a) => a.iter().map(|x| x.as_str().map(|s| s.trim().to_string()).ok_or_else(|| format!("`{k}` is a list of words"))).collect(),
            _ => Err(format!("`{k}` is a list of words")),
        }
    };
    Ok(Some(match k {
        "asks" | "answer" | "owner" | "caveats" => {
            let t = v.as_str().ok_or_else(|| format!("`{k}` is text"))?.trim().to_string();
            if k == "owner" {
                Yaml::String(crate::people::owner_ok(&t)?)
            } else {
                Yaml::String(t)
            }
        }
        "also_asked" | "tags" => Yaml::Sequence(list(v)?.into_iter().filter(|s| !s.is_empty()).map(Yaml::String).collect()),
        "uses" => {
            let names = list(v)?;
            for n in &names {
                if resolve(ont, n).is_none() {
                    let near = near(ont, n, 8);
                    return Err(format!("`uses` names `{n}`, which is not an entity, a field (`Entity.field`), a metric or a function here{}", if near.is_empty() { String::new() } else { format!(". Nearest: {}", near.join(", ")) }));
                }
            }
            Yaml::Sequence(names.into_iter().map(Yaml::String).collect())
        }
        "params" => {
            let o = v.as_object().ok_or("`params` maps each parameter's name to one sentence saying what it is")?;
            let mut m = serde_yaml::Mapping::new();
            for (pk, pv) in o {
                let t = pv.as_str().ok_or_else(|| format!("param `{pk}` is one sentence saying what it is"))?;
                m.insert(y(pk), Yaml::String(t.trim().to_string()));
            }
            Yaml::Mapping(m)
        }
        "run" => {
            let r: Run = serde_json::from_value(v.clone()).map_err(|e| format!("`run` is {{connection, sql}}, {{connection, tool, params}} or {{connection, steps: [{{tool, params, keep}}]}}: {e}"))?;
            if !ont.sources.contains_key(r.connection.trim()) {
                return Err(format!("`run.connection` names `{}`, which is not a source here. Name a source under `sources/` ({})", r.connection, ont.sources.keys().cloned().collect::<Vec<_>>().join(", ")));
            }
            if let Some(sql) = r.sql.as_deref() {
                read_only(sql).map_err(|why| format!("a known question's query only reads, and this one doesn't: {why}. Take the rest out"))?;
            }
            // steps (0.4.37): refused for what validate would call an error, in its words
            if let Some((_, why)) = step_problems(ont, &r).into_iter().next() {
                return Err(format!("this known question's {why}"));
            }
            serde_yaml::to_value(&r).map_err(|e| e.to_string())?
        }
        "review_by" => {
            let d = v.as_str().unwrap_or("").trim().to_string();
            chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| format!("`review_by` is a date like 2027-03-01, not `{d}`"))?;
            Yaml::String(d)
        }
        other => return Err(format!("a known question has no key `{other}`")),
    }))
}

/// `add_question {question, asks, answer, uses, also_asked?, params?, run?, owner?, caveats?, tags?,
/// review_by?}`: the new question as YAML, and its name. Refused while the preview is off, for a name
/// another definition has, and for what the checks call an error (a name `uses` can't find, a run on no
/// source, a query that writes).
pub fn op_item(ont: &Ontology, body: &Json) -> Result<(Yaml, String), String> {
    if !is_on(ont) {
        return Err(format!("a known question is preview `{PREVIEW}`, which this space doesn't turn on: a person turns it on with `lorefile preview on {PREVIEW}` (Settings › Previews) first"));
    }
    let name = text_of(body, "question");
    if name.is_empty() || !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("a known question's name is letters, digits and underscores, starting with a letter, like `open_issues_by_agreement`".into());
    }
    if ont.questions.contains_key(&name) {
        return Err(format!("a known question named `{name}` already exists; change it with set_question"));
    }
    // another definition's name, in any case (0.4.22 review): `describe` opens a question by its name
    let same = |k: &String| k.eq_ignore_ascii_case(&name);
    let taken = ont.metrics.keys().any(same) || ont.functions.keys().any(same) || ont.types.keys().any(same) || ont.actions.keys().any(same) || ont.sources.keys().any(same) || ont.constraints.keys().any(same) || ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(&name)) || ont.questions.keys().any(same);
    if taken {
        return Err(format!("`{name}` is the name of another definition; give the known question a name of its own"));
    }
    let mut m = serde_yaml::Mapping::new();
    m.insert(y("question"), Yaml::String(name.clone()));
    for k in ["asks", "also_asked", "answer", "uses", "params", "run", "owner", "caveats", "tags", "review_by"] {
        let Some(v) = body.get(k) else { continue };
        match value_of(ont, k, v)? {
            Some(x) => {
                m.insert(y(k), x);
            }
            None if matches!(k, "asks" | "answer" | "uses") => return Err(format!("a known question needs `{k}`")),
            None => {}
        }
    }
    Ok((Yaml::Mapping(m), name))
}

/// `set_question {question, …}`: each key given replaces the one written; an empty one takes it out
/// (never `asks`, `answer` or `uses`). `changed` gets the keys changed: a key of the recipe ends a check.
pub fn op_set(ont: &Ontology, body: &Json, m: &mut serde_yaml::Mapping, changed: &mut Vec<String>) -> Result<(), String> {
    if !is_on(ont) {
        return Err(format!("a known question is preview `{PREVIEW}`, which this space doesn't turn on"));
    }
    for k in ["asks", "also_asked", "answer", "uses", "params", "run", "caveats", "tags"] {
        let Some(v) = body.get(k) else { continue };
        match value_of(ont, k, v)? {
            Some(x) => {
                if m.get(y(k)) != Some(&x) {
                    m.insert(y(k), x);
                    changed.push(k.to_string());
                }
            }
            None if matches!(k, "asks" | "answer" | "uses") => return Err(format!("a known question keeps its `{k}`: send the new one, not an empty one")),
            None => {
                if m.remove(y(k)).is_some() {
                    changed.push(k.to_string());
                }
            }
        }
    }
    if changed.is_empty() {
        return Err("set_question changes nothing: send the keys to change (asks, also_asked, answer, uses, params, run, caveats, tags)".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "questions_tests.rs"]
mod space_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_a_question_and_a_rule_is_not() {
        assert!(is_question("Which agreements have an open issue?"));
        assert!(is_question("how many agreements did each partner sign this quarter"));
        assert!(is_question("agreements with problems?"));
        assert!(!is_question("Record the counter-offer without assuming it was accepted"));
        assert!(!is_question("Always count parked issues as open?"));
        assert!(!is_question("Agreements with problems"));
        assert!(!is_question(""));
    }

    #[test]
    fn a_query_only_reads() {
        assert!(read_only("select 1").is_ok());
        assert!(read_only("with x as (select 1) select * from x;").is_ok());
        assert!(read_only("select * from t where name = 'delete me' -- delete\n").is_ok());
        assert!(read_only("select * from t where p = {{partner}}").is_ok());
        assert_eq!(read_only("delete from agreements").unwrap_err(), "it starts with `delete`, not `select` or `with`");
        assert_eq!(read_only("select 1; delete from agreements").unwrap_err(), "it holds more than one statement");
        assert_eq!(read_only("with gone as (delete from t returning *) select * from gone").unwrap_err(), "it holds `delete`, which writes");
        assert!(read_only("  ").is_err());
    }

    #[test]
    fn placeholders_and_plain_words() {
        assert_eq!(placeholders("where ({{partner}} is null or p = {{ partner }}) and d > {{since}}"), vec!["partner", "since"]);
        assert_eq!(plain("Which agreements have an open issue?"), "which agreements have an open issue");
        assert_eq!(long_date("2026-12-01"), "1 Dec 2026");
    }

    #[test]
    fn a_recipe_holds_no_values_from_the_data() {
        let q = QuestionDef { name: "q".into(), answer: "List the agreements of priya@globex.example.".into(), ..Default::default() };
        assert_eq!(values_in_recipe(&q), vec![("`answer`".to_string(), "holds an email address")]);
        let q = QuestionDef { name: "q".into(), answer: "List them.".into(), run: Some(Run { connection: "w".into(), sql: Some("select * from t where dsn = 'password=hunter2'".into()), ..Default::default() }), ..Default::default() };
        assert_eq!(values_in_recipe(&q).len(), 1);
        let q = QuestionDef { name: "q".into(), answer: "List every Agreement with an open issue, oldest first.".into(), ..Default::default() };
        assert!(values_in_recipe(&q).is_empty());
    }
}
