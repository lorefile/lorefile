//! Decisions (format 4, 0.3.4 item 1): who decided a definition, when and where, kept as
//! structure on the definition itself. This module gathers every decision in a space, one row
//! each, for `list(kind="decision")`, the SQL `decisions` table, People's counts and the review
//! board, and checks them (W139). Lorefile keeps a pointer and our words, never the thread.

use crate::ontology::Ontology;
use crate::schema::{Decision, DecisionSource, DECISION_SOURCES};
use serde::Serialize;
use serde_yaml::Value as Yaml;

/// One decision, wherever it is written.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    /// What it is on: metric, variant, guardrail, word, entity, field, link, binding, sample,
    /// action, function, source, row, skip or waiver.
    pub on: &'static str,
    /// Which one: `revenue`, `revenue [channel == "web"]`, `Order.status`, `Plan:PRO`,
    /// `refund_order skips OR-002`, `Order waives OR-001 for O-7`.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub by: String,
    pub at: String,
    /// decided, open or conflict.
    pub status: String,
    pub statement: String,
    /// As written; answers show each through `references::shown_source` (0.4.17).
    #[serde(skip_serializing_if = "Vec::is_empty", serialize_with = "shown_sources")]
    pub sources: Vec<DecisionSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    pub file: String,
    /// The definition to open for it (`describe` takes this name).
    pub open: String,
    /// Who reported it, where it was confirmed and the day it was accepted, in words (#67, from the
    /// decision's `extra:`): "reported by an agent · confirmed in the chat · accepted 2026-12-07".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facts: Option<String>,
    /// It says `private: true` itself (0.4.18): what W177 to W180 never quote, wherever it sits (a row's too).
    #[serde(skip)]
    pub private: bool,
}

/// A row's sources as answers give them: never a link or a path that holds a secret.
fn shown_sources<S: serde::Serializer>(v: &[DecisionSource], s: S) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&v.iter().map(crate::references::shown_source).collect::<Vec<_>>(), s)
}

impl Row {
    fn of(on: &'static str, name: String, open: &str, file: &str, d: &Decision) -> Row {
        Row { on, name, id: d.id.clone(), by: d.by.trim().to_string(), at: d.at.trim().to_string(), status: d.status_word(), statement: d.statement.trim().to_string(), sources: d.sources(), supersedes: d.supersedes.clone(), file: file.to_string(), open: open.to_string(), facts: list_facts(d), private: d.private }
    }

    /// One line for `list`: "open · metric revenue · Head of finance, 2026-11-20 (gmail 7f3e…): Revenue excludes staff orders."
    /// A decision that says who reported it, where it was confirmed and when it was accepted (#67)
    /// says so inside the same parenthesis: "(run Invoice run#4 · reported by an agent · confirmed in
    /// the chat · accepted 2026-12-07)".
    pub fn line(&self) -> String {
        let mut src: Vec<String> = self.sources.iter().map(crate::references::shown_source).map(|s| format!("{}{}", s.kind, s.reference.as_deref().map(|r| format!(" {}", r)).unwrap_or_default())).collect();
        let when = if self.at.is_empty() { String::new() } else { format!(", {}", self.at) };
        let who = if self.by.is_empty() { "someone".to_string() } else { self.by.clone() };
        let facts = self.facts.as_deref().map(|f| if src.is_empty() { f.to_string() } else { format!(" · {}", f) });
        let src = match (src.is_empty(), facts) {
            (true, None) => String::new(),
            (_, f) => {
                let joined = std::mem::take(&mut src).join("; ");
                format!(" ({}{})", joined, f.unwrap_or_default())
            }
        };
        format!("- {} · {} {} · {}{}{}: {}", self.status, self.on, self.name, who, when, src, self.statement)
    }
}

/// The keys under a decision's `extra:` that Lorefile writes itself (#67): the day a person accepted
/// it, who approved it under the space's policy (#76, a list of names), who said yes in the chat (as
/// the agent tells it), where the person confirmed it (`chat`, `page` or `none`) and who typed its
/// words (`agent` or `person`). Display facts no check reads (rule 5). An agent may not write them
/// (`agent_problem`); a person may edit them on the page like any `extra`.
pub const OWNED_EXTRA: [&str; 5] = ["accepted_on", "approved_by", "confirmed_by", "confirmed_in", "reported_by"];

/// "confirmed in the chat by Sam, the agent says": where a person confirmed it, with who said yes
/// when the run named them, hedged when an agent reported the yes.
fn confirmed_words(d: &Decision) -> Option<String> {
    let w = owned(&d.extra, "confirmed_in")?;
    let by = owned(&d.extra, "confirmed_by");
    let agent = owned(&d.extra, "reported_by").as_deref() == Some("agent");
    Some(match (w.as_str(), by) {
        ("chat", Some(who)) if agent => format!("confirmed in the chat by {}, the agent says", who),
        ("chat", Some(who)) => format!("confirmed in the chat by {}", who),
        ("chat", None) => "confirmed in the chat".to_string(),
        ("page", _) => "confirmed on the page".to_string(),
        ("none", _) => "not confirmed".to_string(),
        (other, _) => format!("confirmed in {}", other),
    })
}

/// "approved by Sam and Priya": the people whose Accepts a policy asked for (#76).
fn approved_words(d: &Decision) -> Option<String> {
    let names: Vec<String> = match d.extra.get("approved_by")? {
        Yaml::Sequence(list) => list.iter().map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        other => vec![crate::ontology::yaml_words(other).trim().to_string()].into_iter().filter(|s| !s.is_empty()).collect(),
    };
    (!names.is_empty()).then(|| format!("approved by {}", crate::policy::and_list(&names)))
}

/// One of the decision's Lorefile-owned facts, as text: `None` when absent or empty.
fn owned(d: &indexmap::IndexMap<String, Yaml>, key: &str) -> Option<String> {
    d.get(key).map(crate::ontology::yaml_words).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The facts in words, as the page and `describe` say them: the first line ("Reported by an agent ·
/// confirmed in the chat · run 6 Dec") and the second ("Accepted by Sam, 7 Dec"), either `None` when
/// the decision says nothing of it. A value a person wrote that is not one of Lorefile's words is
/// said as written.
pub fn facts_words(d: &Decision) -> (Option<String>, Option<String>) {
    let reported = owned(&d.extra, "reported_by").map(|w| match w.as_str() {
        "agent" => "Reported by an agent".to_string(),
        "person" => "Reported by a person".to_string(),
        other => format!("Reported by {}", other),
    });
    let confirmed = confirmed_words(d);
    // the run's day, when the decision points at a run: `at` is the day it was decided
    let run_day = (d.sources().iter().any(|s| s.kind.trim().eq_ignore_ascii_case(crate::run::RUN_KIND)) && !d.at.trim().is_empty() && (reported.is_some() || confirmed.is_some())).then(|| format!("run {}", crate::trust::short_date(d.at.trim())));
    let mut first: Vec<String> = reported.into_iter().chain(confirmed).chain(run_day).collect();
    if let Some(f) = first.first_mut() {
        if let Some(c) = f.get(..1) {
            let up = c.to_uppercase();
            f.replace_range(..1, &up);
        }
    }
    let first = if first.is_empty() { None } else { Some(first.join(" · ")) };
    let accepted = owned(&d.extra, "accepted_on").map(|on| {
        let who = d.by.trim();
        if who.is_empty() { format!("Accepted {}", crate::trust::short_date(&on)) } else { format!("Accepted by {}, {}", who, crate::trust::short_date(&on)) }
    });
    // who approved it under the space's policy (#76): "Accepted by Priya, 7 Dec · approved by Sam and Priya"
    let second = match (accepted, approved_words(d)) {
        (None, None) => None,
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(format!("A{}", &b[1..])),
        (Some(a), Some(b)) => Some(format!("{} · {}", a, b)),
    };
    (first, second)
}

/// The facts as one sentence for `describe`: "Reported by an agent · confirmed in the chat · run 6
/// Dec. Accepted by Sam, 7 Dec." `None` when the decision says none of them.
pub fn facts_sentence(d: &Decision) -> Option<String> {
    let facts = match facts_words(d) {
        (None, None) => None,
        (Some(a), None) => Some(format!("{}.", a)),
        (None, Some(b)) => Some(format!("{}.", b)),
        (Some(a), Some(b)) => Some(format!("{}. {}.", a, b)),
    };
    // its origin (preview `origin-policy@1`, #76), then its review date (preview `review-by@1`, #77),
    // said once it is past
    let facts = match (facts, d.origin) {
        (f, None) => f,
        (None, Some(o)) => Some(format!("Origin: {}.", o.word())),
        (Some(f), Some(o)) => Some(format!("{} Origin: {}.", f, o.word())),
    };
    let review = d.review_by.as_deref().and_then(crate::review_dates::sentence);
    match (facts, review) {
        (None, None) => None,
        (Some(f), None) => Some(f),
        (None, Some(r)) => Some(r),
        (Some(f), Some(r)) => Some(format!("{} {}", f, r)),
    }
}

/// The facts as `list` puts them in its parenthesis, lower case, the day as written:
/// "reported by an agent · confirmed in the chat · accepted 2026-12-07".
fn list_facts(d: &Decision) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(w) = owned(&d.extra, "reported_by") {
        parts.push(match w.as_str() {
            "agent" => "reported by an agent".into(),
            "person" => "reported by a person".into(),
            other => format!("reported by {}", other),
        });
    }
    if let Some(w) = confirmed_words(d) {
        parts.push(w);
    }
    if let Some(on) = owned(&d.extra, "accepted_on") {
        parts.push(format!("accepted {}", on));
    }
    if let Some(w) = approved_words(d) {
        parts.push(w);
    }
    if let Some(o) = d.origin {
        parts.push(format!("origin {}", o.word()));
    }
    if parts.is_empty() { None } else { Some(parts.join(" · ")) }
}

/// Every decision in a `describe` answer gains `words`: its facts in one sentence (`facts_sentence`),
/// wherever a `decided:` list sits in it (the definition, its fields, links, variants, binding).
pub fn with_words(j: &mut serde_json::Value) {
    match j {
        serde_json::Value::Object(m) => {
            if let Some(serde_json::Value::Array(list)) = m.get_mut("decided") {
                for d in list.iter_mut() {
                    if let Ok(dec) = serde_json::from_value::<Decision>(d.clone()) {
                        if let (Some(w), Some(o)) = (facts_sentence(&dec), d.as_object_mut()) {
                            o.insert("words".into(), serde_json::Value::String(w));
                        }
                    }
                    // a link or a path that holds a secret is never answered (0.4.17)
                    if let Some(src) = d.get_mut("source") {
                        crate::references::scrub_source(src);
                    }
                }
            }
            for (k, v) in m.iter_mut() {
                if k != "decided" && k != "extra" {
                    with_words(v);
                }
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(with_words),
        _ => {}
    }
}

/// Every `decided:` entry an op carries (one decision or a list), as JSON objects.
fn op_decisions(op: &serde_json::Value) -> Vec<&serde_json::Map<String, serde_json::Value>> {
    match op.get("decided") {
        Some(serde_json::Value::Object(d)) => vec![d],
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|d| d.as_object()).collect(),
        _ => Vec::new(),
    }
}

/// Why an agent's ops may not be queued (#67): a Lorefile-owned fact of a decision written by the
/// agent, through `set_extra` on a decision or inside an op's `decided.extra`. Said by name, so the
/// agent knows which: an agent can't write "confirmed on the page". `None` when nothing is.
pub fn agent_problem(ops: &[serde_json::Value]) -> Option<String> {
    for op in ops {
        let field = |k: &str| op.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_ascii_lowercase();
        if field("op") == "set_extra" && field("kind") == "decision" {
            let key = op.get("key").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if OWNED_EXTRA.contains(&key.as_str()) {
                return Some(owned_refusal(&key));
            }
        }
        for d in op_decisions(op) {
            if let Some(serde_json::Value::Object(x)) = d.get("extra") {
                if let Some(k) = x.keys().find(|k| OWNED_EXTRA.contains(&k.trim())) {
                    return Some(owned_refusal(k.trim()));
                }
            }
            if let Some(o) = d.get("origin").and_then(|o| o.as_str()).filter(|o| matches!(o.trim().to_ascii_lowercase().as_str(), "person" | "system")) {
                return Some(origin_refusal(o.trim()));
            }
        }
    }
    None
}

fn origin_refusal(word: &str) -> String {
    format!("`origin: {}` on a decision says a person made it (or Lorefile, `system`), and only a person's own edit is a person origin, so an agent can't write it. Leave `origin` out: Lorefile fills it from who proposed it", word)
}

fn owned_refusal(key: &str) -> String {
    format!("`extra.{}` on a decision is Lorefile's own: it says who reported a decision, who said yes and where, when a person accepted it and who approved it, so an agent can't write it. Leave it out; Lorefile writes it", key)
}

/// Every decision mapping in a YAML file, wherever its `decided:` sits (never inside `extra:`).
fn yaml_decisions(v: &Yaml, out: &mut Vec<serde_yaml::Mapping>) {
    match v {
        Yaml::Mapping(m) => {
            for (k, x) in m {
                match k.as_str() {
                    Some("extra") => {}
                    Some("decided") => match x {
                        Yaml::Sequence(s) => out.extend(s.iter().filter_map(|d| d.as_mapping().cloned())),
                        Yaml::Mapping(d) => out.push(d.clone()),
                        _ => {}
                    },
                    _ => yaml_decisions(x, out),
                }
            }
        }
        Yaml::Sequence(s) => s.iter().for_each(|x| yaml_decisions(x, out)),
        _ => {}
    }
}

/// A decision mapping says a person or Lorefile made it: the word.
fn person_origin(d: &serde_yaml::Mapping) -> Option<String> {
    d.get(Yaml::String("origin".into())).and_then(|o| o.as_str()).map(|o| o.trim().to_string()).filter(|o| matches!(o.to_ascii_lowercase().as_str(), "person" | "system"))
}

/// A decision mapping carries a Lorefile-owned fact: the key it carries.
fn owned_key(d: &serde_yaml::Mapping) -> Option<String> {
    let x = d.get(Yaml::String("extra".into()))?.as_mapping()?;
    x.keys().filter_map(|k| k.as_str()).find(|k| OWNED_EXTRA.contains(&k.trim())).map(|k| k.trim().to_string())
}

/// Why an agent's whole new text of a file may not be queued (#67): a decision with a Lorefile-owned
/// fact that the file did not already hold, exactly as written, or (#76) an origin an agent can't
/// write: `person`, `system`, or `run` on a fact from a web address. An agent's rewrite may keep the
/// decisions a file has, facts and all; it may not add or change one. `None` when nothing is.
pub fn agent_file_problem(before: &str, after: &str) -> Option<String> {
    let after_v: Yaml = serde_yaml::from_str(after).ok()?;
    let mut now = Vec::new();
    yaml_decisions(&after_v, &mut now);
    let mut was = Vec::new();
    if let Ok(b) = serde_yaml::from_str::<Yaml>(before) {
        yaml_decisions(&b, &mut was);
    }
    for d in now {
        if was.contains(&d) {
            continue;
        }
        if let Some(k) = owned_key(&d) {
            return Some(owned_refusal(&k));
        }
        if let Some(o) = person_origin(&d) {
            return Some(origin_refusal(&o));
        }
        // a whole file is not rewritten, so an origin that says less than its sources is refused:
        // `origin: run` on a fact from a web page (0.4.4 review, B1)
        if let Ok(j) = serde_json::to_value(Yaml::Mapping(d.clone())) {
            let written = j.get("origin").and_then(|o| o.as_str()).and_then(crate::schema::Origin::parse);
            if written.is_some_and(|w| w != crate::policy::agent_origin(&j)) {
                return Some(format!("`origin: {}` on a decision whose source is a web address: Lorefile works out an agent's origin from its sources, and this one is `web`. Leave `origin` out, or write `web`", written.map(|w| w.word()).unwrap_or("")));
            }
        }
    }
    None
}

/// The page's edit request (one op, or `ops`), each decision stamped as `stamp_person` says.
pub fn stamp_person_body(body: &mut serde_json::Value, origin: bool) {
    match body.get_mut("ops") {
        Some(serde_json::Value::Array(ops)) => stamp_person(ops, origin),
        _ => stamp_person(std::slice::from_mut(body), origin),
    }
}

/// A person's ops from the page (#67): each decision they write says it was reported by a person and
/// confirmed on the page, unless the person wrote those facts themselves; and, in a space that turns
/// on preview `origin-policy` (#76), that its origin is a person, unless they wrote another.
pub fn stamp_person(ops: &mut [serde_json::Value], origin: bool) {
    for op in ops.iter_mut() {
        let stamp = |d: &mut serde_json::Map<String, serde_json::Value>| {
            let x = d.entry("extra").or_insert_with(|| serde_json::json!({}));
            if let Some(x) = x.as_object_mut() {
                x.entry("reported_by").or_insert_with(|| serde_json::json!("person"));
                x.entry("confirmed_in").or_insert_with(|| serde_json::json!("page"));
            }
            if origin {
                d.entry("origin").or_insert_with(|| serde_json::json!("person"));
            }
        };
        match op.get_mut("decided") {
            Some(serde_json::Value::Object(d)) => stamp(d),
            Some(serde_json::Value::Array(a)) => a.iter_mut().filter_map(|d| d.as_object_mut()).for_each(stamp),
            _ => {}
        }
    }
}

/// The decisions an inline `instances:` row carries under `decided:` (when the entity declares
/// no field of that name): one decision or a list.
pub fn row_decisions(v: &Yaml) -> Vec<Decision> {
    match v {
        Yaml::Sequence(_) => serde_yaml::from_value(v.clone()).unwrap_or_default(),
        Yaml::Mapping(_) => serde_yaml::from_value::<Decision>(v.clone()).map(|d| vec![d]).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Every decision in the space, in file order: metrics and their variants, guardrails, words,
/// entities (their fields, links, bindings, inline rows and waivers), actions (their skips and
/// waivers), functions and sources.
pub fn all(ont: &Ontology) -> Vec<Row> {
    let mut out = Vec::new();
    let mut push = |on: &'static str, name: String, open: &str, file: &str, ds: &[Decision]| {
        for d in ds {
            out.push(Row::of(on, name.clone(), open, file, d));
        }
    };
    for m in ont.metrics.values() {
        push("metric", m.name.clone(), &m.name, &m.file, &m.decided);
        for v in &m.variants {
            push("variant", format!("{} [{}]", m.name, v.when.trim()), &m.name, &m.file, &v.decided);
        }
    }
    for c in ont.constraints.values() {
        push("guardrail", c.id.clone(), &c.id, &c.file, &c.decided);
    }
    for g in &ont.glossary {
        push("word", g.term.clone(), &g.term, g.file_or_default(), &g.decided);
    }
    for t in ont.types.values() {
        push("entity", t.name.clone(), &t.name, &t.file, &t.decided);
        for (pn, p) in t.own_properties() {
            if let crate::schema::PropertySpec::Full(p) = p {
                push("field", format!("{}.{}", t.name, pn), &t.name, &t.file, &p.decided);
            }
        }
        if let Some(s) = &t.source {
            push("binding", t.name.clone(), &t.name, &t.file, &s.decided);
        }
        if let Some(s) = &t.sample {
            push("sample", t.name.clone(), &t.name, &t.file, &s.decided);
        }
        if !t.properties.contains_key("decided") {
            let kp = t.key_property();
            for inst in &t.instances {
                let Some(v) = inst.get("decided") else { continue };
                let key = kp.as_ref().and_then(|k| inst.get(k)).or_else(|| inst.get("id")).or_else(|| inst.get("name")).map(crate::ontology::yaml_words).unwrap_or_else(|| "?".into());
                push("row", format!("{}:{}", t.name, key), &t.name, &t.file, &row_decisions(v));
            }
        }
    }
    for r in &ont.relationships {
        push("link", r.qualified(), &r.qualified(), &r.file, &r.decided);
    }
    for a in ont.actions.values() {
        push("action", a.name.clone(), &a.name, &a.file, &a.decided);
    }
    for f in ont.functions.values() {
        push("function", f.name.clone(), &f.name, &f.file, &f.decided);
    }
    for s in ont.sources.values() {
        push("source", s.connection.clone(), &s.connection, &s.file, &s.decided);
    }
    // a known question's decisions (preview `known-questions@1`)
    for q in ont.questions.values() {
        push("question", q.name.clone(), &q.name, &q.file, &q.decided);
    }
    // approved exceptions are decisions too: a skip that says who and when, and every waiver
    for a in ont.actions.values() {
        for k in a.skips.iter().filter(|k| k.by.is_some() || k.at.is_some() || k.source.is_some()) {
            out.push(Row { on: "skip", name: format!("{} skips {}", a.name, k.id), id: None, by: k.by.clone().unwrap_or_default(), at: k.at.clone().unwrap_or_default(), status: "decided".into(), statement: k.reason.trim().to_string(), sources: k.source.clone().into_iter().collect(), supersedes: None, file: a.file.clone(), open: a.name.clone(), facts: None, private: false });
        }
    }
    let waivers = ont.types.values().map(|t| (&t.name, &t.file, &t.waivers)).chain(ont.actions.values().map(|a| (&a.name, &a.file, &a.waivers)));
    for (owner, file, ws) in waivers {
        for w in ws {
            out.push(Row { on: "waiver", name: format!("{} waives {} for {}", owner, w.rule, w.row), id: None, by: w.by.trim().to_string(), at: w.at.trim().to_string(), status: "decided".into(), statement: w.reason.trim().to_string(), sources: w.source.clone().into_iter().collect(), supersedes: None, file: file.clone(), open: owner.clone(), facts: None, private: false });
        }
    }
    out
}

/// Whether `supersedes:` is written as a date (`2026-12-12`) rather than an id (0.4.18).
pub fn is_day(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok()
}

/// The decisions `supersedes:` can name, indexed once (0.4.18 review): by id on a definition, and the ones
/// with no id by the item and day they were made. Linear in the rows, however many say `supersedes:`.
pub struct Named {
    by_id: std::collections::HashMap<(String, String), usize>,
    by_day: std::collections::HashMap<(&'static str, String, String, String), Vec<usize>>,
}

impl Named {
    pub fn of(rows: &[Row]) -> Named {
        let mut by_id = std::collections::HashMap::new();
        let mut by_day: std::collections::HashMap<(&'static str, String, String, String), Vec<usize>> = std::collections::HashMap::new();
        for (j, x) in rows.iter().enumerate() {
            match x.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(id) => {
                    by_id.entry((x.open.clone(), id.to_string())).or_insert(j);
                }
                None => by_day.entry((x.on, x.open.clone(), x.name.clone(), x.at.trim().to_string())).or_default().push(j),
            }
        }
        Named { by_id, by_day }
    }

    /// The decision `rows[i]` replaces (its `supersedes:`), by its place in `rows`: the one with that `id` on
    /// the same definition, or, written as a day, the only decision with no id on the same item (the same
    /// row, field or definition) made that day: `supersedes: 2026-12-12` closes the question asked then.
    /// Never itself.
    pub fn which(&self, rows: &[Row], i: usize) -> Option<usize> {
        let r = &rows[i];
        let sup = r.supersedes.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        if let Some(j) = self.by_id.get(&(r.open.clone(), sup.to_string())).copied().filter(|j| *j != i) {
            return Some(j);
        }
        if !is_day(sup) {
            return None;
        }
        let same: Vec<usize> = self.by_day.get(&(r.on, r.open.clone(), r.name.clone(), sup.to_string())).map(|v| v.iter().copied().filter(|j| *j != i).collect()).unwrap_or_default();
        match same.as_slice() {
            [one] => Some(*one),
            _ => None,
        }
    }
}

/// The places in `rows` of the decisions a later one replaces (`supersedes:`): an open question there is
/// answered, so To settle and `status: open` leave it out (0.4.18).
pub fn replaced(rows: &[Row]) -> std::collections::HashSet<usize> {
    if !rows.iter().any(|r| r.supersedes.is_some()) {
        return std::collections::HashSet::new();
    }
    let named = Named::of(rows);
    (0..rows.len()).filter(|i| rows[*i].supersedes.is_some()).filter_map(|i| named.which(rows, i)).collect()
}

/// The questions still to settle: open, or two sources that disagree, and not replaced by a later
/// decision that says `supersedes:` (0.4.18).
pub fn to_settle(ont: &Ontology) -> Vec<Row> {
    let rows = all(ont);
    let gone = replaced(&rows);
    // a stub a move left behind asks nothing: its questions went with it (changing spaces, B4 of the release review)
    rows.into_iter().enumerate().filter(|(i, d)| (d.status == "open" || d.status == "conflict") && !gone.contains(i) && !crate::retired::moved_away(ont, d.on, &d.open)).map(|(_, d)| d).collect()
}

/// How an AI's own working rule starts when it was saved as an open question (W184, 0.4.21): an instruction
/// ("Record the counterproposal without inferring acceptance", "Keep status as open text because …"), never a
/// question. Read with `reads_as_rule`, which the check and Needs you both call, so they never disagree.
pub const RULE_STARTS: [&str; 20] = ["record", "keep", "treat", "use", "store", "model", "track", "capture", "preserve", "leave", "never", "always", "do not", "don't", "avoid", "ensure", "represent", "maintain", "retain", "note that"];

/// The words that, right after an instruction word, make it a job for a person rather than a rule ("Record
/// whether Globex accepted the fee", "Keep or drop the old status").
const ASKING: [&str; 13] = ["whether", "or", "if", "which", "what", "who", "whom", "whose", "when", "where", "why", "how", "either"];

/// The instruction words that are nouns too ("Store 14 is missing", "Record count for March", "Use case for the
/// export"): one reads as an instruction only when what follows is a word an instruction takes (`TAKES`, 0.4.21 review).
const ALSO_NOUNS: [&str; 7] = ["record", "store", "model", "track", "use", "capture", "leave"];

/// What follows an instruction in a rule: "Record the …", "Store each …", "Use only …".
const TAKES: [&str; 21] = ["the", "a", "an", "each", "every", "all", "any", "it", "them", "its", "their", "this", "that", "these", "those", "one", "both", "only", "as", "no", "our"];

/// After "do not", "don't" or "never": a person saying what they don't know yet, not a rule ("Don't know who owns
/// the feed yet", "Never heard back from Globex").
const NOT_YET: [&str; 8] = ["know", "have", "heard", "seen", "got", "yet", "sure", "remember"];

/// Whether an open entry's statement reads as a rule for how to record or read something, not a question a
/// person answers (W184): no `?` anywhere, and its first words an instruction (`RULE_STARTS`) not followed by an
/// asking word (`ASKING`). When in doubt it says no: a question in another language, or a rule that starts
/// another way, stays a question.
pub fn reads_as_rule(statement: &str) -> bool {
    let t = statement.trim().trim_start_matches(['\'', '"', '“', '‘', '*', '-', '•']).trim_start();
    if t.is_empty() || t.contains('?') || t.contains('？') {
        return false;
    }
    let words: Vec<String> = t.split_whitespace().map(|w| w.replace('’', "'").trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_lowercase()).collect();
    // a choice anywhere in it ("Use net or gross revenue for the bonus") is for a person to make
    if words.iter().any(|w| w == "or") {
        return false;
    }
    RULE_STARTS.iter().any(|start| {
        let first: Vec<&str> = start.split(' ').collect();
        if words.len() < first.len() || words.iter().zip(&first).any(|(w, f)| w != f) {
            return false;
        }
        // "Record whether …", "Keep or drop …": a job for a person; an instruction alone ("Never.") is no rule
        let Some(next) = words.get(first.len()).map(String::as_str) else { return false };
        if ASKING.contains(&next) {
            return false;
        }
        // "Store 14 is missing …" is about a store; "Store the fee in USD" is a rule, and so is a plural with no
        // "the" before how to keep it ("Record counterproposals without inferring acceptance", "Model refunds as …")
        let then = words.get(first.len() + 1).map(String::as_str).unwrap_or("");
        if ALSO_NOUNS.contains(start) && !TAKES.contains(&next) && !matches!(then, "as" | "without" | "into") {
            return false;
        }
        // "Don't know who owns the feed yet": nobody knows yet, which is a question
        !(matches!(*start, "do not" | "don't" | "never") && NOT_YET.contains(&next))
    })
}

/// Whether an entry still to settle is an AI's rule saved as a question (W184, 0.4.21): open (never a conflict), not
/// private, and its statement reads as a rule. What W184 warns about and what Needs you groups apart, one test.
pub fn is_rule_like(r: &Row) -> bool {
    r.status == "open" && !r.private && !matches!(r.on, "skip" | "waiver") && reads_as_rule(&r.statement)
}

/// Where `set_decision_status` (and `add_decision`) find one decision: `{kind, name, field | link | row | binding |
/// when, decision}`, its `decision` its id or, with none, the day it was made and its `statement`. `None` for what no op names (a
/// sample's, a skip's, a waiver's) and for one with neither an id nor a day.
pub fn op_target(r: &Row) -> Option<serde_json::Value> {
    use serde_json::json;
    let id = r.id.clone().map(|i| i.trim().to_string()).filter(|i| !i.is_empty());
    let decision = id.clone().or_else(|| is_day(&r.at).then(|| r.at.trim().to_string()))?;
    let after = |sep: char| r.name.split_once(sep).map(|(_, b)| b.to_string()).unwrap_or_default();
    let mut j = match r.on {
        "metric" | "guardrail" | "word" | "entity" | "action" | "function" | "source" | "question" => json!({ "kind": r.on, "name": r.open }),
        "variant" => {
            // only the one bracket the name closes with: `channel in ["web", "app"]` keeps its own (0.4.21 review)
            let when = r.name.split_once(" [").map(|(_, w)| w.strip_suffix(']').unwrap_or(w).to_string()).unwrap_or_default();
            json!({ "kind": "metric", "name": r.open, "when": when })
        }
        "field" => json!({ "kind": "entity", "name": r.open, "field": after('.') }),
        "row" => json!({ "kind": "entity", "name": r.open, "row": after(':') }),
        "binding" => json!({ "kind": "entity", "name": r.open, "binding": true }),
        "link" => {
            let (from, link) = r.open.split_once('.').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
            json!({ "kind": "entity", "name": from, "link": link })
        }
        _ => return None,
    };
    j["decision"] = json!(decision);
    // by its day, its words pick it among others made that day on the same item
    if id.is_none() {
        j["statement"] = json!(r.statement);
    }
    Some(j)
}

/// One entry still to settle as Needs you and `/api/settle` give it: the row, whether it reads as a rule (W184), and
/// where `set_decision_status` finds it (`target`), so "It's decided" is one op.
pub fn settle_json(r: &Row) -> serde_json::Value {
    let mut j = serde_json::to_value(r).unwrap_or_default();
    if is_rule_like(r) {
        j["reads_as_rule"] = serde_json::json!(true);
    }
    if let Some(t) = op_target(r) {
        j["target"] = t;
    }
    j
}

/// What `list(kind="decision")` narrows by.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub status: Option<String>,
    pub by: Option<String>,
    pub source_kind: Option<String>,
    /// The definition it is on, or part of its name (`revenue`, `Order`).
    pub about: Option<String>,
    pub q: Option<String>,
}

/// The decisions that pass the filter.
pub fn select(ont: &Ontology, f: &Filter) -> Vec<Row> {
    let has = |hay: &str, needle: &Option<String>| needle.as_ref().map(|n| hay.to_lowercase().contains(&n.trim().to_lowercase())).unwrap_or(true);
    let rows = all(ont);
    let gone = replaced(&rows);
    rows.into_iter()
        .enumerate()
        // `open` is everything not settled: an open question, and two sources that disagree, that no later
        // decision replaces (`supersedes:`, 0.4.18)
        .filter(|(i, r)| f.status.as_ref().map(|s| { let s = s.trim().to_ascii_lowercase(); (r.status == s || (s == "open" && r.status == "conflict")) && !((s == "open" || s == "conflict") && gone.contains(i)) }).unwrap_or(true))
        .map(|(_, r)| r)
        .filter(|r| has(&r.by, &f.by))
        .filter(|r| f.source_kind.as_ref().map(|k| r.sources.iter().any(|s| s.kind.eq_ignore_ascii_case(k.trim()))).unwrap_or(true))
        .filter(|r| f.about.as_ref().map(|a| r.open.eq_ignore_ascii_case(a.trim()) || r.name.to_lowercase().contains(&a.trim().to_lowercase())).unwrap_or(true))
        // words in its text as the caller reads it: on the public view a private name is `(private)`
        .filter(|r| has(&format!("{} {}", ont.seen(&r.name), ont.seen(&r.statement)), &f.q))
        .collect()
}

/// Our words, never the thread's (W139; refused by every op): one line of at most 280 characters,
/// with no email address, no mail header (`From:`, `Subject:`, "wrote:"), no `>` quote line and
/// no long quoted passage.
pub fn statement_ok(s: &str) -> Result<(), String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("a decision says what was decided, in our own words (`statement`)".into());
    }
    if t.chars().count() > 280 {
        return Err(format!("a decision's statement is at most 280 characters, our own words; this one is {}", t.chars().count()));
    }
    if t.contains('\n') || t.contains('\r') {
        return Err("a decision's statement is one line, our own words: never pasted from the thread".into());
    }
    let lower = t.to_lowercase();
    if ["from:", "subject:", "sent:", "wrote:", "cc:", "to: "].iter().any(|h| lower.contains(h)) || t.starts_with('>') {
        return Err("a decision's statement looks copied from a message (a mail header or a quote line): say it in our own words and keep the thread behind its link".into());
    }
    if t.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.');
        w.contains('@') && w.split('@').nth(1).map(|d| d.contains('.')).unwrap_or(false)
    }) {
        return Err("a decision's statement holds an email address: name the person or their role instead".into());
    }
    for (open, close) in [('"', '"'), ('“', '”')] {
        let mut rest = t;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len_utf8()..];
            let Some(j) = after.find(close) else { break };
            if after[..j].split_whitespace().count() > 8 {
                return Err("a decision's statement quotes more than a few words: say it in our own words and keep the thread behind its link".into());
            }
            rest = &after[j + close.len_utf8()..];
        }
    }
    Ok(())
}

/// What is wrong with one decision, in words (W139); empty when nothing.
pub fn problems(d: &Decision) -> Vec<String> {
    let mut out = Vec::new();
    if d.by.trim().is_empty() {
        out.push("says no `by` (who decided: a name or a role)".to_string());
    } else if let Err(why) = crate::people::owner_ok(d.by.trim()) {
        out.push(format!("`by: {}`: {}", d.by.trim(), why));
    }
    let status = d.status_word();
    if !crate::schema::DECISION_STATUS.contains(&status.as_str()) {
        out.push(format!("`status: {}` is not one of {}", status, crate::schema::DECISION_STATUS.join(", ")));
    }
    let at = d.at.trim();
    if at.is_empty() {
        if status == "decided" {
            out.push("says no `at` (the date it was decided)".to_string());
        }
    } else if chrono::NaiveDate::parse_from_str(at, "%Y-%m-%d").is_err() {
        out.push(format!("`at: {}` is not a date like 2026-11-20", at));
    }
    if let Err(why) = statement_ok(&d.statement) {
        out.push(why);
    }
    let sources = d.sources();
    if status == "conflict" && sources.len() < 2 {
        out.push("is a conflict, so it names both sides: two `source:` entries".to_string());
    }
    for s in &sources {
        let k = s.kind.trim().to_ascii_lowercase();
        if k.is_empty() {
            out.push(format!("has a `source:` with no `kind` ({})", DECISION_SOURCES.join(", ")));
        } else if !DECISION_SOURCES.contains(&k.as_str()) {
            // `run` (a step of an agent's run, learn_run) is a known kind since format 5
            out.push(format!("`source.kind: {}` is not one of {}; it is kept as written", s.kind.trim(), DECISION_SOURCES.join(", ")));
        }
        // a path or id that holds a secret (0.4.17): never kept, never said back
        if s.reference.as_deref().is_some_and(crate::references::ref_secret) {
            out.push("`source.ref` looks like it holds a login, a token or a key; keep the file's path or id only".to_string());
        }
        if let Some(l) = s.link.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            let low = l.to_ascii_lowercase();
            if !(low.starts_with("https://") || low.starts_with("http://")) {
                // never echoed: only its kind of address (`javascript:`, `data:`, `postgresql:`), as a link
                // can hold a password or a whole file
                let scheme: String = l.split(':').next().filter(|x| x.len() < l.len() && x.len() <= 20 && x.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))).map(|x| format!(" (a `{}:` address)", x.to_ascii_lowercase())).unwrap_or_default();
                out.push(format!("`source.link`{} is not a web address; Lorefile shows only https and http links and never fetches one", scheme));
            } else if k == crate::references::FILE_KIND && !low.starts_with("https://") {
                // a file in the user's own storage (0.4.17): its https address, or none
                out.push("a `kind: file` source's `link` is the file's https:// address in your own storage; Lorefile keeps only https links to files. With no https address, leave `link` out and keep the file's path in `ref`".to_string());
            } else if let Some(why) = crate::references::link_problem(&format!("https://{}", &l[l.find("://").map(|i| i + 3).unwrap_or(0)..])).filter(|w| !w.starts_with("is not an https")) {
                // a login, a token or a signature in the address: never kept, and the link isn't echoed
                out.push(format!("`source.link` {}", why));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_our_own_words() {
        assert!(statement_ok("Revenue excludes staff orders.").is_ok());
        assert!(statement_ok("The renewal is \"monthly, not yearly\", says the order form.").is_ok());
        assert!(statement_ok("").is_err());
        assert!(statement_ok(&"word ".repeat(80)).is_err());
        assert!(statement_ok("line one\nline two").is_err());
        assert!(statement_ok("On Tue, Sam wrote: leave staff orders out").is_err());
        assert!(statement_ok("Ask sam@shop.example about it").is_err());
        assert!(statement_ok("They said \"we never count staff orders as marketing revenue at all, ever\"").is_err());
    }

    #[test]
    fn an_open_entry_that_is_an_instruction_reads_as_a_rule() {
        for rule in ["Record the counterproposal on implementation fee without inferring acceptance.", "Keep status as open text because new agreements can add states.", "Don't infer acceptance from silence.", "Do not merge the two partner lists", "never count staff orders", "Note that the fee is quarterly.", "“Treat Globex as the paying party.”"] {
            assert!(reads_as_rule(rule), "{:?} reads as a rule", rule);
        }
        // what an AI really writes, and the rules a review found (0.4.21 review)
        for rule in ["Record each partner's reply as it comes.", "Store the fee in USD.", "Use only paid orders.", "Track every change to the rate card.", "Never infer the renewal from silence.", "Record counterproposals without inferring acceptance.", "Model refunds as negative orders."] {
            assert!(reads_as_rule(rule), "{:?} reads as a rule", rule);
        }
        for question in ["Which tables hold each brand's spend?", "Record whether Globex accepted the fee", "Keep or drop the old status?", "Keep or drop the old status", "Owner of the feed not confirmed yet", "Records show the fee was paid in March", "Is the fee monthly? Record it either way", "Keep", "Useful to know which team owns it", "",
            // a noun first, not knowing yet, a choice later on (the 0.4.21 review's real questions)
            "Store 14 is missing from the feed, confirm with ops", "Store hours for the Leeds branch not confirmed", "Record count for March looks low against the warehouse", "Model year missing for older vehicles", "Use of the legacy rate card after March still to be agreed", "Use case for the Globex export still unclear", "Leave policy for contractors unclear", "Track record of Globex payments: ask finance", "Capture rate differs between Meta and Google",
            "Don't know who owns the feed yet", "Do not have the fee schedule from Globex yet", "Never heard back from Globex on the fee",
            "Keep the old rate card for 2027 or move to the new one", "Treat refunds as negative revenue, or leave them out", "Use net or gross revenue for the bonus"] {
            assert!(!reads_as_rule(question), "{:?} is not a rule", question);
        }
    }

    #[test]
    fn an_entry_says_where_set_decision_status_finds_it() {
        let row = |on: &'static str, name: &str, open: &str, id: Option<&str>, at: &str| Row { on, name: name.into(), id: id.map(String::from), by: "Acme".into(), at: at.into(), status: "open".into(), statement: "Keep it.".into(), sources: vec![], supersedes: None, file: "f.yaml".into(), open: open.into(), facts: None, private: false };
        assert_eq!(op_target(&row("field", "Term.status", "Term", None, "2026-12-14")), Some(serde_json::json!({ "kind": "entity", "name": "Term", "field": "status", "decision": "2026-12-14", "statement": "Keep it." })));
        assert_eq!(op_target(&row("row", "Client:acme", "Client", Some("q1"), "")), Some(serde_json::json!({ "kind": "entity", "name": "Client", "row": "acme", "decision": "q1" })));
        assert_eq!(op_target(&row("link", "Spend.billed_under", "Spend.billed_under", Some("q2"), "")), Some(serde_json::json!({ "kind": "entity", "name": "Spend", "link": "billed_under", "decision": "q2" })));
        assert_eq!(op_target(&row("variant", "revenue [channel == \"web\"]", "revenue", Some("q3"), "")), Some(serde_json::json!({ "kind": "metric", "name": "revenue", "when": "channel == \"web\"", "decision": "q3" })));
        assert_eq!(op_target(&row("variant", "revenue [channel in [\"web\", \"app\"]]", "revenue", Some("q4"), "")).unwrap()["when"], serde_json::json!("channel in [\"web\", \"app\"]"), "its own bracket kept");
        assert_eq!(op_target(&row("entity", "Term", "Term", None, "last week")), None, "neither an id nor a day");
        assert!(is_rule_like(&row("entity", "Term", "Term", None, "2026-12-14")));
    }

    #[test]
    fn a_decision_is_checked() {
        let d: Decision = serde_yaml::from_str("by: Finance lead\nat: 2026-11-20\nstatement: Revenue excludes staff orders.\nsource: { kind: gmail, ref: 7f3e91, link: \"https://mail.example/7f3e91\" }\n").unwrap();
        assert!(problems(&d).is_empty(), "{:?}", problems(&d));
        let c: Decision = serde_yaml::from_str("by: Sales lead\nstatement: The pricing page says monthly, the order form says yearly.\nstatus: conflict\nsource: { kind: document, ref: pricing-page }\n").unwrap();
        assert!(problems(&c).iter().any(|p| p.contains("both sides")), "{:?}", problems(&c));
        let bad: Decision = serde_yaml::from_str("by: ''\nat: last week\nstatement: x\nstatus: maybe\nsource: { kind: fax, link: www.example }\n").unwrap();
        let p = problems(&bad);
        assert_eq!(p.len(), 5, "{:?}", p);
    }
}

/// The kinds of item a file holds, as (list, id key): what `keep` looks through.
const ITEMS: [(&str, &str); 8] = [("metrics", "metric"), ("constraints", "id"), ("actions", "action"), ("entities", "entity"), ("terms", "term"), ("functions", "function"), ("sources", "connection"), ("relationships", "relationship")];

/// Copies `decided:` from `old` onto `new` wherever `new` left one out, inside an item: its
/// variants (by `when`), fields, links, binding and sample. Returns how many lists it copied.
fn carry(old: &Yaml, new: &mut serde_yaml::Mapping) -> usize {
    let k = |s: &str| Yaml::String(s.to_string());
    let mut n = 0;
    if let Some(d) = old.get("decided").filter(|d| d.as_sequence().map(|l| !l.is_empty()).unwrap_or(d.is_mapping())) {
        if new.get(k("decided")).map(|v| v.is_null() || v.as_sequence().map(|l| l.is_empty()).unwrap_or(false)).unwrap_or(true) {
            new.insert(k("decided"), d.clone());
            n += 1;
        }
    }
    if let (Some(ov), Some(Yaml::Sequence(nv))) = (old.get("variants").and_then(|v| v.as_sequence()), new.get_mut(k("variants"))) {
        for x in nv.iter_mut() {
            let when = x.get("when").and_then(|w| w.as_str()).map(|w| w.trim().to_string());
            if let (Some(w), Some(xm)) = (when, x.as_mapping_mut()) {
                if let Some(o) = ov.iter().find(|o| o.get("when").and_then(|ow| ow.as_str()).map(|ow| ow.trim() == w).unwrap_or(false)) {
                    n += carry(o, xm);
                }
            }
        }
    }
    for map_key in ["properties", "relationships"] {
        if let (Some(om), Some(Yaml::Mapping(nm))) = (old.get(map_key).and_then(|v| v.as_mapping()), new.get_mut(k(map_key))) {
            for (name, nvv) in nm.iter_mut() {
                if let (Some(o), Some(x)) = (om.get(name), nvv.as_mapping_mut()) {
                    n += carry(o, x);
                }
            }
        }
    }
    for one in ["source", "sample"] {
        if let (Some(o), Some(Yaml::Mapping(x))) = (old.get(one), new.get_mut(k(one))) {
            n += carry(o, x);
        }
    }
    n
}

/// An agent's whole new text of a file, with every decision the old text had that the new one
/// left out put back (0.3.4 item 1: decisions are kept through every rewrite). Only the items
/// that lost one are written again. Returns the text and how many it put back.
pub fn keep(old_text: &str, new_text: &str, file: &str) -> (String, usize) {
    let (Ok(old), Ok(new)) = (serde_yaml::from_str::<Yaml>(old_text), serde_yaml::from_str::<Yaml>(new_text)) else { return (new_text.to_string(), 0) };
    let mut text = new_text.to_string();
    let mut total = 0;
    for (list, id_key) in ITEMS {
        let olds: Vec<&Yaml> = if old.get(id_key).is_some() && old.get(list).is_none() { vec![&old] } else { old.get(list).and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default() };
        for o in olds {
            let Some(id) = o.get(id_key).map(crate::ontology::yaml_words) else { continue };
            let exists = if new.get(id_key).map(crate::ontology::yaml_words).as_deref() == Some(id.as_str()) {
                true
            } else {
                new.get(list).and_then(|l| l.as_sequence()).map(|l| l.iter().any(|x| x.get(id_key).map(crate::ontology::yaml_words).as_deref() == Some(id.as_str()))).unwrap_or(false)
            };
            if !exists {
                continue;
            }
            let mut put = 0;
            if let Ok(t) = crate::patch::edit_item(&text, file, list, id_key, &id, |m| {
                put = carry(o, m);
                Ok(())
            }) {
                if put > 0 {
                    text = t;
                    total += put;
                }
            }
        }
    }
    (text, total)
}

#[cfg(test)]
mod keep_tests {
    #[test]
    fn a_rewrite_that_drops_decisions_gets_them_back() {
        let old = "metrics:\n  - metric: revenue\n    description: Paid orders.\n    source: { connection: shop, table: orders }\n    decided:\n      - { by: Finance lead, at: 2026-11-20, statement: Staff orders are out. }\n    variants:\n      - when: channel == \"web\"\n        source: { connection: shop, table: web_orders }\n        decided: [{ by: Growth lead, at: 2026-11-21, statement: Web orders only. }]\n";
        let new = "metrics:\n  - metric: revenue\n    description: Paid orders, net of refunds.\n    source: { connection: shop, table: orders }\n    variants:\n      - when: channel == \"web\"\n        source: { connection: shop, table: web_orders }\n";
        let (t, n) = super::keep(old, new, "logic/m.yaml");
        assert_eq!(n, 2, "{}", t);
        let v: serde_yaml::Value = serde_yaml::from_str(&t).unwrap();
        assert_eq!(v["metrics"][0]["description"], "Paid orders, net of refunds.");
        assert_eq!(v["metrics"][0]["decided"][0]["by"], "Finance lead");
        assert_eq!(v["metrics"][0]["variants"][0]["decided"][0]["by"], "Growth lead");
        // nothing to put back: unchanged
        let (same, n) = super::keep(old, old, "logic/m.yaml");
        assert_eq!((same.as_str(), n), (old, 0));
    }
}
