//! `can_answer` (0.4.22, `specs/2026-12-16-known-questions.md`, Part 2): before an AI answers a question
//! about the business's numbers or rows, it asks Lorefile one thing: is this known, and if not, can it be
//! answered at all? One call does both. It looks for a known question first (`asks` and `also_asked`,
//! word by word); when none matches, it says what the space covers and what is missing.
//!
//! Lorefile has no language model: it matches words, not meaning, and says so (`matched_by: "words"`).
//! An AI that sends the names it plans to use (`uses`) gets each one checked exactly (`"names"`). Nothing
//! here reads a row, runs a recipe or opens a source: the answer comes from the space's files alone.

use crate::ontology::Ontology;
use crate::questions::{self, QuestionDef, State, Used};
use crate::schema::Grade;
use crate::trust::Kind as TKind;
use serde_json::{json, Value as Json};
use std::collections::BTreeSet;

/// Words a question is made of that name nothing in a business: how it asks, not what it asks about.
/// `task::task_words` already drops words under three letters and its own short list.
const ASKING: [&str; 64] = [
    "did", "does", "doe", "are", "was", "were", "has", "have", "had", "will", "would", "should", "could", "can", "been", "being", "which", "who", "whom", "whose", "when", "where", "why", "many", "much", "list", "show", "give", "tell", "find", "get", "got", "see", "know", "there", "their", "they", "them", "its", "any", "all", "each", "every", "per", "this", "last", "next", "year", "years", "month", "months", "week", "weeks", "day", "days", "quarter", "today", "yesterday", "now", "ever", "also", "not", "than", "most",
];

/// Words that ask for a number: with no metric matched, a count of rows may do (`no_metric`, said softly).
const NUMBER_WORDS: [&str; 12] = ["total", "average", "avg", "mean", "median", "sum", "rate", "ratio", "percent", "percentage", "share", "much"];

/// The question's words that name something: `task::task_words`, then the asking words dropped. Each as the
/// question wrote it (`Initech`), with its lower-case form.
fn content_words(question: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // seen words in a set: a long question costs its length, never its length squared (0.4.22 review)
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for w in question.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let low = w.to_lowercase();
        if !crate::task::task_words(&low).contains(&low) || ASKING.contains(&low.as_str()) || !seen.insert(low.clone()) {
            continue;
        }
        out.push((w.to_string(), low));
    }
    out
}

/// The longest question `can_answer` reads, in characters: a question a person asks is a sentence or two
/// (0.4.22 review: an unbounded one cost seconds of work for every read-only caller).
pub const MAX_QUESTION: usize = 1_000;
/// The most names `uses` may give, each at most `MAX_USE` characters.
pub const MAX_USES: usize = 50;
pub const MAX_USE: usize = 200;

/// The parts of a missing piece's `add` that tell an AI to save something or open the page. A customer key does neither:
/// it is told the answer without them (`mcp::Server::for_customer`, the 0.4.30 ontology review).
pub const SAVE_TERM: &str = ", then save it: add_term, or add_metric if it is a number.";
pub const FIND_ROWS: &str = " Ask where its rows live, then set_source.";
pub const FIND_COLUMN: &str = " Ask which column holds it, then set_source with `columns`.";
pub const SAVE_METRIC: &str = " If people ask this often, save a metric (add_metric).";
pub const SETTLED_ON_PAGE: &str = "A person settles this on the page, under Needs you.";

// ---------------------------------------------------------------------------
// Matching a known question
// ---------------------------------------------------------------------------

/// How a question matches a known one.
#[derive(Debug, Clone, PartialEq)]
pub enum Match {
    /// The same words, once capitals and punctuation are gone.
    Same,
    /// `of` of the user's `n` words are in it, and most of its own words are in the user's question.
    Close { of: usize, n: usize },
}

impl Match {
    /// `"same"`, or "close: 5 of 6 words. Use it only if it is the same question."
    pub fn words(&self) -> String {
        match self {
            Match::Same => "same".into(),
            Match::Close { of, n } => format!("close: {of} of {n} words. Use it only if it is the same question."),
        }
    }

    fn rank(&self) -> (u8, usize, usize) {
        match self {
            Match::Same => (0, 0, 0),
            // more of the user's words first, then fewer of them left over
            Match::Close { of, n } => (1, usize::MAX - of * 1000 / (*n).max(1), n - of),
        }
    }
}

/// The spans of time a text names (`year`, `quarter`, …), each once: two questions over different spans are
/// two questions, however many words they share (0.4.22 review: "this year" matched "this quarter").
fn time_words(text: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let t = match w.to_lowercase().as_str() {
            "year" | "years" | "yearly" | "annual" | "annually" | "ytd" => "year",
            "quarter" | "quarters" | "quarterly" | "qtd" => "quarter",
            "month" | "months" | "monthly" | "mtd" => "month",
            "week" | "weeks" | "weekly" | "wtd" => "week",
            "day" | "days" | "daily" | "today" | "yesterday" => "day",
            _ => continue,
        };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out.sort_unstable();
    out
}

/// Whether one asked text matches the user's question.
fn match_text(user: &str, text: &str) -> Option<Match> {
    let (pu, pt) = (questions::plain(user), questions::plain(text));
    if !pu.is_empty() && pu == pt {
        return Some(Match::Same);
    }
    let (tu, tt) = (time_words(user), time_words(text));
    if !tu.is_empty() && !tt.is_empty() && tu != tt {
        return None;
    }
    let words = crate::task::task_words(user);
    let theirs = crate::task::task_words(text);
    if words.len() < 2 || theirs.is_empty() {
        return None;
    }
    let found = |w: &str, list: &[String]| list.iter().any(|t| crate::task::word_match(w, t));
    let of = words.iter().filter(|w| found(w, &theirs)).count();
    // its own words that name something: most of them are in the user's question
    let key: Vec<&String> = theirs.iter().filter(|w| !ASKING.contains(&w.as_str())).collect();
    let key_in = key.iter().filter(|w| found(w, &words)).count();
    let close = of >= 2 && of * 5 >= words.len() * 3 && (key.is_empty() || key_in * 5 >= key.len() * 3);
    close.then_some(Match::Close { of, n: words.len() })
}

/// The known questions that match, best first: each with how.
pub fn matches<'o>(ont: &'o Ontology, question: &str) -> Vec<(&'o QuestionDef, Match)> {
    let mut out: Vec<(&QuestionDef, Match)> = Vec::new();
    // a retired question is no answer (0.4.22 review): describe says what replaced it
    for q in ont.questions.values().filter(|q| q.retired.is_none()) {
        let best = std::iter::once(q.asks.as_str()).chain(q.also_asked.iter().map(String::as_str)).filter_map(|t| match_text(question, t)).min_by_key(|m| m.rank());
        if let Some(m) = best {
            out.push((q, m));
        }
    }
    // the same words first, then the closest; a checked one before the rest at the same closeness
    out.sort_by_key(|(q, m)| (m.rank(), questions::state(ont, q) != State::Checked));
    out
}

/// One known question as `can_answer` gives it: the recipe, never a result.
fn known_entry(ont: &Ontology, q: &QuestionDef, m: &Match) -> Json {
    let mut j = json!({ "name": q.name, "asks": q.asks, "match": m.words(), "answer": q.answer, "uses": q.uses });
    if !q.params.is_empty() {
        j["params"] = json!(q.params);
    }
    if let Some(r) = &q.run {
        // on an MCP server (0.4.37): where a person connects it and how they sign in; steps numbered
        j["run"] = questions::run_json(ont, r);
    }
    if !q.owner.trim().is_empty() {
        j["owner"] = json!(q.owner);
    }
    if let Some(d) = &q.review_by {
        j["review_by"] = json!(d);
    }
    j["state"] = json!(questions::state(ont, q).id());
    j
}

// ---------------------------------------------------------------------------
// What the space covers, and what is missing
// ---------------------------------------------------------------------------

/// One thing the question's words (or the AI's names) reach.
#[derive(Debug, Clone, PartialEq)]
enum Hit {
    Entity(String),
    Field(String, String),
    Link(String, String),
    Metric(String),
    Function(String),
    Row(String, String),
}

impl Hit {
    fn entity(&self) -> Option<&str> {
        match self {
            Hit::Entity(e) | Hit::Field(e, _) | Hit::Link(e, _) | Hit::Row(e, _) => Some(e),
            _ => None,
        }
    }

    fn by(&self) -> String {
        match self {
            Hit::Entity(e) => format!("entity {e}"),
            Hit::Field(e, f) => format!("field {e}.{f}"),
            Hit::Link(e, l) => format!("link {e}.{l}"),
            Hit::Metric(m) => format!("metric {m}"),
            Hit::Function(f) => format!("function {f}"),
            Hit::Row(e, k) => format!("row {k} of {e}"),
        }
    }

    fn of_used(u: Used) -> Hit {
        match u {
            Used::Entity(e) => Hit::Entity(e),
            Used::Field(e, f) => Hit::Field(e, f),
            Used::Link(e, l) => Hit::Link(e, l),
            Used::Metric(m) => Hit::Metric(m),
            Used::Function(f) => Hit::Function(f),
        }
    }
}

/// A grade in the words `covers` carries: `accepted`, `checked`, `proposed`, `ungraded`.
fn grade_word(ont: &Ontology, k: TKind, name: &str) -> String {
    ont.graded.get(k, name).word().to_string()
}

/// Where an entity's rows live, in a few words: "acme_warehouse · agreements".
fn data_words(ont: &Ontology, entity: &str) -> Option<String> {
    let t = ont.types.get(entity)?;
    match t.source.as_ref() {
        Some(b) if !b.table.trim().is_empty() => Some(format!("{} · {}", b.connection.trim(), b.table.trim())),
        Some(b) if !b.tool.trim().is_empty() => Some(format!("{} · {}", b.connection.trim(), b.tool.trim())),
        Some(b) => Some(b.connection.trim().to_string()),
        None if !t.instances.is_empty() => Some("rows in its file".into()),
        None => None,
    }
}

/// A word matched against a name split into its words (`signed_on` holds `signed`; `AgreementIssue`
/// holds `agreement` and `issue`).
fn in_name(word: &str, name: &str) -> bool {
    let parts: Vec<String> = crate::ontology::snake(name).split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).map(str::to_lowercase).collect();
    parts.iter().any(|p| crate::task::word_match(word, p))
}

/// A word matched against a whole name (`agreements` is `Agreement`, never `AgreementIssue`).
fn whole(word: &str, name: &str) -> bool {
    let n = crate::ontology::snake(name).replace('_', "");
    crate::task::word_match(word, &n) || crate::task::word_match(word, &name.to_lowercase())
}

/// What one word of the question reaches: an entity by its whole name or a word that means it, else a
/// field, a metric or a row the space writes; an entity by a part of its name last.
fn reach(ont: &Ontology, word: &str, already: &[Hit]) -> Vec<Hit> {
    // a glossary word that is the word: what it means
    for g in &ont.glossary {
        if questions::plain(&g.term) == word || crate::task::word_match(word, &questions::plain(&g.term).replace(' ', "")) {
            if let Some(u) = questions::resolve(ont, &g.means) {
                return vec![Hit::of_used(u)];
            }
        }
    }
    let entities: Vec<Hit> = ont.types.values().filter(|t| whole(word, &t.name)).map(|t| Hit::Entity(t.name.clone())).collect();
    if !entities.is_empty() {
        return entities;
    }
    let metrics: Vec<Hit> = ont.metrics.values().filter(|m| whole(word, &m.name) || in_name(word, &m.name)).map(|m| Hit::Metric(m.name.clone())).collect();
    if !metrics.is_empty() {
        return metrics;
    }
    // a field: of an entity the question already reaches first
    let mut fields: Vec<Hit> = Vec::new();
    for t in ont.types.values() {
        for f in t.properties.keys() {
            if in_name(word, f) {
                fields.push(Hit::Field(t.name.clone(), f.clone()));
            }
        }
    }
    let near: Vec<Hit> = fields.iter().filter(|h| already.iter().any(|a| a.entity() == h.entity())).cloned().collect();
    if !near.is_empty() {
        return near;
    }
    if !fields.is_empty() && fields.len() <= 3 {
        return fields;
    }
    // a row written in an entity's file, by its key or its name
    for t in ont.types.values() {
        let kp = t.key_property();
        for row in &t.instances {
            let key = kp.as_ref().and_then(|k| row.get(k)).or_else(|| row.get("id")).map(crate::ontology::yaml_words);
            let name = row.get("name").map(crate::ontology::yaml_words);
            if [key.as_ref(), name.as_ref()].into_iter().flatten().any(|v| v.trim().eq_ignore_ascii_case(word)) {
                return vec![Hit::Row(t.name.clone(), key.or(name).unwrap_or_default())];
            }
        }
    }
    // an entity by a part of its name, when nothing else has the word
    ont.types.values().filter(|t| in_name(word, &t.name)).take(3).map(|t| Hit::Entity(t.name.clone())).collect()
}

/// One thing in the way, and whether it changes the verdict (`hard`).
struct Missing {
    json: Json,
    hard: bool,
}

/// The space's name as a sentence says it: "Acme's".
fn space_words(ont: &Ontology) -> String {
    let n = ont.manifest.name.trim();
    let mut c = n.chars();
    let shown = match c.next() {
        Some(f) if n.chars().all(|x| x.is_lowercase() || x.is_ascii_digit()) => f.to_uppercase().chain(c).collect(),
        _ => n.to_string(),
    };
    if shown.ends_with('s') {
        format!("{shown}'")
    } else {
        format!("{shown}'s")
    }
}

/// What `can_answer` is given.
#[derive(Debug, Clone, Default)]
pub struct Ask<'a> {
    pub question: &'a str,
    /// The names the AI plans to use: each checked exactly.
    pub uses: Option<Vec<String>>,
    /// The self-test (Part 5): `uses` is needed, and the answer says how it compares.
    pub test: bool,
    /// The fields no column feeds (W133), from a check already made, when the caller has one.
    pub no_column: &'a [(String, String)],
    /// Known questions this caller may not see that match: counted, never named.
    pub hidden: usize,
}

/// `can_answer`'s answer.
pub fn can_answer(ont: &Ontology, ask: &Ask) -> Result<Json, String> {
    let question = ask.question.trim();
    if question.is_empty() {
        return Err("can_answer needs `question`: the user's question, as they asked it".into());
    }
    if ask.test && ask.uses.as_ref().is_none_or(|u| u.is_empty()) {
        return Err("A self-test sends `uses`: the entities and metrics you would use for this question, decided before you open it. Call can_answer(question, uses=[…], test=true).".into());
    }
    let found = matches(ont, question);
    let mut out = match found.first() {
        Some((q, m)) => {
            let verdict = if questions::state(ont, q) == State::Checked { "checked" } else { "known" };
            let mut j = json!({ "verdict": verdict, "say": questions::say(ont, q), "known": found.iter().take(3).map(|(q, m)| known_entry(ont, q, m)).collect::<Vec<_>>(), "how": questions::how(ont, q) });
            if matches!(m, Match::Close { .. }) {
                j["how"] = json!(format!("{} A close match is used only if it is the same question: when you are unsure, ask the user.", questions::how(ont, q)));
            }
            if ask.uses.is_some() {
                let (covers, missing, by) = cover(ont, question, ask);
                j["covers"] = json!(covers);
                j["missing"] = json!(missing.iter().map(|m| m.json.clone()).collect::<Vec<_>>());
                j["matched_by"] = json!(by);
            }
            if ask.test {
                j["test"] = test_result(ont, q, ask.uses.as_deref().unwrap_or_default());
            }
            j
        }
        None => {
            let (covers, missing, by) = cover(ont, question, ask);
            let hard = missing.iter().filter(|m| m.hard).count();
            let verdict = if covers.is_empty() { "not_covered" } else if hard > 0 { "partly" } else { "covered" };
            let say = match verdict {
                "covered" => {
                    let mut named: Vec<String> = Vec::new();
                    for c in &covers {
                        let (Some(by), grade) = (c["by"].as_str(), c["grade"].as_str()) else { continue };
                        let Some(name) = by.strip_prefix("entity ").or_else(|| by.strip_prefix("metric ")) else { continue };
                        let shown = format!("{} ({})", name, grade.map(|g| if g == "proposed" || g == "ungraded" { "not reviewed" } else { g }).unwrap_or("ungraded"));
                        if !named.contains(&shown) {
                            named.push(shown);
                        }
                    }
                    // an entity a row or a field reaches is named too
                    for c in &covers {
                        let by = c["by"].as_str().unwrap_or("");
                        let e = by.strip_prefix("field ").and_then(|f| f.split_once('.').map(|(e, _)| e)).or_else(|| by.strip_prefix("row ").and_then(|r| r.rsplit_once(" of ").map(|(_, e)| e)));
                        if let Some(e) = e {
                            if !named.iter().any(|n| n.starts_with(&format!("{e} ("))) {
                                let g = grade_word(ont, TKind::Entity, e);
                                named.push(format!("{} ({})", e, if g == "proposed" || g == "ungraded" { "not reviewed" } else { &g }));
                            }
                        }
                    }
                    format!("No known question. Built from {} definitions: {}. Nobody has checked this recipe.", space_words(ont), named.join(", "))
                }
                _ if hard == 0 => "Lorefile can't cover this yet. Nothing here is named for it.".to_string(),
                _ => format!("Lorefile can't cover this yet. {} {} missing.", if hard == 1 { "1 thing".to_string() } else { format!("{hard} things") }, if hard == 1 { "is" } else { "are" }),
            };
            let mut j = json!({ "verdict": verdict, "say": say, "known": [], "covers": covers, "missing": missing.iter().map(|m| m.json.clone()).collect::<Vec<_>>(), "matched_by": by });
            if by == "words" {
                j["note"] = json!("Lorefile matched words, not meaning. Check with the user that these are the right things.");
            }
            let next: Vec<String> = covers.iter().filter_map(|c| c["by"].as_str()).find_map(|b| b.strip_prefix("entity ").map(|e| format!("where_is(\"{e}\")")).or_else(|| b.strip_prefix("metric ").map(|m| format!("describe(\"{m}\")")))).into_iter().collect();
            if !next.is_empty() {
                j["next"] = json!(next);
            }
            if verdict == "covered" && questions::is_on(ont) {
                j["offer"] = json!("If the user says the answer is right, offer once to save it as a known question (propose_patch, op add_question). Send the recipe you ran, never its result.");
            }
            if ask.test {
                j["test"] = json!({ "found": Json::Null, "note": "No known question matches these words: this one is not in the self-test." });
            }
            j
        }
    };
    // the user's question as asked, first: what the chat card puts under its first line
    if let Some(o) = out.as_object_mut() {
        let mut m = serde_json::Map::new();
        m.insert("question".into(), json!(question));
        m.extend(std::mem::take(o));
        *o = m;
    }
    if ask.hidden > 0 {
        // the space's count, the same whatever is asked (0.4.22 review): said so, so no AI reads it as about this question
        out["private"] = json!({ "what": "private", "count": ask.hidden, "words": format!("{} known question{} in this space {} private to this connection (not necessarily about this question)", ask.hidden, if ask.hidden == 1 { "" } else { "s" }, if ask.hidden == 1 { "is" } else { "are" }) });
    }
    Ok(out)
}

/// What the question's words (or the AI's names) reach, and what is in the way.
fn cover(ont: &Ontology, question: &str, ask: &Ask) -> (Vec<Json>, Vec<Missing>, &'static str) {
    let mut hits: Vec<(String, Hit)> = Vec::new();
    let mut missing: Vec<Missing> = Vec::new();
    let by = match &ask.uses {
        Some(names) if !names.is_empty() => {
            for n in names {
                let n = n.trim();
                let resolved = questions::resolve(ont, n).or_else(|| ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(n)).and_then(|g| questions::resolve(ont, &g.means)));
                match resolved {
                    Some(u) => hits.push((n.to_string(), Hit::of_used(u))),
                    None => {
                        let near = questions::near(ont, n, 8);
                        missing.push(Missing { json: json!({ "what": "not_here", "name": n, "near": near, "add": format!("Nothing here is called `{n}`. Use one of the nearest names, or ask the user what they meant.") }), hard: true });
                    }
                }
            }
            "names"
        }
        _ => {
            let mut unnamed: Vec<String> = Vec::new();
            for (written, low) in content_words(question) {
                let found = reach(ont, &low, &hits.iter().map(|(_, h)| h.clone()).collect::<Vec<_>>());
                if found.is_empty() {
                    if !NUMBER_WORDS.contains(&low.as_str()) {
                        unnamed.push(written);
                    }
                    continue;
                }
                for h in found {
                    if !hits.iter().any(|(_, x)| *x == h) {
                        hits.push((written.clone(), h));
                    }
                }
            }
            if !unnamed.is_empty() {
                let what = match unnamed.as_slice() {
                    [one] => format!("what {one} means"),
                    many => format!("what {} mean", and_words(many)),
                };
                missing.push(Missing { json: json!({ "what": "nothing_named", "words": unnamed, "add": format!("Ask the user {what} here{SAVE_TERM}") }), hard: true });
            }
            "words"
        }
    };

    // covers
    let mut covers: Vec<Json> = Vec::new();
    for (words, h) in &hits {
        let mut c = json!({ "words": words, "by": h.by() });
        match h {
            Hit::Entity(e) => {
                c["grade"] = json!(grade_word(ont, TKind::Entity, e));
                if let Some(d) = data_words(ont, e) {
                    c["data"] = json!(d);
                }
            }
            Hit::Field(e, f) => {
                if let Some(b) = ont.types.get(e).and_then(|t| t.source.as_ref()) {
                    c["data"] = json!(format!("column {}", b.columns.get(f).map(|s| s.trim().to_string()).unwrap_or_else(|| f.clone())));
                }
            }
            Hit::Metric(m) => c["grade"] = json!(grade_word(ont, TKind::Metric, m)),
            Hit::Function(f) => c["grade"] = json!(grade_word(ont, TKind::Function, f)),
            Hit::Link(..) | Hit::Row(..) => {}
        }
        covers.push(c);
    }

    // what is in the way, for each entity and metric reached (each once)
    let entities: Vec<String> = hits.iter().filter_map(|(_, h)| h.entity().map(str::to_string)).fold(Vec::new(), |mut v, e| {
        if !v.contains(&e) {
            v.push(e);
        }
        v
    });
    let metrics: Vec<String> = hits.iter().filter_map(|(_, h)| if let Hit::Metric(m) = h { Some(m.clone()) } else { None }).collect();
    let retired = crate::retired::all(ont);
    let past = crate::review_dates::past(ont);
    let settle = crate::decisions::to_settle(ont);
    for e in &entities {
        let Some(t) = ont.types.get(e) else { continue };
        match t.source.as_ref() {
            None if t.instances.is_empty() && !t.is_where_kind() => missing.push(Missing { json: json!({ "what": "no_data", "on": e, "add": format!("No source feeds {e}.{FIND_ROWS}") }), hard: true }),
            Some(b) => {
                let status = ont.sources.get(b.connection.trim()).and_then(|s| s.status.as_deref()).unwrap_or("live").trim().to_lowercase();
                if status == "proposed" || status == "planned" {
                    missing.push(Missing { json: json!({ "what": "no_data", "on": e, "add": format!("{e}'s source {} is {status}, not live yet. Say so; its rows can't be read until it is.", b.connection.trim()) }), hard: true });
                }
            }
            _ => {}
        }
    }
    for (e, f) in ask.no_column.iter().filter(|(e, _)| entities.contains(e)) {
        if hits.iter().any(|(_, h)| *h == Hit::Field(e.clone(), f.clone())) {
            missing.push(Missing { json: json!({ "what": "no_column", "on": format!("{e}.{f}"), "add": format!("No column feeds {e}.{f}: it reads as empty in every row.{FIND_COLUMN}") }), hard: true });
        }
    }
    // a question that asks for a number, and no metric: said softly
    let words: Vec<String> = crate::task::task_words(question);
    let asks_number = words.iter().any(|w| NUMBER_WORDS.contains(&w.as_str())) || (question.to_lowercase().contains("how many") && entities.is_empty());
    if asks_number && metrics.is_empty() && by == "words" {
        missing.push(Missing { json: json!({ "what": "no_metric", "add": format!("No metric matched. A count of rows may do.{SAVE_METRIC}") }), hard: false });
    }
    // open questions on what is reached
    for row in &settle {
        let on_entity = matches!(row.on, "entity" | "field" | "binding" | "link" | "row") && entities.iter().any(|e| row.open == *e || row.open.starts_with(&format!("{e}.")));
        let on_metric = matches!(row.on, "metric" | "variant") && metrics.contains(&row.open);
        // a field's open question counts when the question reaches that field, or the entity itself
        let field_ok = row.on != "field" || hits.iter().any(|(_, h)| match h {
            Hit::Field(e, f) => row.name == format!("{e}.{f}"),
            Hit::Entity(e) => row.name.starts_with(&format!("{e}.")),
            _ => false,
        });
        if (on_entity && field_ok) || on_metric {
            missing.push(Missing { json: json!({ "what": "open_question", "on": row.name, "question": row.statement, "asked_of": crate::trust::who_said(&row.by), "add": SETTLED_ON_PAGE }), hard: true });
        }
    }
    // retired, then not reviewed and past review (soft)
    for (_, h) in &hits {
        let name = match h {
            Hit::Field(e, f) => format!("{e}.{f}"),
            Hit::Link(e, l) => format!("{e}.{l}"),
            Hit::Entity(e) | Hit::Row(e, _) => e.clone(),
            Hit::Metric(m) | Hit::Function(m) => m.clone(),
        };
        if let Some(r) = retired.iter().find(|r| r.name == name) {
            let instead = r.retired.successor.clone();
            let add = match &instead {
                Some(s) => format!("Use `{s}`: `{name}` was retired on {}.", questions::long_date(&r.retired.since)),
                None => format!("`{name}` was retired on {}. Ask the user what replaced it.", questions::long_date(&r.retired.since)),
            };
            let mut j = json!({ "what": "retired", "on": name, "add": add });
            if let Some(s) = instead {
                j["instead"] = json!(s);
            }
            missing.push(Missing { json: j, hard: true });
        }
    }
    for (k, name) in entities.iter().map(|e| (TKind::Entity, e.clone())).chain(metrics.iter().map(|m| (TKind::Metric, m.clone()))) {
        let st = ont.graded.get(k, &name);
        if st.grade == Some(Grade::Proposed) || (st.grade.is_none() && st.record.is_some()) {
            let who = if st.record.as_ref().is_some_and(crate::trust::imported_by_person) { "A person imported" } else { "An AI proposed" };
            missing.push(Missing { json: json!({ "what": "not_reviewed", "on": name, "add": format!("{who} {name} and no person has accepted it. Say so if you use it.") }), hard: false });
        }
        let kind = if k == TKind::Metric { "metric" } else { "entity" };
        if let Some(d) = crate::review_dates::of(&past, kind, &name).first() {
            missing.push(Missing { json: json!({ "what": "past_review", "on": name, "review_by": d.date, "add": format!("{name} is past its review date ({}). Say so if you use it.", questions::long_date(&d.date)) }), hard: false });
        }
    }
    (covers, missing, by)
}

/// "a, b and c".
fn and_words(xs: &[String]) -> String {
    match xs {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last),
    }
}

/// The self-test's mark for one question (Part 5): the entities and metrics in the AI's `uses` against
/// the recipe's. Fields are not compared: two right queries may read different columns.
fn test_result(ont: &Ontology, q: &QuestionDef, uses: &[String]) -> Json {
    let theirs: BTreeSet<String> = uses.iter().filter_map(|n| questions::resolve(ont, n)).filter_map(|u| u.compared()).collect();
    let recipe: BTreeSet<String> = questions::used(ont, q).into_iter().filter_map(|u| u.compared()).collect();
    let left_out: Vec<&String> = recipe.difference(&theirs).collect();
    let extra: Vec<&String> = theirs.difference(&recipe).collect();
    let mut j = json!({ "found": q.name, "same": left_out.is_empty() && extra.is_empty(), "left_out": left_out, "extra": extra });
    let not_here: Vec<&String> = uses.iter().filter(|n| questions::resolve(ont, n).is_none()).collect();
    if !not_here.is_empty() {
        j["not_here"] = json!(not_here);
    }
    if let Some(r) = &q.run {
        j["compare"] = json!(format!("If you can reach {}, run both your own query and the checked recipe, and say whether they agree.", r.connection.trim()));
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_words_and_close_ones() {
        assert_eq!(match_text("which agreements have an open issue?", "Which agreements have an open issue?"), Some(Match::Same));
        assert_eq!(match_text("which agreements have an open issue with Globex?", "Which agreements have an open issue?"), Some(Match::Close { of: 5, n: 6 }));
        assert_eq!(Match::Close { of: 5, n: 6 }.words(), "close: 5 of 6 words. Use it only if it is the same question.");
        // a few shared words are not the same question
        assert_eq!(match_text("which agreements were signed this year?", "Which agreements have an open issue?"), None);
        assert_eq!(match_text("what is our churn by partner?", "Which agreements have an open issue?"), None);
    }

    #[test]
    fn only_words_that_name_something_are_asked_about() {
        let w: Vec<String> = content_words("How many agreements did we sign with Initech this year?").into_iter().map(|(w, _)| w).collect();
        assert_eq!(w, vec!["agreements", "sign", "Initech"]);
        let w: Vec<String> = content_words("what is our churn by partner?").into_iter().map(|(w, _)| w).collect();
        assert_eq!(w, vec!["churn", "partner"]);
    }
}
