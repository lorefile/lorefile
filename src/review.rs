//! Reviewing what agents propose, in plain words (specs/2026-11-27-review-flow.md).
//!
//! A proposal is reviewed by meaning, not by lines: the space is compiled as it
//! is and with the proposal's files laid over it, and the two are compared thing
//! by thing (entities and their columns, links, numbers, rules, words, sources,
//! functions, actions). The page only renders the answer, so every rule lives here.
//! Nothing here writes; the only I/O is reading the space through `check_many`.

use crate::edit;
use crate::learn;
use crate::loader::Overrides;
use crate::ontology::{snake, Ontology};
use crate::patch;
use crate::proposals::{Proposal, Replay};
use crate::schema::{Grade, MetricDef, MetricSource, Property, TypeDef};
use crate::validate::{Diag, Level, Report};
use regex::Regex;
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub mod big;
pub mod picture;
mod parts;
mod whole;

pub(crate) use parts::left_out;
pub use whole::{compare_whole, lets_through, save_words, stops_more, StopsFor, Takes};

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

pub mod words {
    use super::*;

    /// A regex by its pattern, compiled once and kept: the patterns here are a fixed few, and
    /// compiling them for every metric cost more than the matching. `None` when it does not compile.
    fn rx(pattern: &str) -> Option<Regex> {
        static KEPT: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<Regex>>>> = std::sync::OnceLock::new();
        let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        kept.entry(pattern.to_string()).or_insert_with(|| Regex::new(pattern).ok()).clone()
    }

    /// `PromoSale` → "Promo sale", `promo_sale_revenue` → "Promo sale revenue". A name in capitals stays.
    pub fn label(name: &str) -> String {
        if !name.chars().any(|c| c.is_lowercase()) {
            return name.to_string();
        }
        let s = snake(name).replace('_', " ");
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    }

    /// What a word means, as a review says it (0.4.21): "Client", or for a word that means a field (`Client.onboarding_contact`)
    /// "the field onboarding contact of Client".
    pub fn means_words(ont: &Ontology, means: &str) -> String {
        match ont.word_field(means) {
            Some((e, f)) => format!("the field {} of {}", snake(&f).replace('_', " "), label(&e)),
            None => label(means),
        }
    }

    /// A currency is three capital letters (USD, EUR) or a currency sign.
    pub fn is_currency(unit: &str) -> bool {
        let u = unit.trim();
        (u.len() == 3 && u.chars().all(|c| c.is_ascii_uppercase())) || matches!(u, "$" | "€" | "£" | "¥" | "₹")
    }

    /// The type of a column in words: "text", "whole number", "money (USD)", "yes / no".
    pub fn type_word(p: &Property) -> String {
        let unit = p.unit.as_deref().unwrap_or("").trim();
        match p.kind.as_str() {
            "string" => "text".into(),
            "integer" if !unit.is_empty() => format!("whole number ({})", unit),
            "integer" => "whole number".into(),
            "number" if is_currency(unit) => format!("money ({})", unit),
            "number" if !unit.is_empty() => format!("number ({})", unit),
            "number" => "number".into(),
            "boolean" => "yes / no".into(),
            "date" => "date".into(),
            "datetime" => "date and time".into(),
            "enum" if p.values.is_empty() => "one of (no values listed)".into(),
            "enum" => format!("one of {}", p.values.iter().map(yaml_text).collect::<Vec<_>>().join(", ")),
            "json" => "structured data".into(),
            other => other.to_string(),
        }
    }

    fn yaml_text(v: &serde_yaml::Value) -> String {
        match v {
            serde_yaml::Value::String(s) => s.clone(),
            other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
        }
    }

    /// What one row is called, from the key: `line_id` → "lines", `order_id` → "orders", else "rows".
    pub fn rows_noun(key: Option<&str>) -> String {
        match key.and_then(|k| k.strip_suffix("_id")) {
            Some(stem) if !stem.is_empty() && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => format!("{}s", stem.replace('_', " ")),
            _ => "rows".into(),
        }
    }

    /// `sum(revenue)` → "add up revenue"; `None` when it is not one of the plain forms.
    pub fn measure_words(m: &str, rows: &str) -> Option<String> {
        let m = m.trim();
        let pats: [(&str, &str); 9] = [
            (r"(?i)^sum\s*\(\s*([A-Za-z_][\w]*)\s*\)$", "add up $1"),
            (r"(?i)^sum\s+(?:of\s+)?([A-Za-z_][\w]*)$", "add up $1"),
            (r"(?i)^count\s*\(\s*distinct\s+([A-Za-z_][\w]*)\s*\)$", "count the different $1"),
            (r"(?i)^count\s+distinct\s+([A-Za-z_][\w]*)$", "count the different $1"),
            (r"(?i)^(?:avg|average|mean)\s*\(\s*([A-Za-z_][\w]*)\s*\)$", "average $1"),
            (r"(?i)^(?:avg|average|mean)\s+(?:of\s+)?([A-Za-z_][\w]*)$", "average $1"),
            (r"(?i)^max\s*\(\s*([A-Za-z_][\w]*)\s*\)$", "the largest $1"),
            (r"(?i)^min\s*\(\s*([A-Za-z_][\w]*)\s*\)$", "the smallest $1"),
            (r"(?i)^count\s*\(\s*([A-Za-z_][\w]*)\s*\)$", "count rows with a $1"),
        ];
        if rx(r"(?i)^count\s*(\(\s*(\*|1)\s*\)|\s+rows)?$").map(|r| r.is_match(m)).unwrap_or(false) {
            return Some(format!("count {}", rows));
        }
        for (p, out) in pats {
            if let Some(re) = rx(p) {
                if let Some(c) = re.captures(m) {
                    return Some(out.replace("$1", &c[1]));
                }
            }
        }
        None
    }

    fn unquote(v: &str) -> String {
        let v = v.trim();
        if v.len() >= 2 && ((v.starts_with('\'') && v.ends_with('\'')) || (v.starts_with('"') && v.ends_with('"'))) {
            v[1..v.len() - 1].to_string()
        } else {
            v.to_string()
        }
    }

    /// One comparison of a filter in words, or `None`.
    fn condition(c: &str, rows: &str) -> Option<String> {
        let c = c.trim();
        let id = r"([A-Za-z_][\w]*)";
        let lit = r#"('[^']*'|"[^"]*"|-?\d+(?:\.\d+)?|true|false|TRUE|FALSE)"#;
        let cap = |p: &str| rx(p).and_then(|r| r.captures(c).map(|m| (1..m.len()).map(|i| m.get(i).map(|x| x.as_str().to_string()).unwrap_or_default()).collect::<Vec<_>>()));
        if let Some(v) = cap(&format!(r"(?i)^not\s+{}$", id)) {
            return Some(format!("leaving out {} where {} is true", rows, v[0]));
        }
        if let Some(v) = cap(&format!(r"^{}$", id)) {
            return Some(format!("only {} where {} is true", rows, v[0]));
        }
        if let Some(v) = cap(&format!(r"(?i)^{}\s+is\s+not\s+null$", id)) {
            return Some(format!("leaving out {} where {} is empty", rows, v[0]));
        }
        if let Some(v) = cap(&format!(r"(?i)^{}\s+is\s+null$", id)) {
            return Some(format!("only {} where {} is empty", rows, v[0]));
        }
        if let Some(v) = cap(&format!(r"(?i)^{}\s+not\s+in\s*\(([^()]*)\)$", id)) {
            return Some(format!("leaving out {} where {} is one of {}", rows, v[0], v[1].split(',').map(unquote).collect::<Vec<_>>().join(", ")));
        }
        if let Some(v) = cap(&format!(r"(?i)^{}\s+in\s*\(([^()]*)\)$", id)) {
            return Some(format!("only {} where {} is one of {}", rows, v[0], v[1].split(',').map(unquote).collect::<Vec<_>>().join(", ")));
        }
        if let Some(v) = cap(&format!(r"^{}\s*(==|=|!=|<>)\s*{}$", id, lit)) {
            let val = unquote(&v[2]);
            let negated = v[1] == "!=" || v[1] == "<>";
            // a flag: `refunded = false` leaves out the refunded rows
            return Some(match (val.to_ascii_lowercase().as_str(), negated) {
                ("false", false) | ("true", true) => format!("leaving out {} where {} is true", rows, v[0]),
                ("true", false) | ("false", true) => format!("only {} where {} is true", rows, v[0]),
                (_, false) => format!("only {} where {} is {}", rows, v[0], val),
                (_, true) => format!("leaving out {} where {} is {}", rows, v[0], val),
            });
        }
        None
    }

    /// A filter of plain comparisons joined by `and`, in words; `None` when it is anything else.
    pub fn filter_words(f: &str, rows: &str) -> Option<String> {
        let f = f.trim();
        if f.is_empty() {
            return Some(String::new());
        }
        if rx(r"(?i)\s+or\s+").map(|r| r.is_match(f)).unwrap_or(true) {
            return None;
        }
        let parts: Vec<&str> = rx(r"(?i)\s+and\s+")?.split(f).collect();
        let said: Option<Vec<String>> = parts.iter().map(|p| condition(p, rows)).collect();
        said.map(|s| s.join(", "))
    }

    /// One recipe in words: (sentence, what is shown as written because it is not plain).
    pub fn recipe_sentence(src: &MetricSource, rows: &str) -> (String, Option<String>) {
        let measure = if src.measure.trim().is_empty() { None } else { measure_words(&src.measure, rows) };
        let head = match (&measure, src.measure.trim().is_empty()) {
            (Some(m), _) => m.clone(),
            (None, true) => format!("count {}", rows),
            (None, false) => "measure it as written".into(),
        };
        let mut as_written = Vec::new();
        if measure.is_none() && !src.measure.trim().is_empty() {
            as_written.push(src.measure.trim().to_string());
        }
        let filt = filter_words(&src.filter, rows);
        let sentence = match filt {
            Some(f) if f.is_empty() => head,
            Some(f) => format!("{}, {}", head, f),
            None => {
                as_written.push(format!("where {}", src.filter.trim()));
                format!("{}, only {} that pass the filter as written", head, rows)
            }
        };
        (sentence, if as_written.is_empty() { None } else { Some(as_written.join(" · ")) })
    }

    /// The rows of a metric are called by the grain of the entity bound to its table.
    pub fn rows_of(ont: &Ontology, src: &MetricSource) -> String {
        // the first entity bound to that table, from the index of bindings
        let first = if src.table.is_empty() { None } else { ont.bound_to_table(&src.connection, &src.table).first() };
        let key = first.and_then(|n| ont.types.get(n)).and_then(|t| t.key_property());
        rows_noun(key.as_deref())
    }

    /// A whole metric in words, plus what is shown as written.
    pub fn metric_sentence(m: &MetricDef, ont: &Ontology) -> (String, Option<String>) {
        if let Some(src) = &m.source {
            return recipe_sentence(src, &rows_of(ont, src));
        }
        if !m.variants.is_empty() {
            let mut code = Vec::new();
            let parts: Vec<String> = m
                .variants
                .iter()
                .map(|v| {
                    let (s, w) = recipe_sentence(&v.source, &rows_of(ont, &v.source));
                    if let Some(w) = w {
                        code.push(w);
                    }
                    format!("when {}: {}", v.when, s)
                })
                .collect();
            return (parts.join("; "), if code.is_empty() { None } else { Some(code.join(" · ")) });
        }
        if let Some(sql) = &m.sql {
            return ("counted by its own SQL".into(), Some(sql.trim().to_string()));
        }
        ("says nothing about where it comes from".into(), None)
    }

    /// `refunded == false` → "refunded must be false"; `None` when the rule is not that plain.
    pub fn rule_sentence(rule: &str) -> Option<String> {
        let re = rx(r#"^\s*([A-Za-z_][\w.]*)\s*(==|!=|>=|<=|>|<)\s*('[^']*'|"[^"]*"|-?\d+(?:\.\d+)?|true|false|[A-Za-z_][\w.]*)\s*$"#)?;
        let c = re.captures(rule)?;
        let lhs = c[1].trim_start_matches("this.").to_string();
        let rhs = unquote(&c[3]);
        let how = match &c[2] {
            "==" => "must be",
            "!=" => "must not be",
            ">=" => "must be at least",
            "<=" => "must be at most",
            ">" => "must be more than",
            _ => "must be less than",
        };
        Some(format!("{} {} {}", lhs, how, rhs))
    }

    pub fn severity_word(s: &str) -> &'static str {
        match s {
            "block" => "stops the action",
            "warn" => "warns",
            _ => "notes",
        }
    }

    /// Where rows come from, by the source's kind.
    pub fn source_sentence(kind: &str, server: Option<&str>) -> String {
        match kind.to_ascii_lowercase().as_str() {
            "from_user" => "files people give an agent".into(),
            "mcp" => format!("tools on the {} MCP server", server.unwrap_or("?")),
            "bigquery" => "a BigQuery dataset".into(),
            "snowflake" => "a Snowflake database".into(),
            "postgres" | "postgresql" => "a Postgres database".into(),
            "duckdb" => "a DuckDB database".into(),
            "csv" => "CSV files".into(),
            "markdown" => "a folder of Markdown notes".into(),
            "parquet" => "Parquet files".into(),
            "json" => "JSON files".into(),
            "inline" => "rows written in the YAML".into(),
            other => format!("a {} source", other),
        }
    }
}

use words::label;

// ---------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

fn props(t: &TypeDef) -> Vec<(String, Property)> {
    t.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect()
}

fn field_json(op: &str, name: &str, p: &Property) -> Json {
    json!({ "op": op, "name": name, "type": words::type_word(p), "description": p.description, "key": p.key })
}

fn binding_words(ont: &Ontology, t: &TypeDef) -> Option<String> {
    let s = t.source.as_ref()?;
    let kind = ont.sources.get(&s.connection).map(|x| words::source_sentence(&x.kind, crate::sources::masked(&x.server).as_deref())).unwrap_or_else(|| "a source that is not declared".into());
    let what = if !s.tool.is_empty() { format!("tool {}", s.tool) } else { s.table.clone() };
    Some(format!("rows come from {} ({}){}", s.connection, kind, if what.is_empty() { String::new() } else { format!(", {}", what) }))
}

fn word_in(text: &str, name: &str) -> bool {
    Regex::new(&format!(r"\b{}\b", regex::escape(name))).map(|r| r.is_match(text)).unwrap_or(false)
}

/// Everything in `ont` that mentions entity `name`, as short phrases.
fn uses_of_entity(ont: &Ontology, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for k in ont.kinds_of(name) {
        out.push(format!("the entity {}, a kind of {}", k, name));
    }
    for r in &ont.relationships {
        if r.from == name || r.to == name {
            out.push(format!("the link {} ({} → {})", r.name, r.from, r.to));
        }
    }
    for c in ont.constraints.values() {
        if c.applies_to == name {
            out.push(format!("the guardrail {}", c.id));
        }
    }
    for a in ont.actions.values() {
        if a.input_entities().iter().any(|(_, t)| t == name) {
            out.push(format!("the action {}", a.name));
        }
    }
    for g in &ont.glossary {
        if g.means == name {
            out.push(format!("the also-called word \"{}\"", g.term));
        }
    }
    let bound = ont.type_(name).and_then(|t| t.source.clone());
    for m in ont.metrics.values() {
        let recipe = serde_json::to_string(&(&m.source, &m.variants, &m.sql)).unwrap_or_default();
        let on_table = bound.as_ref().map(|b| m.source.as_ref().map(|s| s.connection == b.connection && s.table == b.table && !b.table.is_empty()).unwrap_or(false)).unwrap_or(false);
        if on_table || word_in(&recipe, name) || word_in(&m.description, name) {
            out.push(format!("the metric {}", m.name));
        }
    }
    for f in ont.functions.values() {
        if f.inputs.values().chain(f.outputs.values()).any(|t| t == name) {
            out.push(format!("the function {}", f.name));
        }
    }
    out
}

/// Everything in `ont` that mentions column `col` of entity `entity`: metric recipes on its table.
fn uses_of_column(ont: &Ontology, entity: &str, col: &str) -> Vec<String> {
    let Some(b) = ont.type_(entity).and_then(|t| t.source.clone()) else { return vec![] };
    let mut out = Vec::new();
    for m in ont.metrics.values() {
        let srcs: Vec<&MetricSource> = m.source.iter().chain(m.variants.iter().map(|v| &v.source)).collect();
        if srcs.iter().any(|s| s.connection == b.connection && s.table == b.table && (word_in(&s.filter, col) || word_in(&s.measure, col))) {
            out.push(format!("the metric {} (its recipe names {})", m.name, col));
        }
    }
    for c in ont.constraints.values() {
        if c.applies_to == entity && word_in(&c.rule, col) {
            out.push(format!("the guardrail {}", c.id));
        }
    }
    out
}

fn recipe_of(m: &MetricDef) -> Json {
    json!({ "source": m.source, "variants": m.variants, "sql": m.sql })
}

/// Each decided fact `after` has that `before` hasn't, as a line of the change ("decided d1, by Sam
/// on 2026-12-01: Budget must be confirmed in writing"), so a person sees the facts a change
/// brings, not only in the files (the 0.4.4 review, ontology 4).
fn decided_diffs(before: &[crate::schema::Decision], after: &[crate::schema::Decision]) -> Vec<Json> {
    after.iter().filter(|d| !before.contains(d)).map(|d| json!({ "what": "decided", "before": "", "after": decided_line(d) })).collect()
}

/// One decided fact in words.
fn decided_line(d: &crate::schema::Decision) -> String {
    let id = d.id.as_deref().map(|i| format!("{}, ", i)).unwrap_or_default();
    let at = if d.at.trim().is_empty() { String::new() } else { format!(" on {}", d.at.trim()) };
    format!("{}by {}{}: {}", id, d.by.trim(), at, d.statement.trim())
}

/// Before → after when they differ.
fn diff_text(what: &str, a: &str, b: &str) -> Option<Json> {
    (a.trim() != b.trim()).then(|| json!({ "what": what, "before": a, "after": b }))
}

/// The space without the proposal against the space with it, thing by thing.
pub fn compare(before: &Ontology, after: &Ontology) -> Vec<Json> {
    let mut out = Vec::new();

    // --- entities, with renames: one gone and one new where either name leads to the other (other
    // capitals, a word it has, the old name kept as a word), or the two have the same fields and rows.
    // By the exact name everywhere else: `type_` follows words, and would take one for the other ---
    let gone: Vec<&TypeDef> = before.types.values().filter(|t| !after.types.contains_key(&t.name)).collect();
    let new: Vec<&TypeDef> = after.types.values().filter(|t| !before.types.contains_key(&t.name)).collect();
    let shape = |t: &TypeDef| serde_json::to_string(&(props(t).iter().map(|(n, p)| (n.clone(), p.kind.clone())).collect::<Vec<_>>(), &t.source)).unwrap_or_default();
    let leads = |g: &TypeDef, n: &TypeDef| before.type_(&n.name).is_some_and(|b| b.name == g.name) || after.type_(&g.name).is_some_and(|a| a.name == n.name);
    let shapes: HashMap<*const TypeDef, String> = gone.iter().filter(|_| !new.is_empty()).chain(new.iter().filter(|_| !gone.is_empty())).map(|t| (*t as *const TypeDef, shape(t))).collect();
    let alike = |g: &TypeDef, n: &TypeDef| shapes.get(&(g as *const TypeDef)) == shapes.get(&(n as *const TypeDef));
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    for how in [&leads as &dyn Fn(&TypeDef, &TypeDef) -> bool, &alike] {
        for g in &gone {
            if renamed.contains_key(&g.name) {
                continue;
            }
            let matches: Vec<&&TypeDef> = new.iter().filter(|n| how(g, n) && !renamed.values().any(|v| v == &n.name)).collect();
            if matches.len() == 1 {
                renamed.insert(g.name.clone(), matches[0].name.clone());
            }
        }
    }
    for t in after.types.values() {
        match before.types.get(&t.name) {
            None if renamed.values().any(|v| v == &t.name) => {}
            None => {
                let ps = props(t);
                let key = ps.iter().find(|(_, p)| p.key).map(|(n, _)| n.clone());
                let mut j = json!({
                    "kind": "entity", "op": "add", "name": t.name, "label": label(&t.name),
                    "description": t.description, "key": key,
                    "grain": key.as_ref().map(|k| grain_words(k)),
                    "binding": binding_words(after, t),
                    "fields": ps.iter().filter(|(n, _)| !t.inherited.contains_key(n)).map(|(n, p)| field_json("add", n, p)).collect::<Vec<_>>(),
                    "structural": true,
                });
                let rows = rows_written(None, t);
                if rows > 0 {
                    j["rows_written"] = json!(rows);
                }
                // a kind: its own fields listed, its parent's folded into one line
                if let Some(p) = &t.parent {
                    let inh: Vec<String> = t.inherited.keys().cloned().collect();
                    j["kind_of"] = json!(p);
                    j["inherited"] = json!({ "from": p, "count": inh.len(), "names": inh });
                    j["rows"] = json!(after.kind_rows_words(t));
                }
                out.push(j);
            }
            Some(b) if same(b, t) => {}
            Some(b) => out.push(entity_change(before, after, b, t)),
        }
    }
    for (old, newn) in &renamed {
        let refs = uses_of_entity(after, newn).len();
        // with whatever else changed of it
        let mut j = match (before.types.get(old), after.types.get(newn)) {
            (Some(b), Some(t)) => entity_change(before, after, b, t),
            _ => json!({ "kind": "entity", "name": newn, "label": label(newn) }),
        };
        if let Some(o) = j.as_object_mut() {
            o.shift_remove("summary");
        }
        for (k, v) in [("op", json!("rename")), ("from", json!(old)), ("sentence", json!(format!("renamed {} → {}", old, newn))), ("updated", json!(refs)), ("structural", json!(true))] {
            j[k] = v;
        }
        out.push(j);
    }
    for t in &gone {
        if renamed.contains_key(&t.name) {
            continue;
        }
        out.push(json!({ "kind": "entity", "op": "remove", "name": t.name, "label": label(&t.name), "uses": uses_of_entity(before, &t.name), "structural": true }));
    }

    // --- links, read through any entity rename so a renamed thing's links are not "new" ---
    let ren = |n: &str| renamed.get(n).cloned().unwrap_or_else(|| n.to_string());
    let before_links: BTreeMap<String, &crate::ontology::Relationship> = before.relationships.iter().map(|r| (format!("{}.{}", ren(&r.from), r.name), r)).collect();
    let after_links: BTreeMap<String, &crate::ontology::Relationship> = after.relationships.iter().map(|r| (r.qualified(), r)).collect();
    for (q, r) in &after_links {
        match before_links.get(q) {
            None => out.push(json!({ "kind": "link", "op": "add", "name": q, "label": link_label(&r.from, &r.name, &r.to), "link": r.name, "from": r.from, "to": r.to, "cardinality": r.cardinality, "description": r.description, "structural": true })),
            Some(b) => {
                let mut diffs = Vec::new();
                if ren(&b.to) != r.to {
                    diffs.push(json!({ "what": "points to", "before": b.to, "after": r.to }));
                }
                diffs.extend(diff_text("cardinality", &b.cardinality, &r.cardinality));
                diffs.extend(diff_text("description", &b.description, &r.description));
                let structural = diffs.iter().any(|d| d["what"] != "description");
                if diffs.is_empty() && !(same(&b.properties, &r.properties) && same(&b.source, &r.source)) {
                    diffs.push(json!({ "what": "its fields or rows", "before": "", "after": "changed" }));
                }
                if !diffs.is_empty() {
                    out.push(json!({ "kind": "link", "op": "change", "name": q, "label": link_label(&r.from, &r.name, &r.to), "link": r.name, "from": r.from, "to": r.to, "diffs": diffs, "structural": structural }));
                }
            }
        }
    }
    for (q, r) in &before_links {
        if !after_links.contains_key(q) {
            let uses: Vec<String> = after.constraints.values().filter(|c| c.applies_to == r.name || c.applies_to == r.qualified()).map(|c| format!("the guardrail {}", c.id)).collect();
            out.push(json!({ "kind": "link", "op": "remove", "name": r.qualified(), "label": link_label(&r.from, &r.name, &r.to), "link": r.name, "from": r.from, "to": r.to, "uses": uses, "structural": true }));
        }
    }

    // --- areas: added, renamed, described, deleted, reordered (Part 3, "Review words") ---
    let (bd, ad) = (&before.manifest.domains, &after.manifest.domains);
    let mut area_ren: HashMap<String, String> = HashMap::new();
    for (i, b) in bd.iter().enumerate() {
        if ad.iter().any(|a| a.name == b.name) {
            continue;
        }
        // gone under its name: a rename when an area new under its name sits where it was with the same entities
        if let Some(a) = ad.get(i).filter(|a| !bd.iter().any(|x| x.name == a.name) && a.types == b.types) {
            area_ren.insert(b.name.clone(), a.name.clone());
        }
    }
    // an entity whose `domain:` line only followed its area's new name hasn't moved
    out.retain(|c| {
        let only_area = c["kind"] == "entity" && c["op"] == "change" && c["fields"].as_array().map(|f| f.is_empty()).unwrap_or(false) && c["diffs"].as_array().map(|d| d.len() == 1 && d[0]["what"] == "area").unwrap_or(false);
        !(only_area && area_ren.get(c["diffs"][0]["before"].as_str().unwrap_or("")).map(|n| c["diffs"][0]["after"] == n.as_str()).unwrap_or(false))
    });
    for a in ad {
        match bd.iter().find(|b| b.name == a.name) {
            Some(b) => {
                let diffs: Vec<Json> = diff_text("description", &b.description, &a.description).into_iter().collect();
                if !diffs.is_empty() {
                    out.push(json!({ "kind": "area", "op": "change", "name": a.name, "label": a.name, "diffs": diffs, "sentence": format!("Describes the area {}.", a.name), "summary": "described differently" }));
                }
            }
            None => match area_ren.iter().find(|(_, n)| *n == &a.name) {
                Some((old, _)) => {
                    let iri = after.iri_domain(&a.name);
                    let short = iri.rsplit_once('/').map(|(_, t)| format!("…/{}", t)).unwrap_or(iri.clone());
                    out.push(json!({ "kind": "area", "op": "rename", "name": a.name, "from": old, "label": a.name, "sentence": format!("Renames the area {} to {} (its IRI becomes {}).", old, a.name, short), "summary": format!("renamed from {}", old) }));
                }
                None => out.push(json!({ "kind": "area", "op": "add", "name": a.name, "label": a.name, "description": a.description, "sentence": format!("Adds the area {}.", a.name) })),
            },
        }
    }
    for b in bd {
        if !ad.iter().any(|a| a.name == b.name) && !area_ren.contains_key(&b.name) {
            let empty = !before.types.values().any(|t| before.domain_of(&t.name).as_deref() == Some(b.name.as_str()));
            out.push(json!({ "kind": "area", "op": "remove", "name": b.name, "label": b.name, "sentence": if empty { format!("Deletes the empty area {}.", b.name) } else { format!("Deletes the area {}.", b.name) } }));
        }
    }
    let kept_b: Vec<String> = bd.iter().map(|d| area_ren.get(&d.name).cloned().unwrap_or_else(|| d.name.clone())).filter(|n| ad.iter().any(|a| &a.name == n)).collect();
    let kept_a: Vec<String> = ad.iter().map(|d| d.name.clone()).filter(|n| kept_b.contains(n)).collect();
    if kept_b != kept_a {
        out.push(json!({ "kind": "area", "op": "change", "name": "", "label": "The areas", "sentence": "Reorders the areas.", "summary": "reordered" }));
    }
    // an entity moved by an area's list only: its file is the same, its area isn't
    for t in after.types.values() {
        let Some(b) = before.types.get(&t.name) else { continue };
        let (was, now) = (before.domain_of(&b.name).unwrap_or_else(|| "Other".into()), after.domain_of(&t.name).unwrap_or_else(|| "Other".into()));
        let renamed_area = area_ren.get(&was) == Some(&now);
        if same(b, t) && was != now && !renamed_area {
            out.push(json!({ "kind": "entity", "op": "change", "name": t.name, "label": label(&t.name), "fields": [], "diffs": [{ "what": "area", "before": was, "after": now }], "sentence": format!("Moves {} from {} to {}.", t.name, was, now), "summary": format!("moves from {} to {}", was, now), "structural": false }));
        }
    }

    // --- metrics ---
    let mgone: Vec<&MetricDef> = before.metrics.values().filter(|m| !after.metrics.contains_key(&m.name)).collect();
    let mnew: Vec<&MetricDef> = after.metrics.values().filter(|m| !before.metrics.contains_key(&m.name)).collect();
    let mut mren: HashMap<String, String> = HashMap::new();
    for g in &mgone {
        let ms: Vec<&&MetricDef> = mnew.iter().filter(|n| recipe_of(n) == recipe_of(g)).collect();
        if ms.len() == 1 {
            mren.insert(g.name.clone(), ms[0].name.clone());
        }
    }
    for m in after.metrics.values() {
        match before.metrics.get(&m.name) {
            None if mren.values().any(|v| v == &m.name) => {}
            None => {
                let (sentence, as_written) = words::metric_sentence(m, after);
                let from_user = m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|s| after.sources.get(&s.connection).map(|x| learn::is_from_user(&x.kind)).unwrap_or(false));
                out.push(json!({
                    "kind": "metric", "op": "add", "name": m.name, "label": label(&m.name), "sentence": sentence, "as_written": as_written,
                    "description": m.description, "grain": m.grain.words(), "owner": m.owner, "basis": m.basis.map(|b| b.word()), "caveats": m.caveats,
                    "from": m.source.as_ref().map(|s| format!("{}.{}", s.connection, if s.tool.is_empty() { &s.table } else { &s.tool })),
                    "preview": if from_user { Json::from("Lorefile can't preview this metric: the rows stay with the agent.") } else { Json::Null },
                }));
            }
            Some(b) if same(b, m) => {}
            Some(b) => {
                let mut diffs = Vec::new();
                let recipe_changed = recipe_of(b) != recipe_of(m);
                if recipe_changed {
                    let (sb, wb) = words::metric_sentence(b, before);
                    let (sa, wa) = words::metric_sentence(m, after);
                    let (sb, sa) = if sb == sa { (wb.clone().unwrap_or(sb), wa.clone().unwrap_or(sa)) } else { (sb, sa) };
                    diffs.push(json!({ "what": "how it is counted", "before": sb, "after": sa }));
                }
                diffs.extend(diff_text("description", &b.description, &m.description));
                diffs.extend(diff_text("owner", &b.owner, &m.owner));
                diffs.extend(diff_text("grain", &b.grain.words(), &m.grain.words()));
                diffs.extend(diff_text("caveats", &b.caveats, &m.caveats));
                diffs.extend(diff_text("basis", b.basis.map(|x| x.word()).unwrap_or(""), m.basis.map(|x| x.word()).unwrap_or("")));
                diffs.extend(decided_diffs(&b.decided, &m.decided));
                let words_only = !recipe_changed;
                out.push(json!({ "kind": "metric", "op": "change", "name": m.name, "label": label(&m.name), "diffs": diffs, "recipe_changed": recipe_changed, "sentence": if words_only { Json::from("described differently") } else { Json::Null } }));
            }
        }
    }
    for (old, newn) in &mren {
        out.push(json!({ "kind": "metric", "op": "rename", "name": newn, "from": old, "label": label(newn), "sentence": format!("renamed {} → {} (same recipe)", old, newn) }));
    }
    for m in &mgone {
        if !mren.contains_key(&m.name) {
            out.push(json!({ "kind": "metric", "op": "remove", "name": m.name, "label": label(&m.name), "sentence": "Agents can no longer quote it." }));
        }
    }

    // --- rules ---
    for c in after.constraints.values() {
        let sev = c.severity.to_string();
        match before.constraints.get(&c.id) {
            None => out.push(json!({ "kind": "rule", "op": "add", "name": c.id, "label": if c.name.is_empty() { c.id.clone() } else { c.name.clone() }, "applies_to": ren(&c.applies_to), "sentence": words::rule_sentence(&c.rule), "as_written": c.rule, "severity": words::severity_word(&sev), "rationale": c.rationale })),
            Some(b) if same(b, c) => {}
            Some(b) => {
                let mut diffs = Vec::new();
                if b.rule.trim() != c.rule.trim() {
                    diffs.push(json!({ "what": "the rule", "before": words::rule_sentence(&b.rule).unwrap_or_else(|| b.rule.clone()), "after": words::rule_sentence(&c.rule).unwrap_or_else(|| c.rule.clone()) }));
                }
                if b.severity != c.severity {
                    diffs.push(json!({ "what": "what it does", "before": words::severity_word(&b.severity.to_string()), "after": words::severity_word(&sev) }));
                }
                if ren(&b.applies_to) != c.applies_to {
                    diffs.push(json!({ "what": "applies to", "before": b.applies_to, "after": c.applies_to }));
                }
                diffs.extend(diff_text("name", &b.name, &c.name));
                diffs.extend(diff_text("why", &b.rationale, &c.rationale));
                diffs.extend(diff_text("description", &b.description, &c.description));
                diffs.extend(diff_text("owner", &b.owner, &c.owner));
                diffs.extend(decided_diffs(&b.decided, &c.decided));
                if !diffs.is_empty() {
                    out.push(json!({ "kind": "rule", "op": "change", "name": c.id, "label": if c.name.is_empty() { c.id.clone() } else { c.name.clone() }, "applies_to": c.applies_to, "diffs": diffs }));
                }
            }
        }
    }
    for b in before.constraints.values() {
        if !after.constraints.contains_key(&b.id) {
            let verb = match b.severity.to_string().as_str() {
                "block" => "stopped",
                "warn" => "warned",
                _ => "told",
            };
            out.push(json!({ "kind": "rule", "op": "remove", "name": b.id, "label": if b.name.is_empty() { b.id.clone() } else { b.name.clone() }, "applies_to": b.applies_to, "sentence": format!("agents will no longer be {} by {}", verb, b.id) }));
        }
    }

    // --- words ---
    let gl = |o: &Ontology| -> BTreeMap<String, crate::schema::GlossaryTerm> { o.glossary.iter().map(|g| (g.term.to_lowercase(), g.clone())).collect() };
    let (gb, ga) = (gl(before), gl(after));
    for (k, g) in &ga {
        match gb.get(k) {
            None => {
                let facts: Vec<String> = g.decided.iter().map(decided_line).collect();
                let tail = if facts.is_empty() { String::new() } else { format!("; decided {}", facts.join("; ")) };
                out.push(json!({ "kind": "word", "op": "add", "name": g.term, "label": g.term, "means": g.means, "sentence": format!("people say \"{}\" for {}{}", g.term, words::means_words(after, &g.means), tail), "description": g.description, "decided": facts }))
            }
            Some(b) if same(b, g) => {}
            Some(b) => {
                let mut diffs = Vec::new();
                if ren(&b.means) != g.means {
                    diffs.push(json!({ "what": "what it means", "before": label(&b.means), "after": label(&g.means) }));
                }
                diffs.extend(diff_text("description", &b.description, &g.description));
                diffs.extend(decided_diffs(&b.decided, &g.decided));
                if !diffs.is_empty() {
                    out.push(json!({ "kind": "word", "op": "change", "name": g.term, "label": g.term, "diffs": diffs }));
                }
            }
        }
    }
    for (k, b) in &gb {
        if !ga.contains_key(k) {
            out.push(json!({ "kind": "word", "op": "remove", "name": b.term, "label": b.term, "sentence": format!("\"{}\" will no longer mean {}", b.term, label(&b.means)) }));
        }
    }

    // --- sources ---
    for s in after.sources.values() {
        let sentence = words::source_sentence(&s.kind, crate::sources::masked(&s.server).as_deref());
        match before.sources.get(&s.connection) {
            // a system nobody has confirmed says so on its card (0.4.14)
            None => {
                let sentence = match crate::sources::not_live(s) {
                    Some(st) => format!("{} ({}: it doesn't exist yet)", sentence, st),
                    None => sentence,
                };
                out.push(json!({ "kind": "source", "op": "add", "name": s.connection, "label": s.connection, "sentence": sentence, "description": s.description }))
            }
            Some(b) if same(b, s) => {}
            Some(b) => {
                let mut diffs = Vec::new();
                diffs.extend(diff_text("kind", &words::source_sentence(&b.kind, crate::sources::masked(&b.server).as_deref()), &sentence));
                diffs.extend(diff_text("description", &b.description, &s.description));
                // a password in either is masked on both sides, so a review never shows one
                diffs.extend(diff_text("path", &crate::sources::masked(&b.path).unwrap_or_default(), &crate::sources::masked(&s.path).unwrap_or_default()));
                diffs.extend(diff_text("server", &crate::sources::masked(&b.server).unwrap_or_default(), &crate::sources::masked(&s.server).unwrap_or_default()));
                for (what, x, y) in [("path", &b.path, &s.path), ("server", &b.server, &s.server)] {
                    if x != y && crate::sources::masked(x) == crate::sources::masked(y) {
                        diffs.push(json!({ "what": what, "before": "a password (not shown)", "after": "another password (not shown)" }));
                    }
                }
                diffs.extend(diff_text("owner", b.owner.as_deref().unwrap_or(""), s.owner.as_deref().unwrap_or("")));
                diffs.extend(diff_text("authority", b.authority.as_deref().unwrap_or(""), s.authority.as_deref().unwrap_or("")));
                diffs.extend(diff_text("sensitivity", b.sensitivity.as_deref().unwrap_or(""), s.sensitivity.as_deref().unwrap_or("")));
                diffs.extend(diff_text("retention", b.retention.as_deref().unwrap_or(""), s.retention.as_deref().unwrap_or("")));
                diffs.extend(diff_text("status", crate::sources::not_live(b).as_deref().unwrap_or("live"), crate::sources::not_live(s).as_deref().unwrap_or("live")));
                if !same(&b.config, &s.config) {
                    // a value that could be a secret is never shown, not even in a review
                    let shown = |x: &crate::schema::SourceDef| serde_json::to_string(&crate::sources::safe_config(x)).unwrap_or_default();
                    diffs.push(json!({ "what": "settings", "before": shown(b), "after": shown(s) }));
                }
                let graded: Vec<String> = before
                    .types
                    .values()
                    .filter(|t| t.source.as_ref().map(|x| x.connection == s.connection).unwrap_or(false))
                    .map(|t| format!("the rows of {}", t.name))
                    .chain(before.metrics.values().filter(|m| m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|x| x.connection == s.connection)).map(|m| format!("the metric {}", m.name)))
                    .collect();
                out.push(json!({ "kind": "source", "op": "change", "name": s.connection, "label": s.connection, "diffs": diffs, "depends": graded }));
            }
        }
    }
    for b in before.sources.values() {
        if !after.sources.contains_key(&b.connection) {
            let bound: Vec<String> = before
                .types
                .values()
                .filter(|t| t.source.as_ref().map(|x| x.connection == b.connection).unwrap_or(false))
                .map(|t| format!("the rows of {}", t.name))
                .chain(before.metrics.values().filter(|m| m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|x| x.connection == b.connection)).map(|m| format!("the metric {}", m.name)))
                .collect();
            out.push(json!({ "kind": "source", "op": "remove", "name": b.connection, "label": b.connection, "uses": bound }));
        }
    }

    // --- functions and actions: a name and a sentence ---
    for f in after.functions.values() {
        match before.functions.get(&f.name) {
            None => out.push(json!({ "kind": "function", "op": "add", "name": f.name, "label": label(&f.name), "sentence": f.description })),
            Some(b) if same(b, f) => {}
            Some(b) => {
                let mut diffs: Vec<Json> = diff_text("description", &b.description, &f.description).into_iter().chain(diff_text("owner", &b.owner, &f.owner)).collect();
                let mut rest_b = b.clone();
                rest_b.description = f.description.clone();
                rest_b.owner = f.owner.clone();
                if !same(&rest_b, f) || diffs.is_empty() {
                    diffs.push(json!({ "what": "how it runs, its inputs or outputs", "before": "", "after": "changed" }));
                }
                out.push(json!({ "kind": "function", "op": "change", "name": f.name, "label": label(&f.name), "diffs": diffs }))
            }
        }
    }
    for b in before.functions.values() {
        if !after.functions.contains_key(&b.name) {
            out.push(json!({ "kind": "function", "op": "remove", "name": b.name, "label": label(&b.name), "uses": Vec::<String>::new() }));
        }
    }
    for a in after.actions.values() {
        match before.actions.get(&a.name) {
            None => out.push(json!({ "kind": "action", "op": "add", "name": a.name, "label": label(&a.name), "sentence": a.description })),
            Some(b) if same(b, a) => {}
            Some(b) => out.push(json!({ "kind": "action", "op": "change", "name": a.name, "label": label(&a.name), "diffs": diff_text("description", &b.description, &a.description).map(|d| vec![d]).unwrap_or_else(|| vec![json!({ "what": "its inputs, checks or effects", "before": "", "after": "changed" })]) })),
        }
    }
    for b in before.actions.values() {
        if !after.actions.contains_key(&b.name) {
            let uses: Vec<String> = after.constraints.values().filter(|c| c.applies_to == b.name).map(|c| format!("the guardrail {}", c.id)).collect();
            out.push(json!({ "kind": "action", "op": "remove", "name": b.name, "label": label(&b.name), "uses": uses }));
        }
    }
    out
}

/// "one row per line (key line_id)"; a key that does not name its grain: "one row per code (the key)".
fn grain_words(key: &str) -> String {
    match words::rows_noun(Some(key)).as_str() {
        "rows" => format!("one row per {} (the key)", key),
        noun => format!("one row per {} (key {})", noun.trim_end_matches('s'), key),
    }
}

/// "Customer holds Voucher": a link by its name.
fn link_label(from: &str, name: &str, to: &str) -> String {
    format!("{} {} {}", label(from), name.replace('_', " "), label(to))
}

fn entity_change(before: &Ontology, after: &Ontology, b: &TypeDef, t: &TypeDef) -> Json {
    let (pb, pa) = (props(b), props(t));
    let bmap: HashMap<&str, &Property> = pb.iter().map(|(n, p)| (n.as_str(), p)).collect();
    let amap: HashMap<&str, &Property> = pa.iter().map(|(n, p)| (n.as_str(), p)).collect();
    let mut fields = Vec::new();
    let mut structural = false;
    let added: Vec<&(String, Property)> = pa.iter().filter(|(n, _)| !bmap.contains_key(n.as_str())).collect();
    let removed: Vec<&(String, Property)> = pb.iter().filter(|(n, _)| !amap.contains_key(n.as_str())).collect();
    // a column removed and one added with the same type and description: likely a rename
    let mut paired: HashMap<String, String> = HashMap::new();
    for (rn, rp) in &removed {
        let cands: Vec<&&(String, Property)> = added.iter().filter(|(_, ap)| ap.kind == rp.kind && ap.unit == rp.unit && ap.description.trim() == rp.description.trim() && !rp.description.trim().is_empty()).collect();
        if cands.len() == 1 && !paired.values().any(|v| v == &cands[0].0) {
            paired.insert(rn.clone(), cands[0].0.clone());
        }
    }
    for (n, p) in &pa {
        match bmap.get(n.as_str()) {
            None if paired.values().any(|v| v == n) => {}
            None => {
                structural = true;
                fields.push(field_json("add", n, p));
            }
            Some(o) if same(*o, p) => {}
            Some(o) => {
                let mut diffs = Vec::new();
                diffs.extend(diff_text("type", &words::type_word(o), &words::type_word(p)));
                diffs.extend(diff_text("description", &o.description, &p.description));
                if o.key != p.key {
                    diffs.push(json!({ "what": "key", "before": if o.key { "the key" } else { "not the key" }, "after": if p.key { "the key" } else { "not the key" } }));
                }
                if o.required != p.required {
                    diffs.push(json!({ "what": "required", "before": o.required.to_string(), "after": p.required.to_string() }));
                }
                if diffs.iter().any(|d| d["what"] == "type" || d["what"] == "key") {
                    structural = true;
                }
                fields.push(json!({ "op": "change", "name": n, "type": words::type_word(p), "description": p.description, "diffs": diffs }));
            }
        }
    }
    for (from, to) in &paired {
        structural = true;
        let p = amap.get(to.as_str()).copied().cloned().unwrap_or_default();
        fields.push(json!({ "op": "rename", "name": to, "from": from, "type": words::type_word(&p), "description": p.description, "sentence": format!("looks like a rename of {} → {}", from, to) }));
    }
    for (n, p) in &removed {
        if paired.contains_key(n) {
            continue;
        }
        structural = true;
        let mut f = field_json("remove", n, p);
        f["uses"] = json!(uses_of_column(after, &t.name, n).into_iter().chain(uses_of_column(before, &b.name, n)).fold(Vec::<String>::new(), |mut acc, u| {
            if !acc.contains(&u) {
                acc.push(u);
            }
            acc
        }));
        fields.push(f);
    }
    let mut diffs = Vec::new();
    diffs.extend(diff_text("description", &b.description, &t.description));
    let (bb, ba) = (binding_words(before, b).unwrap_or_else(|| "no rows bound".into()), binding_words(after, t).unwrap_or_else(|| "no rows bound".into()));
    if !same(&b.source, &t.source) {
        structural = true;
        if bb != ba {
            diffs.push(json!({ "what": "where rows come from", "before": bb, "after": ba }));
        } else {
            diffs.push(json!({ "what": "how columns map to the rows", "before": "", "after": "changed" }));
        }
    }
    diffs.extend(diff_text("area", before.domain_of(&b.name).as_deref().unwrap_or("Other"), after.domain_of(&t.name).as_deref().unwrap_or("Other")));
    diffs.extend(diff_text("owner", &b.owner, &t.owner));
    diffs.extend(decided_diffs(&b.decided, &t.decided));
    // a kind: "is now a kind of Sale", "now picks Sale's rows where kind is promo"
    let mut kind_said: Vec<String> = Vec::new();
    if b.parent != t.parent {
        structural = true;
        let s = match (&b.parent, &t.parent) {
            (None, Some(p)) => format!("{} is now a kind of {}", label(&t.name), p),
            (Some(p), None) => format!("{} is no longer a kind of {}", label(&t.name), p),
            (Some(a), Some(p)) => format!("{} is now a kind of {} (was {})", label(&t.name), p, a),
            _ => String::new(),
        };
        diffs.push(json!({ "what": "a kind of", "before": b.parent.clone().unwrap_or_default(), "after": t.parent.clone().unwrap_or_default() }));
        kind_said.push(s);
    }
    if b.where_all != t.where_all {
        structural = true;
        let base = t.rows_of.clone().or(t.parent.clone()).unwrap_or_default();
        kind_said.push(if t.where_all.is_empty() { format!("{} no longer picks {}'s rows", label(&t.name), base) } else { format!("{} now picks {}'s rows where {}", label(&t.name), base, crate::ontology::Ontology::where_words(&t.where_all)) });
    }
    // fields that a kind now gets from its parent are not removals
    let now_from: Vec<String> = fields.iter().filter(|f| f["op"] == "remove" && t.inherited.contains_key(f["name"].as_str().unwrap_or(""))).filter_map(|f| f["name"].as_str().map(|x| x.to_string())).collect();
    fields.retain(|f| !(f["op"] == "remove" && now_from.iter().any(|n| f["name"] == n.as_str())));
    let added_n = fields.iter().filter(|f| f["op"] == "add").count();
    let removed_n = fields.iter().filter(|f| f["op"] == "remove").count();
    let changed_n = fields.iter().filter(|f| f["op"] == "change" || f["op"] == "rename").count();
    let mut said = Vec::new();
    if added_n > 0 {
        said.push(format!("{} added", plural(added_n, "field")));
    }
    if changed_n > 0 {
        said.push(format!("{} changed", plural(changed_n, "field")));
    }
    if removed_n > 0 {
        said.push(format!("{} removed", plural(removed_n, "field")));
    }
    if diffs.iter().any(|d| d["what"] == "description") {
        said.push("described differently".into());
    }
    if diffs.iter().any(|d| d["what"] == "where rows come from" || d["what"] == "how columns map to the rows") {
        said.push("rows bound differently".into());
    }
    if let Some(d) = diffs.iter().find(|d| d["what"] == "area") {
        said.push(format!("moves from {} to {}", d["before"].as_str().unwrap_or(""), d["after"].as_str().unwrap_or("")));
    }
    // rows written into it (`instances:`): data inside this change, named beside it, never counted as changes (0.4.14)
    let rows = rows_written(Some(b), t);
    let rows_say = rows_words(Some(b), t);
    if rows > 0 {
        said.push(rows_say.clone());
    }
    if said.is_empty() && fields.is_empty() && diffs.is_empty() {
        said.push(UNLISTED.into());
    }
    let mut j = json!({ "kind": "entity", "op": "change", "name": t.name, "label": label(&t.name), "fields": fields, "diffs": diffs, "summary": said.join(", "), "structural": structural });
    if rows > 0 {
        j["rows_written"] = json!(rows);
        j["rows_say"] = json!(rows_say);
    }
    if !kind_said.is_empty() {
        j["sentence"] = json!(kind_said.join("; "));
        j["summary"] = json!(format!("{}{}", kind_said.join("; "), if said.is_empty() { String::new() } else { format!("; {}", said.join(", ")) }));
    }
    j
}

/// How many of an entity's inline rows (`instances:`) are new, changed or gone between two versions of it, each
/// row known by its key fields' values (by its place when it has no key). What Needs you and the review call
/// "rows": data written inside an entity, said beside it and never counted as a change of its own (0.4.14).
pub fn rows_written(before: Option<&TypeDef>, after: &TypeDef) -> usize {
    rows_differ(before, after).iter().sum()
}

/// The same in words: "1 row added, 2 rows changed, 1 row taken out". A row written over another reads as one that was there
/// (0.4.38 reviews: it read as a new one).
fn rows_words(before: Option<&TypeDef>, after: &TypeDef) -> String {
    let n = rows_differ(before, after);
    ["added", "changed", "taken out"].iter().zip(n).filter(|(_, n)| *n > 0).map(|(w, n)| format!("{} {}", plural(n, "row"), w)).collect::<Vec<_>>().join(", ")
}

/// How many rows are new, changed and gone.
fn rows_differ(before: Option<&TypeDef>, after: &TypeDef) -> [usize; 3] {
    let keys = after.key_properties();
    let named = |rows: &[indexmap::IndexMap<String, serde_yaml::Value>]| -> HashMap<String, String> {
        rows.iter()
            .enumerate()
            .map(|(i, r)| {
                let k = if keys.is_empty() { format!("#{}", i) } else { keys.iter().map(|k| r.get(k).map(|v| serde_yaml::to_string(v).unwrap_or_default().trim().to_string()).unwrap_or_default()).collect::<Vec<_>>().join("|") };
                (k, serde_json::to_string(&serde_json::to_value(r).unwrap_or(Json::Null)).unwrap_or_default())
            })
            .collect()
    };
    let a = named(&after.instances);
    let b = before.map(|b| named(&b.instances)).unwrap_or_default();
    let new = a.keys().filter(|k| !b.contains_key(*k)).count();
    [new, a.iter().filter(|(k, v)| b.get(*k).is_some_and(|x| x != *v)).count(), b.keys().filter(|k| !a.contains_key(*k)).count()]
}

/// The counts a card shows (0.4.14): how many of each kind of thing a suggestion adds, changes or removes, in the
/// review's own words and order, and the rows it writes into entities. The one counting rule: a change is one
/// thing the review lists; rows are data inside an entity's change, named beside the counts, never in them.
pub fn tally(changes: &[Json]) -> Json {
    let order = ["private", "space", "policy", "people", "area", "rule", "action", "entity", "field_set", "metric", "source", "link", "word", "function"];
    let mut kinds: Vec<Json> = Vec::new();
    for k in order {
        let n = changes.iter().filter(|c| c["kind"] == k).count();
        if n > 0 {
            kinds.push(json!({ "kind": k, "n": n, "words": kind_noun(k, n) }));
        }
    }
    let others = changes.iter().filter(|c| !order.contains(&c["kind"].as_str().unwrap_or(""))).count();
    if others > 0 {
        kinds.push(json!({ "kind": "other", "n": others, "words": plural(others, "other change") }));
    }
    let rows: usize = changes.iter().filter_map(|c| c["rows_written"].as_u64()).sum::<u64>() as usize;
    // how many take something away, for the card's "removes" mark (0.4.16)
    let removes = changes.iter().filter(|c| c["op"] == "remove").count();
    json!({ "changes": changes.len(), "kinds": kinds, "rows": rows, "removes": removes })
}

/// What an entity's change says when none of what `entity_change` compares differs.
const UNLISTED: &str = "changed in ways this screen does not list (see the files)";

/// "1 change", "1,977 changes".
pub fn plural(n: usize, word: &str) -> String {
    format!("{} {}{}", crate::ontology::grouped(n), word, if n == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------------------
// The counts line and the headline
// ---------------------------------------------------------------------------

fn kind_noun(kind: &str, n: usize) -> String {
    let (one, many) = match kind {
        "entity" => ("entity", "entities"),
        "metric" => ("metric", "metrics"),
        "source" => ("source", "sources"),
        "word" => ("also-called word", "also-called words"),
        "rule" => ("guardrail", "guardrails"),
        "link" => ("link", "links"),
        "function" => ("function", "functions"),
        "action" => ("action", "actions"),
        "area" => ("area", "areas"),
        "field_set" => ("field set", "field sets"),
        _ => ("change", "changes"),
    };
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// "1 entity (Promo sale, 14 fields)", grouped by kind, for adds, changes and removes.
pub fn counts(changes: &[Json]) -> Json {
    let order = ["private", "space", "policy", "people", "area", "rule", "action", "entity", "field_set", "metric", "source", "link", "word", "function"];
    let mut adds = Vec::new();
    let mut changed = Vec::new();
    let mut removes = Vec::new();
    for k in order {
        let of = |op: &str| changes.iter().filter(|c| c["kind"] == k && (c["op"] == op || (op == "change" && c["op"] == "rename"))).collect::<Vec<_>>();
        let a = of("add");
        if !a.is_empty() {
            let names: Vec<String> = a
                .iter()
                .take(3)
                .map(|c| {
                    let l = c["label"].as_str().unwrap_or("").to_string();
                    match c["fields"].as_array() {
                        Some(f) if k == "entity" => format!("{}, {}", l, plural(f.len(), "field")),
                        _ => l,
                    }
                })
                .collect();
            adds.push(if k == "source" { kind_noun(k, a.len()) } else { format!("{} ({}{})", kind_noun(k, a.len()), names.join("; "), if a.len() > 3 { "; …" } else { "" }) });
        }
        for c in of("change") {
            let l = c["label"].as_str().unwrap_or("");
            let s = c["summary"].as_str().or_else(|| c["sentence"].as_str()).unwrap_or("changed");
            changed.push(format!("{}: {}", l, s));
        }
        let r = of("remove");
        if !r.is_empty() {
            removes.push(format!("{} ({})", kind_noun(k, r.len()), r.iter().take(3).map(|c| c["label"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("; ")));
        }
    }
    json!({ "adds": adds, "changes": changed, "removes": removes })
}

/// `agent via MCP (connection "ChatGPT", approved 27 Nov)` → "ChatGPT"; any other agent → "An agent".
pub fn agent_name(via: &str) -> String {
    if let Some(rest) = via.split("connection \"").nth(1) {
        if let Some(name) = rest.split('"').next() {
            if !name.trim().is_empty() {
                return theirs(name.trim(), via);
            }
        }
    }
    // an app that runs Lorefile and connects AI apps itself names the connection in its sign-in label (0.4.16)
    if let Some(app) = host_app(via) {
        return app;
    }
    "An agent".into()
}

/// The AI app an app that runs Lorefile inside it connected, from the label its sign-in gives
/// (`ServeOptions::identify`): `agent via MCP (host "sam-via-chatgpt") as sam at globex.com` → "ChatGPT". The label
/// is the host's own words, never the agent's (its letters are a-z, 0-9, `-`, `_` and `.`), written
/// `<who>-via-<app>`; the app's name is read back from the part after the last `-via-`, when it is an AI app Lorefile
/// knows by name (a best effort: the app writes the label). `None` for any other label, or any other word.
pub fn host_app(via: &str) -> Option<String> {
    let label = crate::mcp::split_via(via.trim()).0;
    let name = label.strip_prefix(&format!("{} (host \"", crate::mcp::VIA))?.split('"').next()?;
    let app = name.rsplit_once("-via-")?.1.trim_matches(['-', '_', '.']);
    if app.is_empty() || matches!(app, "an-ai-app" | "agent-token" | "a-token") {
        return None;
    }
    // only an AI app this list knows: any other word could be a person's name ("x-via-vinay" must never title a
    // suggestion "Vinay suggests …"), or not an app at all ("okta-via-sso"), so it reads as before
    let known = [("chatgpt", "ChatGPT"), ("claude", "Claude"), ("claude-ai", "Claude"), ("claude-code", "Claude Code"), ("claude-desktop", "Claude Desktop"), ("cursor", "Cursor"), ("codex", "Codex"), ("gemini", "Gemini"), ("copilot", "Copilot"), ("github-copilot", "GitHub Copilot"), ("windsurf", "Windsurf"), ("perplexity", "Perplexity")];
    known.iter().find(|(k, _)| *k == app).map(|(_, n)| n.to_string())
}

/// Who made a save or a suggestion, in one set of words everywhere (0.4.21): the Publish screen and its commit
/// message, History, Needs you, a review and the chat cards. "ChatGPT for Priya Shah", "Claude for Sam Lee", "Claude
/// Code", "An AI app for Priya Shah" (an app's label Lorefile doesn't know), "Priya Shah" (a person on the page).
/// The AI app's name is `host_app`'s or the connection's or token's; the person is the label's "for …"
/// (`person_behind`) or, for an app's own sign-in, the caller after " as ", tied to a person People names when one
/// full name in `names` spells it (`people::signin_person`), else as the sign-in gives it.
pub fn who_for(via: &str, names: &[String]) -> String {
    who_for_unsure(via, names).0
}

/// `who_for`, and the sign-in name it could not tie to a person, for "Which person is this?" on the page.
pub fn who_for_unsure(via: &str, names: &[String]) -> (String, Option<String>) {
    if !big::is_agent(via) {
        return (crate::trust::who_said(via), None);
    }
    let (label, bound) = crate::mcp::split_via(via.trim());
    let host = label.starts_with(&format!("{} (host \"", crate::mcp::VIA));
    let app = if let Some(a) = host_app(label) {
        a
    } else if host && bound.is_some() {
        "An AI app".to_string()
    } else if let Some(name) = label.split("connection \"").nth(1).and_then(|r| r.split('"').next()).map(str::trim).filter(|n| !n.is_empty()) {
        name.to_string()
    } else if let Some(name) = label.strip_prefix(&format!("{} (token \"", crate::mcp::VIA)).and_then(|r| r.split('"').next()).map(str::trim).filter(|n| !n.is_empty()) {
        name.to_string()
    } else {
        // `agent via MCP (Claude Code)` → "Claude Code"; nobody's, so said alone
        return (agent_label(via), None);
    };
    let (person, unsure) = match whose(label) {
        Some(Some(n)) => (Some(n), None),
        Some(None) => (None, None),
        None => match bound.filter(|_| host).map(str::trim).filter(|b| !b.is_empty()) {
            Some(b) => match crate::people::signin_person(names, b) {
                Some(p) => (Some(p), None),
                None => (Some(b.to_string()), crate::people::signin_local(b).map(|_| b.to_string())),
            },
            None => (None, None),
        },
    };
    (match person {
        Some(p) => format!("{} for {}", app, p),
        None => app,
    }, unsure)
}

/// `who_for`'s words said where People wasn't at hand ("ChatGPT for priyashah at harborpine.example"), with the
/// sign-in tied to the person People names, where one full name in `names` spells it: "ChatGPT for Priya Shah".
pub fn tie_who(words: &str, names: &[String]) -> String {
    match words.rsplit_once(" for ") {
        Some((app, signin)) => match crate::people::signin_person(names, signin) {
            Some(p) => format!("{} for {}", app, p),
            None => words.to_string(),
        },
        None => words.to_string(),
    }
}

/// Every app sign-in an answer's `who` words end with ("ChatGPT for priyashah at harborpine.example"), added to
/// `names`: what `people::signin_person` reads to see two sign-ins that spell one person, which it ties to nobody
/// (0.4.21 review). The sign-ins of the saves and commits being named are seldom in People's own list.
pub fn add_signins(j: &Json, names: &mut Vec<String>) {
    match j {
        Json::Object(o) => {
            for (k, v) in o {
                match (k.as_str(), v.as_str()) {
                    ("who", Some(w)) => add_signin(w, names),
                    _ => add_signins(v, names),
                }
            }
        }
        Json::Array(a) => a.iter().for_each(|v| add_signins(v, names)),
        _ => {}
    }
}

/// The sign-in one `who` string ends with, added to `names` once.
pub fn add_signin(words: &str, names: &mut Vec<String>) {
    if let Some((_, signin)) = words.rsplit_once(" for ") {
        let signin = signin.trim();
        if crate::people::signin_local(signin).is_some() && !names.iter().any(|n| n == signin) {
            names.push(signin.to_string());
        }
    }
}

/// `tie_who` on every `who` in an answer (History's commits and lanes).
pub fn tie_all(j: &mut Json, names: &[String]) {
    match j {
        Json::Object(o) => {
            for (k, v) in o.iter_mut() {
                if k == "who" {
                    if let Some(w) = v.as_str() {
                        *v = Json::String(tie_who(w, names));
                    }
                } else {
                    tie_all(v, names);
                }
            }
        }
        Json::Array(a) => a.iter_mut().for_each(|v| tie_all(v, names)),
        _ => {}
    }
}

/// Who sent a suggestion and how it reached Lorefile, as a card says it under its title (0.4.16): the AI app's name
/// ("ChatGPT", "Claude, for Sam", "Claude Code") and the way, "an AI connection" (an OAuth connection, or one an app
/// that runs Lorefile made), "an AI app" (a named token), or nothing more (an agent on this computer, a person).
pub fn sender(via: &str) -> Json {
    let is_agent = big::is_agent(via);
    let label = crate::mcp::split_via(via.trim()).0;
    // in the words every screen uses (0.4.21): "ChatGPT for Priya Shah"
    let name = who_for(via, &[]);
    let how = if !is_agent {
        ""
    } else if label.contains("(connection \"") || host_app(via).is_some() {
        "an AI connection"
    } else if label.starts_with(&format!("{} (token \"", crate::mcp::VIA)) {
        "an AI app"
    } else {
        ""
    };
    json!({ "name": name, "how": how })
}

/// The person an author stands for (#108): whose AI app it is (`agent via MCP (token "Claude", made
/// 5 Dec, for Sam)`, `agent via API (for Sam)`), or the person themselves (`Sam via page`). Only the
/// words the server wrote count: an app's own name sits inside the quote marks, which it can't hold.
pub fn person_behind(via: &str) -> Option<String> {
    let label = crate::mcp::split_via(via.trim()).0;
    if !big::is_agent(label) {
        return Some(crate::trust::who_said(label)).filter(|n| n != "a person");
    }
    whose(label)?
}

/// Whose AI app an agent's label says it is: `None` when it says nobody's, `Some(None)` when it says
/// somebody's and the name can't be read. Cut where the server put its words: after the app's closing
/// quote mark at the first `, for `, which nothing before the name holds (a date), and which no name
/// holds (no comma). Never at a "for" further on: that may be the name's own (Nikifor Petrov).
fn whose(label: &str) -> Option<Option<String>> {
    let own = |form: &str| label.starts_with(&format!("{} ({} \"", crate::mcp::VIA, form));
    let name = if own("token") || own("connection") { label.rsplit('"').next()?.split_once(", for")?.1 } else { label.strip_prefix(API_FOR)? };
    Some(name.strip_prefix(' ').and_then(|n| n.strip_suffix(')')).map(str::trim).filter(|n| crate::trust::who_said(&crate::trust::by_words(Some(n), "page")) == *n).map(str::to_string))
}

/// What the page's own tool runner says for a person, up to the space before the name.
const API_FOR: &str = "agent via API (for";

/// Who answers for a suggestion when a review is required (#108).
#[cfg_attr(not(feature = "serve"), allow(dead_code))] // the server's question
pub enum Behind {
    /// A person, by name: their own, or their AI app's.
    Person(String),
    /// Whoever an app's own sign-in named (`ServeOptions::identify`): a person of the team, or the app's agent.
    Verified(String),
    /// The label says it is somebody's, and the name can't be read.
    Unread,
    Nobody,
}

#[cfg_attr(not(feature = "serve"), allow(dead_code))] // the server's question
pub fn behind(via: &str) -> Behind {
    let (label, bound) = crate::mcp::split_via(via.trim());
    match (whose(label).filter(|_| big::is_agent(label)), bound) {
        (Some(Some(n)), _) => Behind::Person(n),
        (Some(None), _) => Behind::Unread,
        (None, Some(n)) if label.starts_with(&format!("{} (host \"", crate::mcp::VIA)) => Behind::Verified(n.to_string()),
        _ => person_behind(via).map(Behind::Person).unwrap_or(Behind::Nobody),
    }
}

/// Who a review is from: the person whose draft it is (#108), a person's AI app and whose it is
/// ("Claude, for Sam"), else as `agent_name` says.
fn from_whom(p: &Proposal) -> String {
    // a person's own draft or import (`lorefile import --by Priya`) is theirs, never "an agent"'s (0.4.16)
    if p.kind == crate::asks::DRAFT || !big::is_agent(&p.via) {
        let who = crate::trust::who_said(&p.via);
        let mut c = who.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    } else if big::is_agent(&p.via) && person_behind(&p.via).is_some() {
        agent_label(&p.via)
    } else {
        agent_name(&p.via)
    }
}

/// "Claude", and whose it is: "Claude, for Sam".
fn theirs(app: &str, via: &str) -> String {
    format!("{}{}", app, crate::mcp::for_words(person_behind(via).as_deref()))
}

/// `agent_name`, plus the name an agent on the login token gave when it connected:
/// `agent via MCP (Claude Code)` → "Claude Code", the Rust library's `agent via library
/// (shop-assistant)` → "shop-assistant", a named token's `agent via MCP (token "nightly",
/// made 5 Dec)` → "nightly" (#43), and a host's sign-in, `agent via MCP (host "acme-sign-in")` →
/// "acme-sign-in" (#73). For History, where agents are told apart.
pub fn agent_label(via: &str) -> String {
    // the caller a person bound (" as Assistant", #68) is not who the agent is
    let via = crate::mcp::split_via(via).0;
    // an app that runs Lorefile named the AI app it connected (0.4.16)
    if let Some(app) = host_app(via) {
        return app;
    }
    // only that exact start: a library caller's name is never read as a token's, nor a host's
    for form in ["token", "host"] {
        if let Some(rest) = via.strip_prefix(&format!("{} ({} \"", crate::mcp::VIA, form)) {
            if let Some(name) = rest.split('"').next().filter(|n| !n.trim().is_empty()) {
                return theirs(name.trim(), via);
            }
        }
    }
    let named = agent_name(via);
    if named != "An agent" {
        return named;
    }
    match via.strip_prefix(crate::mcp::VIA).or_else(|| via.strip_prefix(crate::mcp::LIBRARY_VIA)).map(str::trim).and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')')) {
        Some(n) if !n.trim().is_empty() && !n.contains('"') => n.trim().to_string(),
        _ => named,
    }
}

/// How it came: "asked in a chat with ChatGPT", "from an agent on this machine".
fn how_words(via: &str) -> String {
    let who = agent_name(via);
    if who != "An agent" {
        format!("asked in a chat with {}", who)
    } else if via.contains("via API") {
        "from the page's own tool runner".into()
    } else if via.ends_with(" via page") {
        // a template picked on an empty space's home (experimental): a person's suggestion, not an agent's
        "suggested on the page".into()
    } else {
        "from an agent over MCP".into()
    }
}

/// Who wants what, from the comparison.
/// A change to the space's policy itself (preview `origin-policy@1`), as the review card's note
/// says it: one Accept changes what every later Accept needs (0.4.4 review, blocker 1). `None`
/// when `policy:` is the same. The single-file card and a bundle's card both say it.
pub fn policy_note(before: &Ontology, after: &Ontology) -> Option<String> {
    let (b, a) = (&before.manifest.policy, &after.manifest.policy);
    if b == a {
        return None;
    }
    Some(match (b.len(), a.len()) {
        (_, 0) => "This takes the space's policy out: no change will need more than one person, or be kept from Accept.".to_string(),
        (0, n) => format!("This adds a policy to the space ({} entr{}): which changes need more than one person, or may not land by Accept.", n, if n == 1 { "y" } else { "ies" }),
        _ => "This changes the space's policy: which changes need more than one person, or may not land by Accept.".to_string(),
    })
}

/// The headline of a proposal that changes the space's policy, for its card, a bundle's card and
/// the commit Accept makes: what it does to the policy comes first, since that is what one Accept
/// changes most ("An agent wants to remove an entry from the space's policy"). `None` when
/// `policy:` is the same (re-check of 0.4.4 lane D, 2 and 3).
pub fn policy_headline(p: &Proposal, before: &Ontology, after: &Ontology, changes: &[Json]) -> Option<String> {
    let (b, a) = (before.manifest.policy.len(), after.manifest.policy.len());
    if before.manifest.policy == after.manifest.policy {
        return None;
    }
    let mut who = from_whom(p);
    if who.contains(", for ") {
        who.push(',');
    }
    let wants = if who == "An agent" { "An agent wants".to_string() } else { format!("{} wants", who) };
    let entries = |n: usize| if n == 1 { "an entry".to_string() } else { format!("{} entries", n) };
    let what = match (b, a) {
        (_, 0) => "to take out the space's policy".to_string(),
        (0, _) => "to add a policy to the space".to_string(),
        (b, a) if a < b => format!("to remove {} from the space's policy", entries(b - a)),
        (b, a) if a > b => format!("to add {} to the space's policy", entries(a - b)),
        _ => "to change the space's policy".to_string(),
    };
    let others = changes.iter().filter(|c| c["kind"] != "policy").count();
    Some(if others == 0 { format!("{} {}", wants, what) } else { format!("{} {}, with {}", wants, what, plural(others, "other change")) })
}

pub fn headline(p: &Proposal, changes: &[Json]) -> String {
    // a promote (#75) says where it came from and who it waits for: "Promote from sam: the word
    // "qualified lead", in place of acme-sales's own (for: Sales lead)"
    if p.promote.is_some() && !p.summary.trim().is_empty() {
        let mut c = p.summary.trim().chars();
        return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    }
    let mut who = from_whom(p);
    if who.contains(", for ") {
        who.push(',');
    }
    let suggests = if who == "An agent" { "An agent suggests".to_string() } else { format!("{} suggests", who) };
    let wants = if who == "An agent" { "An agent wants".to_string() } else { format!("{} wants", who) };
    if let Some(l) = &p.learned {
        if changes.iter().any(|c| c["kind"] == "entity" && c["op"] == "add") {
            return format!("{} Lorefile to remember a file", wants);
        }
        if changes.iter().any(|c| c["kind"] == "entity" && c["name"] == l.entity.as_str()) {
            return format!("{} to update {}", wants, label(&l.entity));
        }
        if changes.iter().any(|c| c["kind"] == "metric" && c["op"] == "add") {
            return format!("{} to say which number counts in {}", wants, if l.file_name.is_empty() { "a file".to_string() } else { l.file_name.clone() });
        }
    }
    if changes.is_empty() {
        return format!("{} a change that changes nothing in meaning", suggests);
    }
    // a rename is what the suggestion does, and says how many other changes come with it (its links and words
    // follow it, and anything else it holds is counted, never hidden)
    if let Some(r) = changes.iter().find(|c| c["op"] == "rename") {
        let others = changes.len() - 1;
        let with = if others == 0 { String::new() } else { format!(", with {}", plural(others, "other change")) };
        return format!("{} to rename {} to {}{}", wants, r["from"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""), with);
    }
    // one rule for every suggestion of several changes, a bundle or an import as much as a patch (0.4.16): who, how
    // many, how many of them take something away, and the first things it is about. Never the first removal as if
    // it were all of it, and never a removal left out of the title, which History keeps
    if changes.len() > 1 {
        let (labels, more) = named(changes);
        let removes = changes.iter().filter(|c| c["op"] == "remove").count();
        let including = if removes == 0 { String::new() } else { format!(", including {}", plural(removes, "removal")) };
        return format!("{} {}{}: {}{}", suggests, plural(changes.len(), "change"), including, labels.join(", "), if more > 0 { ", …" } else { "" });
    }
    if let Some(r) = changes.iter().find(|c| c["op"] == "remove") {
        return format!("{} to remove {}", wants, r["label"].as_str().unwrap_or("something"));
    }
    if changes.len() == 1 {
        let c = &changes[0];
        let l = c["label"].as_str().unwrap_or("");
        return match (c["kind"].as_str().unwrap_or(""), c["op"].as_str().unwrap_or("")) {
            ("private", _) => format!("{} to make {} readable by AI apps: it is no longer private", wants, l),
            ("space", _) => format!("{} to change the space itself: {}", wants, c["summary"].as_str().unwrap_or("").trim_end_matches(" changed")),
            ("rule", "add") => format!("{} a new guardrail for {}", suggests, label(c["applies_to"].as_str().unwrap_or(""))),
            ("rule", _) => format!("{} to change the guardrail {}", wants, l),
            ("metric", "add") => format!("{} a new metric: {}", suggests, l),
            ("metric", _) if c["recipe_changed"] == true => format!("{} to change how {} is counted", wants, l),
            ("metric", _) if c["words_only"] == true => format!("{} to describe {} differently", wants, l),
            ("metric", _) => format!("{} to change the metric {}", wants, l),
            ("entity", "add") => format!("{} a new entity: {}", suggests, l),
            ("entity", _) => format!("{} to change {}", wants, l),
            ("word", "add") => format!("{} an also-called word: \"{}\"", suggests, l),
            ("word", _) => format!("{} to change what \"{}\" means", wants, l),
            ("source", "add") => format!("{} a new source: {}", suggests, l),
            ("source", _) => format!("{} to change the source {}", wants, l),
            ("link", "add") => format!("{} a link: {}", suggests, l),
            ("link", _) => format!("{} to change the link {}", wants, l),
            ("function", "add") => format!("{} a new function: {}", suggests, l),
            ("function", _) => format!("{} a change to the function {}", suggests, l),
            ("field_set", "add") => format!("{} a new field set: {}", suggests, l),
            ("field_set", _) => format!("{} to change the field set {}", wants, l),
            ("people", _) => format!("{} to change the list of people", wants),
            ("action", "add") => format!("{} a new action: {}", suggests, l),
            ("action", _) => format!("{} a change to the action {}", suggests, l),
            _ => format!("{} a change", suggests),
        };
    }
    let (labels, more) = named(changes);
    format!("{} {}: {}{}", suggests, plural(changes.len(), "change"), labels.join(", "), if more > 0 { ", …" } else { "" })
}

/// A suggestion whose every change only adds decided facts that point at files or links (0.4.17): "An agent
/// wants to link a file to Onboarding step". `None` for anything else, which `headline` words.
fn refs_headline(p: &Proposal, changes: &[Json], refs: &[Json], only_adds: bool) -> Option<String> {
    // every decision a person had is kept as it was: a removal or a new wording is never left out of the title
    if !only_adds || refs.is_empty() || changes.is_empty() || p.promote.is_some() || p.learned.is_some() || p.run.is_some() {
        return None;
    }
    let only_decided = changes.iter().all(|c| c["op"] == "change" && c["fields"].as_array().is_none_or(|f| f.is_empty()) && c["diffs"].as_array().is_some_and(|d| !d.is_empty() && d.iter().all(|x| x["what"] == "decided")));
    if !only_decided {
        return None;
    }
    let who = from_whom(p);
    let wants = if who == "An agent" { "An agent wants".to_string() } else { format!("{} wants", who) };
    // each file or link once, however many things it is cited on (0.4.18)
    let what = match (refs.iter().all(|r| r["kind"] == crate::references::FILE_KIND), crate::references::distinct(refs)) {
        (true, 1) => "a file".to_string(),
        (true, n) => format!("{} files", n),
        (false, n) => plural(n, "reference"),
    };
    let (labels, more) = named(changes);
    Some(format!("{} to link {} to {}{}", wants, what, labels.join(", "), if more > 0 { ", …" } else { "" }))
}

/// The first three things a change is about, guardrails before the rest (they decide what is allowed), the
/// things themselves before the links between them, and how many more there are.
fn named(changes: &[Json]) -> (Vec<String>, usize) {
    let weight = |c: &Json| match c["kind"].as_str().unwrap_or("") {
        "private" => 0,
        "space" => 1,
        "rule" => 2,
        "action" => 3,
        "source" => 5,
        "link" => 6,
        _ => 4,
    };
    let mut order: Vec<&Json> = changes.iter().collect();
    order.sort_by_key(|c| weight(c));
    let mut labels: Vec<String> = Vec::new();
    for c in order {
        let l = c["label"].as_str().unwrap_or("").to_string();
        if !l.is_empty() && !labels.contains(&l) {
            labels.push(l);
        }
    }
    let more = labels.len().saturating_sub(3);
    labels.truncate(3);
    (labels, more)
}

// ---------------------------------------------------------------------------
// Warnings in words
// ---------------------------------------------------------------------------

fn first_name(message: &str) -> String {
    message.split('`').nth(1).unwrap_or("").to_string()
}

fn is_new(d: &Diag, before: &Report) -> bool {
    !before.diags.iter().any(|b| crate::validate::same(b, d))
}

/// What a suggestion does to the warnings the space already had (0.4.19): how many it fixes, how many of
/// them are still there after it (it didn't cause them), and how many the space has after it in all.
/// Before, the review counted the space's warnings before the change, so a suggestion that fixed both
/// said "2 other warnings this proposal did not cause".
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OldWarnings {
    pub fixes: usize,
    pub left: usize,
    pub after: usize,
}

impl OldWarnings {
    /// Counted by code and the item each is about (`validate::warning_key`), so a warning partly fixed on the
    /// same row or entity is still there, not fixed.
    pub fn of(before: &Report, after: &Report) -> OldWarnings {
        let (fixed, left) = crate::validate::warnings_fixed_and_left(before, after);
        // "changed since it was accepted" (W113) that the change itself brings goes when a person accepts it
        // (Accept stamps it again)
        let had: std::collections::HashSet<String> = before.diags.iter().map(crate::validate::warning_key).collect();
        let after_n = after.diags.iter().filter(|d| d.level == Level::Warning).filter(|d| d.code != "W113" || had.contains(&crate::validate::warning_key(d))).count();
        OldWarnings { fixes: fixed.len(), left, after: after_n }
    }

    /// When the change can't be laid over the space: what the space has, nothing said of after.
    pub fn unknown(before: &Report) -> OldWarnings {
        let n = before.diags.iter().filter(|d| d.level == Level::Warning).count();
        OldWarnings { fixes: 0, left: n, after: n }
    }

    /// The review's one line about them, or `None` when the space had none:
    /// "Fixes your 2 warnings. After this: 0 warnings." · "Fixes 2 of your 3 warnings. After this: 1 warning."
    /// · "Leaves 1 warning it didn't cause."
    pub fn line(&self) -> Option<String> {
        if self.fixes > 0 {
            let had = self.fixes + self.left;
            let which = if self.left == 0 { format!("your {}", plural(self.fixes, "warning")) } else { format!("{} of your {}", self.fixes, plural(had, "warning")) };
            return Some(format!("Fixes {}. After this: {}.", which, plural(self.after, "warning")));
        }
        (self.left > 0).then(|| format!("Leaves {} it didn't cause.", plural(self.left, "warning")))
    }
}

/// The diagnostics this proposal adds, as questions (with a fix where the screen offers one),
/// plus the errors, and what it does to the warnings the space already had.
pub fn questions(before_report: &Report, after: &Ontology, after_report: &Report, p: &Proposal) -> (Vec<Json>, Vec<Json>, OldWarnings) {
    let mut qs = Vec::new();
    let mut errors = Vec::new();
    for d in after_report.diags.iter().filter(|d| is_new(d, before_report)) {
        if d.level == Level::Error {
            errors.push(json!({ "code": d.code, "text": d.message, "file": d.file }));
            continue;
        }
        // what the warning is about comes from its subject; a field's name is still in the message
        let n = match (&d.subject, d.code) {
            (Some(s), "W109" | "W101" | "W102" | "W103" | "W107" | "W111" | "W171" | "W173" | "W175" | "W176" | "W182" | "W183" | "W184") => s.name.clone(),
            _ => first_name(&d.message),
        };
        let about = d.subject.as_ref().map(|s| s.kind).unwrap_or("");
        let q = match d.code {
            "W109" => json!({ "code": d.code, "ask": format!("Who decides what {} means?", label(&n)), "name": n, "fix": { "op": "set_metric", "metric": n, "field": "owner" } }),
            "W101" if about == "entity" => json!({ "code": d.code, "ask": format!("What is one {}?", label(&n)), "name": n, "fix": { "op": "set_type_description", "type": n, "field": "description" } }),
            "W101" if about == "metric" => json!({ "code": d.code, "ask": format!("What does {} measure?", label(&n)), "name": n, "fix": { "op": "set_metric", "metric": n, "field": "description" } }),
            "W101" => json!({ "code": d.code, "text": format!("{} has no description, so agents have only its name to go on.", n) }),
            "W103" => json!({ "code": d.code, "text": format!("No field of {} says which row is which, so agents cannot look one up.", label(&n)) }),
            "W102" => json!({ "code": d.code, "text": format!("The guardrail {} stops actions but doesn't say why.", n) }),
            "W105" => json!({ "code": d.code, "text": format!("{} is \"one of\" but lists none.", n) }),
            "W106" => json!({ "code": d.code, "text": format!("Lorefile can't find {}, so rows can't be read here.", d.message.rsplit(" at ").next().unwrap_or("the file")) }),
            "W107" => json!({ "code": d.code, "text": format!("{} links the wrong way round for its inputs.", n) }),
            "W108" => json!({ "code": d.code, "text": format!("\"{}\" points at {}, which doesn't exist.", n, d.message.split('`').nth(3).unwrap_or("")) }),
            "W111" => json!({ "code": d.code, "text": format!("Nobody can run {}: it doesn't say where.", n) }),
            "W171" => json!({ "code": d.code, "text": format!("{} has no key, so nothing says how one row is told apart from another.", label(&n)) }),
            "W172" => json!({ "code": d.code, "text": format!("The link {} says nothing about which rows go together.", n) }),
            "W173" => json!({ "code": d.code, "text": format!("{} keeps where data lives in its fields, where Lorefile can't find it.", label(&n)) }),
            "W175" => json!({ "code": d.code, "text": format!("A row of {} keeps open questions as text (\"Open: …\"), so nobody is asked in To settle.", label(&n)) }),
            "W182" => json!({ "code": d.code, "text": format!("A row of {} fills fields with text saying they don't apply. A field that doesn't apply is left empty.", label(&n)) }),
            "W183" => json!({ "code": d.code, "text": format!("{} keeps dates, or a few values that repeat, as plain text. Typed, a check and an agent read them as what they are.", label(&n)) }),
            "W184" => json!({ "code": d.code, "text": format!("This saves a rule as an open question on {}, so it would wait in Needs you though nobody is asked anything. A rule belongs in the description; a choice someone made is a decision already made.", label(&n)) }),
            "W176" => json!({ "code": d.code, "text": format!("{} lists columns with their types as text. They belong on the entity whose rows have them, as fields.", if d.message.starts_with("row ") { format!("A row of {}", label(&n)) } else { format!("{}'s description", label(&n)) }) }),
            // said twice: usually Not now (the agent should reuse what exists), or different on purpose with a why
            "W115" | "W116" | "W117" => match &d.pair {
                Some([a, b]) => json!({ "code": d.code, "text": d.message, "ask": "Accept anyway: they are different on purpose", "fix": { "op": "distinct", "a": a, "b": b } }),
                None => json!({ "code": d.code, "text": d.message }),
            },
            _ => json!({ "code": d.code, "text": d.message }),
        };
        qs.push(q);
    }
    // a learned file with no number: which one counts
    if let Some(l) = &p.learned {
        if let Some(t) = after.type_(&l.entity) {
            if let Some(src) = &t.source {
                let has_metric = after.metrics.values().any(|m| m.source.iter().chain(m.variants.iter().map(|v| &v.source)).any(|s| s.connection == src.connection && s.table == src.table));
                if !has_metric {
                    let ps = props(t);
                    let numbers: Vec<Json> = ps.iter().filter(|(_, p)| p.kind == "number" || p.kind == "integer").filter(|(_, p)| !p.key).map(|(n, p)| json!({ "name": n, "type": words::type_word(p) })).collect();
                    let flags: Vec<String> = ps.iter().filter(|(_, p)| p.kind == "boolean").map(|(n, _)| n.clone()).collect();
                    let file = if l.file_name.is_empty() { label(&l.entity) } else { l.file_name.clone() };
                    qs.push(json!({
                        "code": "which_number", "ask": format!("Which number in {} is the result?", file), "name": l.entity,
                        "fix": { "op": "add_metric", "entity": l.entity, "numbers": numbers, "flags": flags, "key": t.key_property(), "metric_prefix": snake(&l.entity) },
                    }));
                }
            }
        }
    }
    (qs, errors, OldWarnings::of(before_report, after_report))
}

/// A fix the person filled in on the screen, turned into the op it stands for, if the screen offered it.
/// `questions` is what the review offered for this proposal; anything else is refused.
pub fn fix_op(fix: &Json, questions: &[Json], after: &Ontology) -> Result<(Json, String), String> {
    let op = fix["op"].as_str().unwrap_or("");
    let allowed = |field: &str, key: &str, name: &str| questions.iter().any(|q| q["fix"]["op"] == op && q["fix"]["field"] == field && q["fix"][key] == name);
    let text = |k: &str| fix[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let keys: Vec<&str> = fix.as_object().map(|o| o.keys().map(|k| k.as_str()).collect()).unwrap_or_default();
    let only = |allowed: &[&str]| -> Result<(), String> {
        match keys.iter().find(|k| !allowed.contains(k)) {
            Some(k) => Err(format!("this screen does not offer `{}` here; it offers {}", k, allowed.iter().filter(|a| **a != "op").copied().collect::<Vec<_>>().join(", "))),
            None => Ok(()),
        }
    };
    match op {
        "distinct" => {
            only(&["op", "a", "b", "why"])?;
            let (a, b) = (fix["a"].as_str().unwrap_or(""), fix["b"].as_str().unwrap_or(""));
            if !questions.iter().any(|q| q["fix"]["op"] == "distinct" && ((q["fix"]["a"] == a && q["fix"]["b"] == b) || (q["fix"]["a"] == b && q["fix"]["b"] == a))) {
                return Err("this screen did not ask whether those two are different".into());
            }
            let side = crate::trust::side_words;
            let why = text("why").unwrap_or_default();
            let _ = after;
            Ok((fix.clone(), format!("{} and {} are different on purpose{}", side(a), side(b), if why.is_empty() { String::new() } else { format!(": \"{}\"", why) })))
        }
        "set_metric" => {
            only(&["op", "metric", "owner", "description"])?;
            let metric = fix["metric"].as_str().unwrap_or("");
            let mut out = json!({ "op": "set_metric", "metric": metric });
            let mut said = Vec::new();
            for field in ["owner", "description"] {
                if let Some(v) = text(field) {
                    if !allowed(field, "metric", metric) {
                        return Err(format!("this screen did not offer to set the {} of {}", field, metric));
                    }
                    if field == "owner" && (v.contains('@') && v.contains(' ')) {
                        return Err("an owner is a name or a team, like Vinay or finance@".into());
                    }
                    out[field] = json!(v);
                    said.push(if field == "owner" { format!("owner of {} set to {}", metric, v) } else { format!("described {}", metric) });
                }
            }
            if said.is_empty() {
                return Err("the fix is empty".into());
            }
            Ok((out, said.join("; ")))
        }
        "set_type_description" => {
            only(&["op", "type", "description"])?;
            let t = fix["type"].as_str().unwrap_or("");
            if !allowed("description", "type", t) {
                return Err(format!("this screen did not offer to describe {}", t));
            }
            let d = text("description").ok_or("the description is empty")?;
            Ok((json!({ "op": "set_type_description", "type": t, "text": d }), format!("described {}", t)))
        }
        "add_metric" => {
            only(&["op", "entity", "how", "column", "leave_out", "owner"])?;
            let entity = fix["entity"].as_str().unwrap_or("");
            let q = questions.iter().find(|q| q["code"] == "which_number" && q["fix"]["entity"] == entity).ok_or("this screen did not ask which number counts")?;
            let t = after.type_(entity).ok_or_else(|| format!("{} is not in the space as accepted", entity))?;
            let src = t.source.as_ref().ok_or_else(|| format!("{} has no rows bound", entity))?;
            let how = fix["how"].as_str().unwrap_or("sum");
            let column = fix["column"].as_str().unwrap_or("");
            let numbers: Vec<&str> = q["fix"]["numbers"].as_array().map(|a| a.iter().filter_map(|n| n["name"].as_str()).collect()).unwrap_or_default();
            let key = t.key_property();
            let (measure, desc, default_name) = match how {
                "sum" if numbers.contains(&column) => (format!("sum({})", column), format!("Sum of {} in {}", column, entity), format!("{}_{}", snake(entity), column)),
                "count_distinct" if key.as_deref() == Some(column) => (format!("count(distinct {})", column), format!("Number of distinct {} in {}", column, entity), format!("{}_{}_count", snake(entity), column)),
                "count" => ("count(*)".to_string(), format!("Number of rows in {}", entity), format!("{}_count", snake(entity))),
                _ => return Err(format!("pick one of the number columns offered (or count the rows); `{}` with `{}` is not one", column, how)),
            };
            let flags: Vec<&str> = q["fix"]["flags"].as_array().map(|a| a.iter().filter_map(|f| f.as_str()).collect()).unwrap_or_default();
            let mut op = json!({ "op": "add_metric", "metric": default_name, "description": desc, "connection": src.connection, "table": src.table, "measure": measure });
            let mut said = format!("added the number {} ({})", default_name, measure);
            if let Some(flag) = text("leave_out") {
                if !flags.contains(&flag.as_str()) {
                    return Err(format!("`{}` is not one of the yes / no columns offered", flag));
                }
                op["filter"] = json!(format!("{} = false", flag));
                op["caveats"] = json!(format!("Rows where {} is true do not count.", flag));
                said.push_str(&format!(", leaving out rows where {} is true", flag));
            }
            if let Some(owner) = text("owner") {
                op["owner"] = json!(owner);
            }
            Ok((op, said))
        }
        other => Err(format!("`{}` is not a fix this screen offers", other)),
    }
}

// ---------------------------------------------------------------------------
// Replay, fingerprint, comments
// ---------------------------------------------------------------------------

/// Plan an op-made proposal again on today's files.
pub fn replay(ont: &Ontology, r: &Replay) -> Result<patch::BatchPlan, String> {
    match r {
        Replay::Ops { ops } => patch::plan_many(ont, ops),
        Replay::Learn { input } => {
            let parsed = learn::parse(input)?;
            let m = learn::match_shape(ont, &[], &parsed);
            match learn::plan(ont, &parsed, &m)? {
                learn::Plan::Ops(p) => patch::plan_many(ont, &p.ops),
                learn::Plan::Nothing(why) => Err(format!("nothing is left to save: {}", why)),
            }
        }
    }
}

/// An op whose `decided` (one decision or a list) names `by`, the person who accepts a run's claim,
/// with `extra.accepted_on` the day they accept it (#67). `at` stays the day it was decided (the
/// run's day) and the statement stays the claim's words: nothing is appended to it.
fn by_person(op: &Json, by: &str, accepted_on: &str) -> Json {
    let mut op = op.clone();
    let sign = |d: &mut serde_json::Map<String, Json>| {
        d.insert("by".into(), json!(by));
        // the Accept day first, then the facts the run gave (`confirmed_in`, `reported_by`)
        let mut extra = serde_json::Map::new();
        extra.insert("accepted_on".into(), json!(accepted_on));
        if let Some(Json::Object(was)) = d.remove("extra") {
            for (k, v) in was {
                extra.entry(k).or_insert(v);
            }
        }
        d.insert("extra".into(), Json::Object(extra));
    };
    match op.get_mut("decided") {
        Some(Json::Object(d)) => sign(d),
        Some(Json::Array(ds)) => {
            for d in ds.iter_mut().filter_map(|d| d.as_object_mut()) {
                sign(d);
            }
        }
        _ => {}
    }
    op
}

/// The review screen's run block: the run, who it was for, and each claim with its cited steps
/// (the step text lives only in the proposal's record), whether the user said yes in the chat, and
/// the reviewer's note; `leave_out` when claims can still be left out before Accept. `known`: the
/// claims already in the space (`run_known`), each with what of its wording differs.
pub fn run_json(run: &crate::proposals::RunRecord, open: bool, known: &[(usize, Option<String>)]) -> Json {
    let claims: Vec<Json> = run
        .claims
        .iter()
        .map(|c| {
            let mut cj = json!({
                "n": c.n, "saves": c.saves, "op": c.op["op"], "confirmed": c.confirmed,
                "steps": c.steps.iter().map(|s| json!({ "n": s.n, "action": s.action, "result": s.result })).collect::<Vec<_>>(),
                "left_out": run.left_out.contains(&c.n),
            });
            if let Some(n) = &c.note {
                cj["note"] = json!(n);
            }
            // another run's Accept put it in the space since (polish after the 0.3.6 re-check): never a copy
            if let Some((_, note)) = known.iter().find(|(n, _)| *n == c.n) {
                let said = if open { "This is already in the space now, so Accept leaves it out." } else { "This was already in the space when it was accepted, so it was not saved again." };
                cj["known"] = json!(match note { Some(w) => format!("{} {}", said, w), None => said.to_string() });
            }
            // the agent's word, said as the agent's (0.3.6 review, S5): Lorefile can't know what was said in a chat
            if c.confirmed {
                cj["yes"] = json!(format!("The agent says {} said yes to this in the chat.", run.by));
            }
            cj
        })
        .collect();
    let n = run.claims.len();
    json!({
        "name": run.name, "at": run.at, "by": run.by, "claims": claims, "left_out": run.left_out,
        "headline": format!("An agent learned {} thing{} · run: {} · for {}, the agent says", n, if n == 1 { "" } else { "s" }, run.name, run.by),
        "decided_by": "Each decision names the person who accepts it; who the run was for stays in its statement, as the agent said it.",
        "leave_out": open && n > 1,
    })
}

/// A run's claims already true of today's space, each with what of its wording differs: another
/// run's Accept put them there since this one was proposed (polish after the 0.3.6 re-check). The
/// screen marks them and Accept leaves them out, so two runs with the same guardrail add it once.
pub fn run_known(ont: &Ontology, run: &crate::proposals::RunRecord) -> Vec<(usize, Option<String>)> {
    run.claims.iter().filter_map(|c| crate::run::already_known(ont, &c.op).map(|k| (c.n, k.note))).collect()
}

/// Why a run with every claim already in the space can't be accepted.
fn all_known_words(run: &crate::proposals::RunRecord) -> String {
    format!("Everything this run teaches is already in the space (another run's Accept put it there), so there is nothing left to accept: set it aside. Claim{} {}.", if run.claims.len() == 1 { "" } else { "s" }, run.claims.iter().map(|c| format!("{}: {}", c.n, c.saves)).collect::<Vec<_>>().join("; "))
}

/// What Accept writes for a run: the files, a line per file, and the claims left out because they
/// are already in the space.
pub struct Kept {
    pub files: Vec<(String, String)>,
    pub summaries: HashMap<String, String>,
    pub known: Vec<usize>,
}

/// A run's proposal with some claims left out (0.3.6, #11, "Leave out"): the kept claims' ops planned
/// again on today's files, in their order, without the ones already in the space (`run_known`). A
/// kept claim that needs a left-out one (a guardrail on an action the left-out claim adds) is
/// refused in words, naming both, and nothing is written.
pub fn kept_files(ont: &Ontology, p: &Proposal, left_out: &[usize], accepted_by: Option<&str>) -> Result<Kept, String> {
    let Some(run) = &p.run else {
        return Err(format!("{} is not a run's proposal, so no claim can be left out of it: accept it or set it aside", p.id));
    };
    if let Some(n) = left_out.iter().find(|n| !run.claims.iter().any(|c| c.n == **n)) {
        return Err(format!("{} has no claim {}", p.id, n));
    }
    if run.claims.iter().all(|c| left_out.contains(&c.n)) {
        return Err("Every claim is left out, so nothing would be saved: set the proposal aside instead".into());
    }
    let known: Vec<usize> = run_known(ont, run).into_iter().map(|(n, _)| n).collect();
    let skip = |n: usize| left_out.contains(&n) || known.contains(&n);
    let kept: Vec<&crate::proposals::RunClaim> = run.claims.iter().filter(|c| !skip(c.n)).collect();
    if kept.is_empty() {
        return Err(if left_out.is_empty() { all_known_words(run) } else { "What is kept is already in the space (another run's Accept put it there), so nothing would be saved: keep another claim, or set the proposal aside".into() });
    }
    // the decision names the person who accepts it (0.3.6 review, S5), and `extra.accepted_on` the day
    // they did, as the UTC day every date Lorefile writes itself is (polish after the 0.3.6 re-check).
    // `at` stays the run's day, the day it was decided, as the schema says (#67); the statement stays
    // the claim's words, with who reported it and where it was confirmed beside it in `extra:`
    let today = crate::trust::today();
    let signed = |op: &Json| -> Json { accepted_by.map(|by| by_person(op, by, &today)).unwrap_or_else(|| op.clone()) };
    let ops: Vec<Json> = kept.iter().map(|c| signed(&c.op)).collect();
    match patch::plan_many(ont, &ops) {
        Ok(plan) => {
            let summaries = plan.files.iter().map(|(f, _)| (f.clone(), plan.summary_for(f))).collect();
            Ok(Kept { files: plan.files, summaries, known })
        }
        Err(e) => {
            // which left-out claim would make it plan again: that is the one a kept claim needs
            for out in run.claims.iter().filter(|c| left_out.contains(&c.n)) {
                let with: Vec<Json> = run.claims.iter().filter(|c| !skip(c.n) || c.n == out.n).map(|c| signed(&c.op)).collect();
                if patch::plan_many(ont, &with).is_ok() {
                    let needs = kept.iter().map(|c| c.n.to_string()).collect::<Vec<_>>().join(", ");
                    return Err(format!("A kept claim ({}) needs claim {} ({}), which is left out. Keep claim {} too, or leave out what needs it.", needs, out.n, out.saves, out.n));
                }
            }
            Err(format!("The kept claims no longer apply to today's files: {}", e))
        }
    }
}

/// `after`'s `format:` when it is `before` with nothing but its `format:` changed, read as YAML
/// (comments and layout aside); `None` when anything else differs or either doesn't parse.
fn only_format(before: &str, after: &str) -> Option<u32> {
    let key = serde_yaml::Value::String("format".into());
    let (Ok(serde_yaml::Value::Mapping(mut b)), Ok(serde_yaml::Value::Mapping(mut a))) = (serde_yaml::from_str::<serde_yaml::Value>(before), serde_yaml::from_str::<serde_yaml::Value>(after)) else { return None };
    let n = a.get(&key).and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok())?;
    b.remove(&key);
    a.remove(&key);
    (a == b).then_some(n)
}

/// What a person saw of a run's proposal: the files Accept would write and today's text of each
/// (0.3.6 re-check, R3). A run's claims are planned again at Accept and may give the same files after
/// a hand edit (a description written over again), so the files as they stand count too.
pub fn run_fingerprint(root: &std::path::Path, files: &[(String, String)]) -> String {
    let with_today: Vec<(String, String)> = files.iter().flat_map(|(f, t)| [(format!("{}\u{0}after", f), t.clone()), (format!("{}\u{0}today", f), crate::store::read(root, f).unwrap_or_default())]).collect();
    fingerprint(&with_today)
}

/// What a person saw, as a short hash of the files Accept would write.
pub fn fingerprint(files: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort();
    let mut h = Sha256::new();
    for (f, t) in sorted {
        h.update(f.as_bytes());
        h.update([0u8]);
        h.update(t.as_bytes());
        h.update([0u8]);
    }
    h.finalize().iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

/// How many full-line `#` comments a rewrite drops.
pub fn comments_lost(before: &str, after: &str) -> usize {
    let n = |t: &str| t.lines().filter(|l| l.trim_start().starts_with('#')).count();
    n(before).saturating_sub(n(after))
}

/// The ontology with these texts laid over the folder (`None` deletes a file).
pub fn overlay(root: &Path, files: &[(String, Option<String>)]) -> Option<(Ontology, Report)> {
    // an empty text takes the file out (a draft may, #108): no save ever writes one
    let ov: Overrides = files.iter().map(|(f, t)| (f.clone(), t.clone().filter(|t| !t.is_empty()))).collect();
    edit::check_many(root, &ov).ok()
}

/// What Accept would write today.
pub enum Prepared {
    /// The files are as the agent saw them: its texts, as proposed.
    Fresh { files: Vec<(String, String)>, summaries: HashMap<String, String> },
    /// The files moved on, and the ops were planned again on today's texts.
    Replayed { files: Vec<(String, String)>, summaries: HashMap<String, String>, changed: Vec<String> },
    /// The files moved on and it cannot be made again: why, in words.
    Stale { why: String },
}

pub fn prepare(ont: &Ontology, p: &Proposal) -> Prepared {
    let mut parts = p.parts();
    let today = |f: &str| crate::store::read(&ont.root, f).unwrap_or_default();
    // a manifest the proposal only gave a higher `format:` (the save raised it, 0.3.5), which has
    // only been given a higher `format:` since (an earlier Accept raised it too): today's text,
    // with the higher of the two numbers, and not a change to refuse
    for part in parts.iter_mut() {
        let (f, text, before) = (&part.0, &part.1, &part.2);
        let now = today(f);
        if now == *before || !(f == "ontology.yaml" || f == "ontology.yml") {
            continue;
        }
        if let (Some(mine), Some(theirs)) = (only_format(before, text), only_format(before, &now)) {
            part.1 = edit::format_text(&now, mine.max(theirs));
            part.2 = now;
        }
    }
    let changed: Vec<String> = parts.iter().filter(|(f, _, before)| today(f) != *before).map(|(f, _, _)| f.clone()).collect();
    let own: HashMap<String, String> = if p.files.is_empty() { [(p.file.clone(), p.summary.clone())].into_iter().collect() } else { p.files.iter().map(|f| (f.file.clone(), f.summary.clone())).collect() };
    // a run's claim another run's Accept put in the space since (polish after the 0.3.6 re-check): planned
    // without it, so the screen shows no copy and Accept writes none; nothing left to add is refused
    if let Some(run) = p.run.as_ref().filter(|_| p.status == "pending") {
        let known = run_known(ont, run);
        if !known.is_empty() {
            let ops: Vec<Json> = run.claims.iter().filter(|c| !known.iter().any(|(n, _)| *n == c.n)).map(|c| c.op.clone()).collect();
            if ops.is_empty() {
                return Prepared::Stale { why: all_known_words(run) };
            }
            return match patch::plan_many(ont, &ops) {
                Ok(plan) => {
                    let summaries = plan.files.iter().map(|(f, _)| (f.clone(), plan.summary_for(f))).collect();
                    Prepared::Replayed { files: plan.files, summaries, changed }
                }
                Err(e) => Prepared::Stale { why: format!("The space changed since this was proposed, and what is left of it no longer applies to today's files: {}", e) },
            };
        }
    }
    if changed.is_empty() {
        return Prepared::Fresh { files: parts.into_iter().map(|(f, t, _)| (f, t)).collect(), summaries: own };
    }
    let Some(r) = &p.replay else {
        return Prepared::Stale { why: format!("{} changed since this was proposed, and this proposal replaces the whole file, so accepting it would undo that. Set it aside and ask the agent to propose it again from the current file.", changed.join(" and ")) };
    };
    match replay(ont, r) {
        Ok(plan) => {
            let summaries = plan.files.iter().map(|(f, _)| (f.clone(), plan.summary_for(f))).collect();
            Prepared::Replayed { files: plan.files, summaries, changed }
        }
        Err(e) => Prepared::Stale { why: format!("{} changed since this was proposed, and it no longer applies to today's files: {}", changed.join(" and "), e) },
    }
}

// ---------------------------------------------------------------------------
// The review screen's answer
// ---------------------------------------------------------------------------

pub struct Ctx<'a> {
    /// The server runs with `--allow-edit`.
    pub editable: bool,
    /// Accept becomes a commit (history on for this space).
    pub history_on: bool,
    pub space: &'a str,
    /// Every proposal of the space, to find the one this replaced.
    pub all: &'a [Proposal],
}

const READ_ONLY: &str = "This Lorefile server is read-only (started without --allow-edit), so nobody can accept here. Restart it with --allow-edit.";

/// The texts of a proposal laid over today's space, before and after: what it changes, whatever its state.
pub(crate) fn own_texts(ont: &Ontology, p: &Proposal) -> Option<(Ontology, Ontology)> {
    let parts = p.parts();
    // an empty text means the file did not exist when it was proposed (an empty file is never written)
    let before: Vec<(String, Option<String>)> = parts.iter().map(|(f, _, b)| (f.clone(), if b.is_empty() { None } else { Some(b.clone()) })).collect();
    let after: Vec<(String, Option<String>)> = parts.iter().map(|(f, t, _)| (f.clone(), Some(t.clone()))).collect();
    Some((overlay(&ont.root, &before)?.0, overlay(&ont.root, &after)?.0))
}

/// The gradable things a proposal adds or changes (a metric, an entity's source, an also-called
/// word, a guardrail): what its Accept graded, for "Put your name on it".
pub fn graded_by(ont: &Ontology, p: &Proposal) -> Vec<(crate::trust::Kind, String)> {
    let Some((before, after)) = own_texts(ont, p) else { return vec![] };
    let mut out = Vec::new();
    for k in crate::trust::Kind::ALL {
        let was = crate::trust::things(&before, k);
        for (n, v) in crate::trust::things(&after, k) {
            if was.get(&n).map(|o| crate::trust::fingerprint(o) != crate::trust::fingerprint(&v)).unwrap_or(true) {
                out.push((k, n));
            }
        }
    }
    out
}

const KIND_NOUN: [(&str, &str); 10] = [("field_set", "the field set"), ("area", "the area"), ("entity", "the entity"), ("metric", "the metric"), ("source", "the source"), ("rule", "the guardrail"), ("function", "the function"), ("action", "the action"), ("link", "the link"), ("word", "the also-called word")];

/// The whole answer of `GET /api/proposals/<id>/review`.
pub fn review(ont: &Ontology, report: &Report, p: &Proposal, ctx: &Ctx) -> Json {
    review_leaving(ont, report, p, ctx, &[], None)
}

/// The review answer with some of a run's claims left out (`?leave_out=2`): its list of changes,
/// counts, questions and files are what Accept would write (polish after the 0.3.6 review); what
/// the person saw (`fingerprint`) stays the whole proposal's, as Accept checks it.
pub fn review_leaving(ont: &Ontology, report: &Report, p: &Proposal, ctx: &Ctx, leave_out: &[usize], signer: Option<&str>) -> Json {
    // a promote may be a person's own ("Sam says: …"), not an agent's (the 0.4.4 review, ontology 4)
    let who = match &p.promote {
        Some(_) => {
            let w = big::from_words(&p.via);
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(w)
        }
        None => from_whom(p),
    };
    let how = match &p.promote {
        Some(o) => format!("promoted from the space {} by {}", o.space, big::from_words(&p.via)),
        None if p.kind == crate::asks::DRAFT => "a draft from the page".to_string(),
        None => how_words(&p.via),
    };
    let mut j = json!({
        "id": p.id, "status": p.status, "space": ctx.space,
        "context": { "agent": who, "how": how, "via": p.via, "caller": p.caller, "at": p.created_at, "file_name": p.learned.as_ref().map(|l| l.file_name.clone()), "says": p.reason },
        "decided": { "accepted_by": p.accepted_by.as_deref().map(Proposal::who), "decided_by": p.decided_by.as_deref().map(Proposal::who), "why": p.why, "taken_back_by": p.taken_back_by.as_deref().map(Proposal::who), "replaced_by": p.replaced_by, "at": p.resolved_at, "fixes": p.fixes, "state": p.state_words() },
    });
    if let Some(o) = &p.promote {
        j["context"]["promote"] = json!(o);
    }
    if let Some(c) = &p.check {
        j["headline"] = json!(format!("{} reports a check of {} {} against {}", who, c.kind, c.name, c.against));
        j["changes"] = json!([]);
        j["check"] = json!(c);
        j["can"] = json!({ "accept": ctx.editable && p.status == "pending", "dismiss": ctx.editable && p.status == "pending", "why_not": if ctx.editable { Json::Null } else { json!(READ_ONLY) } });
        return j;
    }
    // a run's proposal (0.3.6, #11): each claim beside the step that showed it; "Leave out" takes one out
    if let Some(run) = &p.run {
        let known: Vec<(usize, Option<String>)> = if p.status == "pending" { run_known(ont, run) } else { run.known.iter().map(|n| (*n, None)).collect() };
        j["run"] = run_json(run, p.status == "pending" && ctx.editable, &known);
    }
    let mut notes: Vec<Json> = Vec::new();
    let mut can_accept = ctx.editable && p.status == "pending" && p.ok;
    let mut why_not: Option<String> = if !ctx.editable { Some(READ_ONLY.into()) } else { None };
    let changes: Vec<Json>;
    let after_files: Vec<(String, String)>;
    // what the person saw: the whole proposal's files, whatever is left out of the list
    let mut seen_files: Vec<(String, String)> = Vec::new();
    let summaries: HashMap<String, String>;
    let after_pair: Option<(Ontology, Report)>;
    // a change to the policy is headlined as one (re-check of 0.4.4 lane D, 3)
    let policy_head: Option<String>;
    let mut through: Vec<String> = Vec::new();
    // the files and links it adds as evidence, kept in the user's own storage (0.4.17)
    let mut refs_added: Vec<Json> = Vec::new();
    // and whether that is all it does to what was decided: nothing removed or reworded
    let mut refs_only = false;
    if p.status == "pending" {
        let prepared = prepare(ont, p);
        match &prepared {
            Prepared::Fresh { files: whole, summaries: whole_s } | Prepared::Replayed { files: whole, summaries: whole_s, .. } => {
                seen_files = whole.clone();
                // a run's list is what Accept would write: the kept claims planned again, signed by the
                // person looking when the page says who (0.3.6 review of #23, T8)
                let (files, s) = match (&p.run, leave_out.is_empty()) {
                    (Some(_), false) => match kept_files(ont, p, leave_out, signer) {
                        Ok(k) => (k.files, k.summaries),
                        Err(e) => {
                            can_accept = false;
                            why_not = why_not.or(Some(e));
                            (whole.clone(), whole_s.clone())
                        }
                    },
                    (Some(_), true) if signer.is_some() => kept_files(ont, p, &[], signer).map(|k| (k.files, k.summaries)).unwrap_or_else(|_| (whole.clone(), whole_s.clone())),
                    _ => (whole.clone(), whole_s.clone()),
                };
                let (files, s) = (&files, &s);
                let ov: Vec<(String, Option<String>)> = files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
                match overlay(&ont.root, &ov) {
                    Some((a, r)) => {
                        changes = compare_whole(ont, &a);
                        through = lets_through(ont, &a, &changes);
                        refs_added = crate::references::added(ont, &a);
                        refs_only = crate::references::only_adds_references(ont, &a);
                        policy_head = policy_headline(p, ont, &a, &changes);
                        after_pair = Some((a, r));
                    }
                    None => {
                        changes = vec![];
                        policy_head = None;
                        after_pair = None;
                        can_accept = false;
                        why_not = why_not.or(Some("The proposed files do not load; set it aside and ask the agent again.".into()));
                    }
                }
                after_files = files.clone();
                summaries = s.clone();
                // what moved on since, and whether the replay gives what the agent meant (a run's claim
                // already in the space may replay it with no file of its own changed: no note then)
                match &prepared {
                    Prepared::Replayed { changed, .. } if !changed.is_empty() => {
                        let since = own_texts(ont, p).map(|(then, _)| compare(&then, ont)).unwrap_or_default();
                        let said: Vec<String> = since.iter().map(|c| format!("{} {}", match c["op"].as_str().unwrap_or("") { "add" => "added", "remove" => "removed", "rename" => "renamed", _ => "changed" }, c["name"].as_str().unwrap_or(""))).collect();
                        let original = own_texts(ont, p).map(|(b, a)| compare_whole(&b, &a)).unwrap_or_default();
                        let same_result = original == changes;
                        let by = last_who(&ont.root, changed);
                        notes.push(json!({ "kind": "replayed", "text": format!(
                            "The space changed since {} proposed this: {} changed{}{}. {}",
                            who, changed.join(" and "),
                            if said.is_empty() { String::new() } else { format!(" ({})", said.join(", ")) },
                            by.map(|b| format!(", by {}", b)).unwrap_or_default(),
                            if same_result { "Nothing in this proposal touches that, so here it is applied to today's files: same result." } else { "Here it is applied to today's files; what it adds now is shown below, and it differs from what was first proposed." }
                        ) }));
                    }
                    _ => {}
                }
            }
            Prepared::Stale { why, .. } => {
                let pair = own_texts(ont, p);
                changes = pair.as_ref().map(|(b, a)| compare_whole(b, a)).unwrap_or_default();
                through = pair.as_ref().map(|(b, a)| lets_through(b, a, &changes)).unwrap_or_default();
                refs_added = pair.as_ref().map(|(b, a)| crate::references::added(b, a)).unwrap_or_default();
                refs_only = pair.as_ref().is_some_and(|(b, a)| crate::references::only_adds_references(b, a));
                policy_head = pair.as_ref().and_then(|(b, a)| policy_headline(p, b, a, &changes));
                after_files = vec![];
                summaries = HashMap::new();
                after_pair = None;
                can_accept = false;
                // a run whose every claim is in the space already: nothing to propose again, only to set aside
                if p.run.as_ref().is_some_and(|r| run_known(ont, r).len() == r.claims.len()) {
                    notes.push(json!({ "kind": "known", "text": why }));
                    why_not = why_not.or(Some(why.clone()));
                } else {
                    notes.push(json!({ "kind": "stale", "text": why, "copy": format!("The Lorefile files changed since your proposal {}; propose it again from the current files.", p.id) }));
                    why_not = why_not.or(Some("This can't be accepted as it is.".into()));
                }
            }
        }
    } else {
        let pair = own_texts(ont, p);
        changes = pair.as_ref().map(|(b, a)| compare_whole(b, a)).unwrap_or_default();
        through = pair.as_ref().map(|(b, a)| lets_through(b, a, &changes)).unwrap_or_default();
        refs_added = pair.as_ref().map(|(b, a)| crate::references::added(b, a)).unwrap_or_default();
        refs_only = pair.as_ref().is_some_and(|(b, a)| crate::references::only_adds_references(b, a));
        policy_head = pair.as_ref().and_then(|(b, a)| policy_headline(p, b, a, &changes));
        after_files = p.parts().into_iter().map(|(f, t, _)| (f, t)).collect();
        summaries = if p.files.is_empty() { [(p.file.clone(), p.summary.clone())].into_iter().collect() } else { p.files.iter().map(|f| (f.file.clone(), f.summary.clone())).collect() };
        after_pair = None;
        can_accept = false;
        // a run accepted without some of its claims: the list is the proposal as sent, so say what wasn't written
        if let Some(run) = p.run.as_ref().filter(|r| p.status == "accepted" && !(r.left_out.is_empty() && r.known.is_empty())) {
            let mut not: Vec<usize> = run.left_out.iter().chain(run.known.iter()).copied().collect();
            not.sort_unstable();
            notes.push(json!({ "kind": "left_out", "text": format!("The changes below are the whole proposal as the agent sent it. Claim{} {} {} not written: see each claim above, and History for what was.", if not.len() == 1 { "" } else { "s" }, not.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "), if not.len() == 1 { "was" } else { "were" }) }));
        }
    }
    j["headline"] = json!(policy_head.or_else(|| refs_headline(p, &changes, &refs_added, refs_only)).unwrap_or_else(|| headline(p, &changes)));
    j["lets_through"] = json!(through);
    j["counts"] = counts(&changes);
    if !refs_added.is_empty() {
        j["references"] = crate::references::added_json(&refs_added);
    }
    j["map"] = json!(changes.iter().any(|c| (c["kind"] == "entity" && c["structural"] == true) || c["kind"] == "link"));

    // warnings in words: only what this proposal adds
    let (mut qs, errors, other) = match &after_pair {
        Some((a, r)) => questions(report, a, r, p),
        None => (vec![], vec![], OldWarnings::unknown(report)),
    };
    // what it leaves out of date or says twice, against the space as it is (0.4.18, W177 to W180), and the
    // open questions it answers, which leave To settle when it is accepted
    if let Some((a, _)) = &after_pair {
        qs.extend(crate::self_check::for_review(ont, a));
        for text in crate::self_check::settles(ont, a) {
            notes.push(json!({ "kind": "settles", "text": text }));
        }
    }
    // "changed since it was accepted; a person has to accept it again": Accept is that, or it keeps the
    // grade it had (`trust::regrade`)
    qs.retain(|q| q["code"] != "W113");
    // the rule of three: a suggestion, not a problem, when this proposal makes the third
    if let Some((a, _)) = &after_pair {
        let added: Vec<&str> = changes.iter().filter(|c| c["kind"] == "entity" && c["op"] == "add").filter_map(|c| c["name"].as_str()).collect();
        let advice: Vec<crate::validate::Advice> = crate::validate::advise(a).into_iter().filter(|x| x.entities.iter().any(|e| added.contains(&e.as_str()))).collect();
        if !advice.is_empty() {
            j["advice"] = json!(advice);
        }
    }
    if !errors.is_empty() {
        can_accept = false;
        why_not = why_not.or(Some("This can't be accepted as it is: it leaves errors in the space.".into()));
    }
    if !p.ok && p.status == "pending" && errors.is_empty() {
        // an old proposal stored with errors: its own words
        for d in &p.diagnostics {
            if d["level"] == "error" {
                qs.push(json!({ "code": d["code"], "text": d["message"] }));
            }
        }
        why_not = why_not.or(Some("This was stored with errors, so it can't be accepted. Set it aside and ask the agent again.".into()));
    }
    j["questions"] = json!(qs);
    j["errors"] = json!(errors);
    // what it does to the warnings the space had (0.4.19): fixed ones said, left ones not blamed on it
    j["other_warnings"] = json!(other.left);
    j["fixes_warnings"] = json!(other.fixes);
    if let Some(line) = other.line() {
        j["warnings_line"] = json!(line);
    }

    // grades on the screen: a change to something a person stands behind. The plain "accepted by X" ones
    // are said once per person, with `by`, so the page leaves out the ones the person looking accepted (0.4.18)
    let mut accepted_by: Vec<(String, Vec<String>)> = Vec::new();
    if let Some((a, _)) = &after_pair {
        for k in crate::trust::Kind::ALL {
            let now = crate::trust::things(a, k);
            for (name, old) in crate::trust::things(ont, k) {
                let st = ont.graded.get(k, &name);
                let Some(g) = st.grade.filter(|g| *g >= Grade::Accepted) else { continue };
                let touched = now.get(&name).map(|v| crate::trust::fingerprint(v) != crate::trust::fingerprint(&old)).unwrap_or(true);
                if touched {
                    use crate::trust::Regrade;
                    let by = st.record.as_ref().map(|r| crate::trust::who_said(&r.by)).unwrap_or_else(|| "a person".into());
                    let again = "After you accept, it is accepted, not checked, until someone checks it again.";
                    let text = match now.get(&name).map(|v| crate::trust::regrade(k, &st, &old, v)) {
                        // a guardrail under another id is the same one; anything else goes, and its row says so
                        None => continue,
                        Some(Regrade::Keep(_, why)) => format!("{} is {} by {} and stays so: {}.", label(&name), g.word(), by, why),
                        Some(Regrade::NotChecked(_)) => format!("{} is checked by {}, against rows it will no longer read. {}", label(&name), by, again),
                        _ if g == Grade::Checked => format!("{} is checked by {}. {}", label(&name), by, again),
                        _ => {
                            match accepted_by.iter_mut().find(|(who, _)| *who == by) {
                                Some((_, list)) => list.push(label(&name)),
                                None => accepted_by.push((by.clone(), vec![label(&name)])),
                            }
                            continue;
                        }
                    };
                    notes.push(json!({ "kind": "grade", "text": text }));
                }
            }
        }
    }
    for (by, names) in accepted_by {
        let text = match names.as_slice() {
            [one] => format!("{} is accepted by {}. After you accept, it is accepted by you instead.", one, by),
            many if many.len() <= 4 => format!("{} and {} are accepted by {}. After you accept, they are accepted by you instead.", many[..many.len() - 1].join(", "), many[many.len() - 1], by),
            many => format!("{}, {} and {} more are accepted by {}. After you accept, they are accepted by you instead.", many[0], many[1], many.len() - 2, by),
        };
        notes.push(json!({ "kind": "grade", "text": text, "by": by, "things": names.len() }));
    }
    // a name nobody here has used yet: a note, not a question
    if let Some((a, _)) = &after_pair {
        let known = crate::people::derive(ont, &[]);
        let mut new_names: Vec<String> = Vec::new();
        for (_, _, who, _) in crate::people::owners(a) {
            if known.find(&who).is_none() && !new_names.iter().any(|n| crate::people::fold(n) == crate::people::fold(&who)) {
                new_names.push(who);
            }
        }
        // whoever wrote the draft is somebody here
        let author = (p.kind == crate::asks::DRAFT).then(|| crate::people::fold(&p.name));
        for n in new_names.into_iter().filter(|n| author.as_ref() != Some(&crate::people::fold(n))) {
            notes.push(json!({ "kind": "new_name", "text": format!("New name: nobody here is called {} yet.", crate::people::shown(&n)) }));
        }
    }
    // proposals stored before 2026-11-27 headed each file by position (a bug): say what each file holds from the comparison instead
    let derived: HashMap<String, String> = if p.replay.is_none() && p.files.len() > 1 {
        let owned = if after_pair.is_none() { own_texts(ont, p).map(|(_, a)| a) } else { None };
        let after: Option<&Ontology> = after_pair.as_ref().map(|(a, _)| a).or(owned.as_ref());
        let mut by_file: HashMap<String, Vec<String>> = HashMap::new();
        if let Some(a) = after {
            for c in &changes {
                let n = c["name"].as_str().unwrap_or("");
                let file = match c["kind"].as_str().unwrap_or("") {
                    "entity" => a.type_(n).map(|t| t.file.clone()),
                    "metric" => a.metrics.get(n).map(|m| m.file.clone()),
                    "source" => a.sources.get(n).map(|s| s.file.clone()),
                    "rule" => a.constraints.get(n).map(|r| r.file.clone()),
                    "function" => a.functions.get(n).map(|f| f.file.clone()),
                    "action" => a.actions.get(n).map(|x| x.file.clone()),
                    "link" => a.relationships.iter().find(|r| r.qualified() == n).map(|r| r.file.clone()),
                    "field_set" => a.field_sets.get(n).map(|s| s.file.clone()),
                    _ => None,
                };
                if let Some(f) = file {
                    let verb = match c["op"].as_str().unwrap_or("") { "add" => "adds", "remove" => "removes", "rename" => "renames", _ => "changes" };
                    by_file.entry(f).or_default().push(format!("{} {} {}", verb, KIND_NOUN.iter().find(|(k, _)| *k == c["kind"].as_str().unwrap_or("")).map(|(_, w)| *w).unwrap_or("the item"), n));
                }
            }
        }
        by_file.into_iter().map(|(f, v)| (f, v.join("; "))).collect()
    } else {
        HashMap::new()
    };
    let summaries: HashMap<String, String> = summaries.into_iter().map(|(f, s)| { let d = derived.get(&f).cloned(); (f, d.unwrap_or(s)) }).collect();
    // comments a rewrite would drop
    let mut files_out = Vec::new();
    for (f, t) in &after_files {
        let before_text = crate::store::read(&ont.root, f).unwrap_or_default();
        let then = p.parts().into_iter().find(|(pf, _, _)| pf == f).map(|(_, _, b)| b).unwrap_or_default();
        let base = if p.status == "pending" { before_text } else { then };
        let lost = comments_lost(&base, t);
        if lost > 0 {
            notes.push(json!({ "kind": "comments", "text": format!("{} would lose {} (Lorefile rewrites these files and does not keep comments yet).", f, plural(lost, "comment")) }));
        }
        // shown as a diff: an address's password is masked on both sides (S5)
        files_out.push(json!({ "file": f, "summaries": summaries.get(f).map(|s| s.split("; ").map(|x| x.to_string()).collect::<Vec<_>>()).unwrap_or_default(), "before": crate::sources::mask_text(&base), "after": crate::sources::mask_text(t), "comments_lost": lost }));
    }
    j["files"] = json!(files_out);
    if p.status == "pending" && !seen_files.is_empty() {
        j["fingerprint"] = json!(if p.run.is_some() { run_fingerprint(&ont.root, &seen_files) } else { fingerprint(&seen_files) });
    }
    // replaced: what this one does differently from the version it replaced (while it waits: after, today's files say it)
    if let Some(old) = ctx.all.iter().find(|o| o.replaced_by.as_deref() == Some(p.id.as_str())).filter(|_| p.status == "pending") {
        // one that moved out of the way is listed without its texts (0.4.24): read whole
        let whole = old.slim.then(|| crate::proposals::get(&ont.root, &old.id)).flatten();
        let old = whole.as_ref().unwrap_or(old);
        let mine = overlay(&ont.root, &after_files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect::<Vec<_>>());
        let theirs = overlay(&ont.root, &old.parts().into_iter().map(|(f, t, _)| (f, Some(t))).collect::<Vec<_>>());
        if let (Some((m, _)), Some((o, _))) = (mine, theirs) {
            let d = compare_whole(&o, &m);
            let c = counts(&d);
            let mut said: Vec<String> = Vec::new();
            for (k, w) in [("adds", "adds"), ("changes", "changes"), ("removes", "removes")] {
                if let Some(a) = c[k].as_array().filter(|a| !a.is_empty()) {
                    said.push(format!("{} {}", w, a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")));
                }
            }
            notes.push(json!({ "kind": "replaces", "id": old.id, "at": old.created_at, "text": if said.is_empty() { "Replaces an earlier version from the same chat; the two say the same.".to_string() } else { format!("Replaces an earlier version from the same chat: this one {}.", said.join("; ")) } }));
        }
    }
    // taking it back
    if p.status == "pending" {
        notes.push(json!({ "kind": "undo", "text": if p.kind == crate::asks::DRAFT { "After you accept, you can undo this from History.".to_string() } else if ctx.history_on { "History is on: after you accept, you can undo this from the decided card or History.".to_string() } else { format!("You can take this back until something else changes (history is off for {}).", ctx.space) } }));
    } else if p.status == "accepted" {
        let (ok, why) = take_back_state(ont, p, ctx.history_on);
        j["take_back"] = json!({ "possible": ok && ctx.editable, "why_not": why, "undo": p.commit });
    }
    // the space's policy (preview origin-policy, #76): what it asks of this proposal, on the card; a
    // denied change can't be accepted, and says why
    if p.status == "pending" && p.kind != crate::asks::DRAFT && crate::policy::guards(ont) {
        if let Some((a, _)) = &after_pair {
            let judged = crate::policy::judge(ont, a, crate::policy::agent_proposed(p));
            if !judged.is_empty() {
                if !judged.denied.is_empty() {
                    why_not = why_not.or(Some(judged.denied.join(" ")));
                }
                j["policy"] = crate::policy::card(&judged, &p.approvals);
            }
        }
    }
    // a change to the policy itself says so: one Accept changes what every later Accept needs
    // (0.4.4 review, blocker 1)
    if p.status == "pending" {
        if let Some(words) = after_pair.as_ref().and_then(|(a, _)| policy_note(ont, a)) {
            notes.push(json!({ "kind": "policy", "text": words }));
        }
    }
    j["notes"] = json!(notes);
    // "Put your name on it": the decision, or a grade it gave, was saved with no name
    let anon = |b: &Option<String>| b.as_deref().map(|b| crate::trust::who_said(b) == "a person").unwrap_or(false);
    let sign = ctx.editable
        && match p.status.as_str() {
            "accepted" => anon(&p.accepted_by) || graded_by(ont, p).iter().any(|(k, n)| crate::edit::sign_refusal(ont, *k, n).is_none()),
            "set_aside" => anon(&p.decided_by),
            _ => false,
        };
    if p.status == "set_aside" {
        j["can"] = json!({ "accept": false, "dismiss": false, "reopen": ctx.editable, "sign": sign, "why_not": why_not });
    } else {
        j["can"] = json!({ "accept": can_accept && why_not.is_none(), "dismiss": ctx.editable && p.status == "pending", "sign": sign, "why_not": why_not });
    }
    j["changes"] = json!(changes);
    j
}

/// Whether an accepted proposal can be taken back now, and why not.
pub fn take_back_state(ont: &Ontology, p: &Proposal, history_on: bool) -> (bool, Option<String>) {
    if !p.accepted_groups.is_empty() {
        return (false, Some("It was accepted area by area: undo each group's merge from History.".into()));
    }
    if let Some(s) = &p.snapshot {
        for f in &s.files {
            let now = crate::store::read(&ont.root, &f.file).ok();
            if now != f.after {
                return (false, Some(format!("Can't take back: {} has changed since. Press Start history in Settings to be able to undo any change.", f.file)));
            }
        }
        let trust_now = crate::store::read(&ont.root, crate::trust::FILE).ok();
        if trust_now != s.trust_after {
            return (false, Some(format!("Can't take back: {} has changed since (another grade was given). Press Start history in Settings to be able to undo any change.", crate::trust::FILE)));
        }
        return (true, None);
    }
    if p.commit.is_some() && history_on {
        return (true, None);
    }
    (false, Some("Can't take back: this was accepted before Lorefile kept what it needs to (no snapshot or commit).".into()))
}

/// Every code the validator gives, so an error remembered as text becomes a diagnostic again.
const CODES: [&str; 146] = [
    "E000", "E001", "E002", "E003", "E004", "E005", "E006", "E007", "E008", "E009", "E010", "E011", "E012", "E013", "E014", "E015", "E016", "E017", "E018", "E019", "E020", "E021", "E022", "E023", "E024", "E025", "E026", "E027", "E028", "E029", "E030", "E031", "E032", "E033", "E034", "E035",
    "E036", "E037", "E038", "E039", "E040", "E041", "E042", "E043", "E044", "E045", "E046", "E047",
    "W101", "W102", "W103", "W104", "W105", "W106", "W107", "W108", "W109", "W111", "W112", "W113", "W114", "W115", "W116", "W117", "W118", "W119", "W120", "W121", "W122", "W123", "W124", "W125", "W126", "W127", "W128", "W129", "W130", "W131", "W132", "W133", "W134", "W135", "W136", "W137", "W138", "W139", "W140", "W141", "W142", "W143", "W144", "W145", "W146", "W147", "W148", "W149", "W150", "W151", "W152", "W153", "W154", "W155", "W156", "W157", "W158", "W159", "W160", "W161", "W162", "W163", "W164", "W165", "W166", "W167", "W168", "W169", "W170", "W171", "W172", "W173", "W174", "W175", "W176", "W177", "W178", "W179", "W180", "W181", "W182", "W183", "W184", "W185", "W186", "W187", "W188", "W189", "W190", "W191", "W192", "W193", "W194", "W195", "W196", "W197", "W198", "W199",
];

/// Is this one of the codes the validator gives?
#[cfg(test)]
pub fn known_code(code: &str) -> bool {
    CODES.contains(&code)
}

/// An error remembered at Accept, as the diagnostic it was.
pub fn known_diag(k: &crate::proposals::KnownError) -> Option<Diag> {
    let code = CODES.iter().find(|c| **c == k.code)?;
    Some(Diag { level: Level::Error, code, message: k.message.clone(), file: k.file.clone(), subject: None, pair: None })
}

/// Who last changed these files, from the activity log: "Vinay".
fn last_who(root: &Path, files: &[String]) -> Option<String> {
    crate::proposals::activity(root, 200).into_iter().find(|a| files.iter().any(|f| a["file"].as_str() == Some(f.as_str()))).and_then(|a| a["who"].as_str().map(crate::trust::who_said))
}

/// The space as it would be with the proposal, for the map: entities and links with a status.
pub fn graph(ont: &Ontology, p: &Proposal) -> Json {
    let after = match prepare(ont, p) {
        Prepared::Fresh { files, .. } | Prepared::Replayed { files, .. } if p.status == "pending" => overlay(&ont.root, &files.into_iter().map(|(f, t)| (f, Some(t))).collect::<Vec<_>>()).map(|x| x.0),
        _ => own_texts(ont, p).map(|(_, a)| a),
    };
    let before = if p.status == "pending" { None } else { own_texts(ont, p).map(|(b, _)| b) };
    let before = before.as_ref().unwrap_or(ont);
    let Some(after) = after else { return json!({ "error": "the proposed files do not load" }) };
    let changes = compare_whole(before, &after);
    let status = |kind: &str, name: &str| -> &'static str {
        match changes.iter().find(|c| c["kind"] == kind && c["name"] == name).and_then(|c| c["op"].as_str()) {
            Some("add") => "new",
            Some("remove") => "removed",
            Some(_) => "changed",
            None => "same",
        }
    };
    let domain_of = |o: &Ontology, t: &TypeDef| t.domain.clone().or_else(|| o.manifest.domains.iter().find(|d| d.types.contains(&t.name)).map(|d| d.name.clone())).unwrap_or_else(|| "Other".into());
    let mut nodes: Vec<Json> = after.types.values().map(|t| json!({ "name": t.name, "domain": domain_of(&after, t), "status": status("entity", &t.name), "description": t.description, "fields": t.properties.len() })).collect();
    for t in before.types.values().filter(|t| after.type_(&t.name).is_none()) {
        nodes.push(json!({ "name": t.name, "domain": domain_of(before, t), "status": "removed", "description": t.description, "fields": t.properties.len() }));
    }
    let mut edges: Vec<Json> = after.relationships.iter().map(|r| json!({ "name": r.name, "from": r.from, "to": r.to, "status": status("link", &r.qualified()) })).collect();
    for r in before.relationships.iter().filter(|r| !after.relationships.iter().any(|a| a.qualified() == r.qualified())) {
        edges.push(json!({ "name": r.name, "from": r.from, "to": r.to, "status": "removed" }));
    }
    json!({ "id": p.id, "headline": policy_headline(p, before, &after, &changes).unwrap_or_else(|| headline(p, &changes)), "nodes": nodes, "edges": edges })
}

/// "ChatGPT's promo_sales.csv file: Promo sale and Promo sale revenue": what a decision was about, for the activity log.
pub fn object_words(p: &Proposal, changes: &[Json]) -> String {
    // a promote is said as one, by whoever made it: "Sam's promote from sam" (the 0.4.4 review, engineer 6)
    if let Some(o) = &p.promote {
        let who = big::from_words(&p.via);
        return format!("{}'s promote from {}: {}", who, o.space, o.name);
    }
    let agent = from_whom(p);
    // the app's own name may hold a comma, a person's never does
    let (agent, whose) = match agent.rsplit_once(", for ") {
        Some((a, person)) => (a.to_string(), format!(" for {}", person)),
        None => (agent, String::new()),
    };
    let poss = if agent == "An agent" { "an agent's".to_string() } else { format!("{}'s", agent) };
    let thing = match (&p.learned, &p.check) {
        _ if p.kind == crate::asks::DRAFT => "draft".to_string(),
        (Some(l), _) if !l.file_name.is_empty() => format!("{} file", l.file_name),
        (_, Some(c)) => format!("check of {} {}", c.kind, c.name),
        _ => "proposal".to_string(),
    };
    let (labels, more) = named(changes);
    let list = match labels.len() {
        0 => String::new(),
        1 => labels[0].clone(),
        _ if more > 0 => format!("{} and {} more", labels.join(", "), more),
        n => format!("{} and {}", labels[..n - 1].join(", "), labels[n - 1]),
    };
    if list.is_empty() { format!("{} {}{}", poss, thing, whose) } else { format!("{} {}{}: {}", poss, thing, whose, list) }
}

/// What a proposal changes, from its own texts laid over today's space (any state).
pub fn own_changes(ont: &Ontology, p: &Proposal) -> Vec<Json> {
    own_texts(ont, p).map(|(b, a)| compare_whole(&b, &a)).unwrap_or_default()
}

/// The mark in the list on what the box at the top of its review is about.
const THROUGH: &str = "may let more through";

/// The short card in the list: headline, what it adds, how many questions, and one-word chips.
pub fn card(ont: &Ontology, report: &Report, p: &Proposal, ctx: &Ctx) -> Json {
    let r = review(ont, report, p, ctx);
    let mut chips: Vec<&str> = Vec::new();
    let notes = r["notes"].as_array().cloned().unwrap_or_default();
    if notes.iter().any(|n| n["kind"] == "stale") {
        chips.push("can't accept");
    } else if notes.iter().any(|n| n["kind"] == "replayed") {
        chips.push("changed since");
    }
    if r["errors"].as_array().map(|e| !e.is_empty()).unwrap_or(false) || (!p.ok && p.status == "pending") {
        chips.push("can't accept");
    }
    if r["changes"].as_array().map(|c| c.iter().any(|x| x["op"] == "remove")).unwrap_or(false) {
        chips.push("removes");
    }
    if r["lets_through"].as_array().is_some_and(|l| !l.is_empty()) {
        chips.push(THROUGH);
    }
    if p.status == "replaced" {
        chips.push("replaced");
    }
    chips.dedup();
    let c = &r["counts"];
    let mut line: Vec<String> = Vec::new();
    for (k, w) in [("adds", "Adds"), ("changes", "Changes"), ("removes", "Removes")] {
        if let Some(a) = c[k].as_array().filter(|a| !a.is_empty()) {
            line.push(format!("{} {}", w, a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    // the files and links it adds as evidence (0.4.17): "adds 1 reference"
    if let Some(w) = r["references"]["words"].as_str() {
        line.push(w.to_string());
    }
    let asks = r["questions"].as_array().map(|q| q.iter().filter(|x| x.get("ask").is_some()).count()).unwrap_or(0);
    json!({ "headline": r["headline"], "line": line.join(" · "), "questions": asks, "chips": chips, "agent": r["context"]["agent"], "sender": sender(&p.via), "tally": tally(r["changes"].as_array().map(|v| v.as_slice()).unwrap_or(&[])) })
}

/// The waiting proposals that touch an entity (screen-gaps batch 3): for each, who sent it, how
/// many of its items are about the entity (the entity itself, a guardrail on it or on one of its
/// links, a link from it, an action that takes it, a word for it) and their names, with the review
/// to open. Read from the proposal's own texts, never by compiling the space; a bundle or an import
/// counts when it adds the entity by name.
pub fn waiting_on(all: &[Proposal], entity: &str) -> Vec<Json> {
    let mut out = Vec::new();
    for p in all.iter().filter(|p| p.status == "pending" && p.check.is_none()) {
        // the agent by the name its tool gave ("ChatGPT", "Claude Code"), as History tells them apart
        let who = if big::is_agent(&p.via) { agent_label(&p.via) } else { crate::trust::who_said(&p.via) };
        let who_words = if who == "An agent" { "An agent".to_string() } else { who.clone() };
        if big::large_by_shape(p) {
            if p.names.iter().any(|n| n == entity) {
                out.push(json!({ "id": p.id, "by": who, "changes": Json::Null, "what": [entity], "words": format!("{}'s {} adds {}", who_words, if p.kind == crate::bundle::IMPORT { "import" } else { "bundle" }, entity) }));
            }
            continue;
        }
        let mut what: Vec<String> = Vec::new();
        for (_, after, before) in p.parts() {
            let items = |text: &str| -> Vec<(String, (u64, usize))> { about_items(text, entity) };
            let (a, b) = (items(&after), items(&before));
            for (id, v) in &a {
                if b.iter().find(|(x, _)| x == id).map(|(_, w)| w != v).unwrap_or(true) && !what.contains(id) {
                    what.push(id.clone());
                }
            }
            for (id, _) in &b {
                if !a.iter().any(|(x, _)| x == id) && !what.contains(id) {
                    what.push(id.clone());
                }
            }
        }
        if !what.is_empty() {
            let n = what.len();
            out.push(json!({ "id": p.id, "by": who, "changes": n, "what": what, "words": format!("{} proposed {} to {}", who_words, plural(n, "change"), entity) }));
        }
    }
    out
}

/// The items of one YAML text that are about an entity, each by an id that is the same before and
/// after: `entity:Bag`, `guardrail:BAG-001`, `link:Bag.departs_on`, `action:load_bag`, `word:bag`.
/// Shown by their names. Each comes with a print of what it says (a hash and a length), enough to tell a
/// changed one: never the item itself, so what is remembered stays small (0.4.24's security review: a
/// 100,000-row entity kept whole was 89 MB an entry).
fn about_items(text: &str, entity: &str) -> Vec<(String, (u64, usize))> {
    // each item about it names it whole, as one word of the text (YAML folds a line break into a space), unless a quoted
    // text spells it with escapes: a text with neither has none, and isn't read as YAML (0.4.24)
    if !entity.contains(char::is_whitespace) && !text.contains(entity) && !text.contains('\\') {
        return vec![];
    }
    // the same text asked about the same entity again (describe, asked often, over what waits): as it was answered
    type Asked = std::collections::HashMap<(u64, usize, String), Vec<(String, (u64, usize))>>;
    static ASKED: std::sync::LazyLock<std::sync::Mutex<Asked>> = std::sync::LazyLock::new(Default::default);
    static SEED: std::sync::LazyLock<std::collections::hash_map::RandomState> = std::sync::LazyLock::new(Default::default);
    let print = |t: &str| {
        use std::hash::BuildHasher;
        (SEED.hash_one(t), t.len())
    };
    let key = {
        let (h, n) = print(text);
        (h, n, entity.to_string())
    };
    if let Some(found) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return found.clone();
    }
    let out: Vec<(String, (u64, usize))> = items_about(text, entity)
        .into_iter()
        .map(|(id, item)| {
            let mut said = String::new();
            sorted_text(&item, &mut said);
            (id, print(&said))
        })
        .collect();
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.len() >= 2048 {
        asked.clear();
    }
    asked.insert(key, out.clone());
    out
}

/// A JSON value written with every map's keys in order, so two items that differ only in the order of their
/// keys read the same, as they compare equal (`about_items`' print).
fn sorted_text(v: &Json, out: &mut String) {
    match v {
        Json::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Json::String(k.clone()).to_string());
                out.push(':');
                sorted_text(&m[k], out);
            }
            out.push('}');
        }
        Json::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                sorted_text(x, out);
            }
            out.push(']');
        }
        x => out.push_str(&x.to_string()),
    }
}

/// `about_items`, read.
fn items_about(text: &str, entity: &str) -> Vec<(String, Json)> {
    let Ok(doc) = serde_yaml::from_str::<serde_yaml::Value>(text) else { return vec![] };
    let doc = serde_json::to_value(&doc).unwrap_or(Json::Null);
    let mut items: Vec<&Json> = vec![&doc];
    for list in ["entities", "constraints", "relationships", "actions", "terms"] {
        if let Some(a) = doc.get(list).and_then(|v| v.as_array()) {
            items.extend(a.iter());
        }
    }
    let on = |v: &Json| v.as_str().map(|s| s == entity || s.starts_with(&format!("{}.", entity))).unwrap_or(false);
    let mut out = Vec::new();
    for it in items {
        let s = |k: &str| it.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if it.get("entity").map(|v| v == entity).unwrap_or(false) {
            out.push((entity.to_string(), it.clone()));
        } else if it.get("applies_to").map(on).unwrap_or(false) && it.get("id").is_some() {
            out.push((s("id"), it.clone()));
        } else if it.get("relationship").is_some() && it.get("from").map(|v| v == entity).unwrap_or(false) {
            out.push((format!("{}.{}", entity, s("relationship")), it.clone()));
        } else if it.get("action").is_some() && it.get("inputs").and_then(|i| i.as_object()).map(|i| i.values().any(|v| v == entity)).unwrap_or(false) {
            out.push((s("action"), it.clone()));
        } else if it.get("term").is_some() && it.get("means").map(|v| v == entity).unwrap_or(false) {
            out.push((format!("\"{}\"", s("term")), it.clone()));
        }
    }
    out
}

/// When an error names something only a waiting proposal adds, say so: the agent sends this
/// together with that one, or after a person accepts it. Without `private`, never of one that would
/// add a private definition: the hint would tell a right guess from a made-up name. `scrub` is what the
/// space keeps private today (`private::waits_private`).
pub fn waiting_hint(ont: &Ontology, text: &str, private: bool, scrub: Option<&crate::private::Scrub>) -> Option<String> {
    let said = |p: &Proposal| private || !crate::private::waits_private(p, scrub);
    for p in crate::proposals::waiting(&ont.root).into_iter().filter(|p| p.status == "pending" && p.check.is_none()) {
        // a large one is never compiled again for a hint: the names it was queued with, if any
        if big::large_by_shape(&p) {
            let new = |n: &&String| ont.type_(n).is_none() && !ont.metrics.contains_key(*n) && !ont.sources.contains_key(*n) && !ont.relationships.iter().any(|r| &r.name == *n);
            if let Some(n) = p.names.iter().filter(new).find(|n| word_in(text, n)).filter(|_| said(&p)) {
                return Some(format!("{} is waiting for review in {}; send this together with it (one propose_patch with all the ops), or after a person accepts it.", n, p.id));
            }
            continue;
        }
        let files: Vec<(String, Option<String>)> = p.parts().into_iter().map(|(f, t, _)| (f, Some(t))).collect();
        let Some((after, _)) = overlay(&ont.root, &files) else { continue };
        let mut names: Vec<String> = after.types.keys().filter(|n| ont.type_(n).is_none()).cloned().collect();
        names.extend(after.metrics.keys().filter(|n| !ont.metrics.contains_key(*n)).cloned());
        names.extend(after.sources.keys().filter(|n| !ont.sources.contains_key(*n)).cloned());
        names.extend(after.relationships.iter().filter(|r| !ont.relationships.iter().any(|o| o.qualified() == r.qualified())).map(|r| r.name.clone()));
        if let Some(n) = names.iter().find(|n| word_in(text, n)).filter(|_| said(&p)) {
            return Some(format!("{} is waiting for review in {}; send this together with it (one propose_patch with all the ops), or after a person accepts it.", n, p.id));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::words::*;
    use super::*;

    fn src(filter: &str, measure: &str) -> MetricSource {
        MetricSource { connection: "c".into(), table: "t".into(), filter: filter.into(), measure: measure.into(), ..Default::default() }
    }

    #[test]
    fn area_changes_read_as_sentences() {
        let dir = std::env::temp_dir().join(format!("lorefile-review-areas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\nnamespace: https://shop.example/ns#\nareas:\n  - name: Core\n    entities: [Order]\n  - name: Old\n    entities: []\n  - name: Pipeline\n    entities: [Deal]\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: x\nproperties:\n  order_id: { type: string, key: true, description: x }\n").unwrap();
        std::fs::write(dir.join("types/deal.yaml"), "entity: Deal\ndescription: x\nproperties:\n  deal_id: { type: string, key: true, description: x }\n").unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let said = |ops: Vec<Json>| -> Vec<String> {
            let plan = crate::patch::plan_many(&ont, &ops).unwrap();
            let ov: crate::loader::Overrides = plan.files.iter().map(|(f, t)| (f.clone(), Some(t.clone()))).collect();
            let (after, _) = crate::edit::check_many(&dir, &ov).unwrap();
            compare(&ont, &after).iter().filter_map(|c| c["sentence"].as_str().map(|s| s.to_string())).collect()
        };
        assert_eq!(said(vec![json!({ "op": "add_area", "name": "Sales" })]), vec!["Adds the area Sales."]);
        assert_eq!(said(vec![json!({ "op": "rename_area", "area": "Core", "to": "Sales" })]), vec!["Renames the area Core to Sales (its IRI becomes …/ns#domain.sales)."]);
        assert_eq!(said(vec![json!({ "op": "delete_area", "area": "Old" })]), vec!["Deletes the empty area Old."]);
        assert_eq!(said(vec![json!({ "op": "move_to_area", "type": "Order", "area": "Pipeline" })]), vec!["Moves Order from Core to Pipeline."]);
        assert_eq!(said(vec![json!({ "op": "order_areas", "order": ["Pipeline", "Core", "Old"] })]), vec!["Reorders the areas."]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn metric_recipes_read_as_sentences() {
        assert_eq!(recipe_sentence(&src("refunded = false", "sum(revenue)"), "lines").0, "add up revenue, leaving out lines where refunded is true");
        assert_eq!(recipe_sentence(&src("", "count distinct order_id"), "orders").0, "count the different order_id");
        assert_eq!(recipe_sentence(&src("", "count(distinct order_id)"), "orders").0, "count the different order_id");
        assert_eq!(recipe_sentence(&src("", "count(*)"), "rows").0, "count rows");
        assert_eq!(recipe_sentence(&src("", "count rows"), "orders").0, "count orders");
        assert_eq!(recipe_sentence(&src("", "avg(price)"), "rows").0, "average price");
        assert_eq!(recipe_sentence(&src("region = 'EU'", "sum(x)"), "rows").0, "add up x, only rows where region is EU");
        assert_eq!(recipe_sentence(&src("status != 'void'", "sum(x)"), "rows").0, "add up x, leaving out rows where status is void");
        assert_eq!(recipe_sentence(&src("status in ('paid', 'shipped')", "sum(x)"), "rows").0, "add up x, only rows where status is one of paid, shipped");
        assert_eq!(recipe_sentence(&src("refunded = false and region = 'EU'", "sum(x)"), "lines").0, "add up x, leaving out lines where refunded is true, only lines where region is EU");
        let (s, w) = recipe_sentence(&src("payment_status = 'paid' or total > 5", "sum(x)"), "rows");
        assert!(s.contains("filter as written"), "{}", s);
        assert_eq!(w.as_deref(), Some("where payment_status = 'paid' or total > 5"));
        let (_, w) = recipe_sentence(&src("", "sum(x) / count(*)"), "rows");
        assert_eq!(w.as_deref(), Some("sum(x) / count(*)"), "a measure that is not plain is shown as written");
        assert_eq!(rows_noun(Some("line_id")), "lines");
        assert_eq!(rows_noun(Some("order_id")), "orders");
        assert_eq!(rows_noun(Some("sku")), "rows");
        assert_eq!(rows_noun(None), "rows");
    }

    #[test]
    fn types_rules_and_sources_read_in_words() {
        let p = |k: &str, u: Option<&str>| Property { kind: k.into(), unit: u.map(|s| s.to_string()), ..Default::default() };
        assert_eq!(type_word(&p("number", Some("USD"))), "money (USD)");
        assert_eq!(type_word(&p("number", Some("kg"))), "number (kg)");
        assert_eq!(type_word(&p("integer", None)), "whole number");
        assert_eq!(type_word(&p("boolean", None)), "yes / no");
        assert_eq!(type_word(&p("string", None)), "text");
        assert_eq!(rule_sentence("refunded == false").as_deref(), Some("refunded must be false"));
        assert_eq!(rule_sentence("order.total >= 10").as_deref(), Some("order.total must be at least 10"));
        assert_eq!(rule_sentence("size(x) > 0 && y"), None);
        assert_eq!(source_sentence("from_user", None), "files people give an agent");
        assert_eq!(source_sentence("mcp", Some("meta-ads")), "tools on the meta-ads MCP server");
        assert_eq!(label("PromoSale"), "Promo sale");
        assert_eq!(label("promo_sale_revenue"), "Promo sale revenue");
        assert_eq!(label("SKU"), "SKU");
        assert_eq!(agent_name("agent via MCP (connection \"ChatGPT\", approved 27 Nov)"), "ChatGPT");
        assert_eq!(agent_name("agent via MCP"), "An agent");
    }

    #[test]
    fn history_names_a_named_token_and_nothing_else_reads_as_one() {
        // whose app it is: cut where the server wrote it, whatever the name holds
        for name in ["Sam", "Nikifor Petrov", "Kristofor", "Thor for Life", "for", "For Sale", "O'Brien-for.Real", "B. _for_ C"] {
            for via in [format!("agent via MCP (token \"Claude for work\", made 5 Dec, for {})", name), format!("agent via MCP (connection \"X, for Dana\", approved 27 Nov, for {})", name), format!("agent via API (for {})", name), format!("agent via MCP (token \"c\", made 5 Dec, for {}) as Helper", name)] {
                assert_eq!(person_behind(&via).as_deref(), Some(name), "{}", via);
                assert!(matches!(behind(&via), Behind::Person(n) if n == name), "{}", via);
            }
        }
        for nobody in ["agent via MCP", "agent via MCP (Claude Code)", "agent via MCP (a, for Sam)", "agent via library (x, for Sam)", "agent via MCP (token \"x, for Sam\", made 5 Dec)", "agent via API"] {
            assert!(person_behind(nobody).is_none() && matches!(behind(nobody), Behind::Nobody), "{}", nobody);
        }
        // somebody's, and the name can't be read: refused, not taken for nobody's
        for odd in ["agent via API (for Sam", "agent via API (for )", "agent via MCP (token \"c\", made 5 Dec, for )", "agent via MCP (token \"c\", made 5 Dec, for Sam (2))", "agent via MCP (connection \"c\", approved 5 Dec, for agent Sam)", "agent via MCP (token \"c\", made 5 Dec, for Sam, Priya)"] {
            assert!(person_behind(odd).is_none() && matches!(behind(odd), Behind::Unread), "{}", odd);
        }
        assert!(matches!(behind("agent via MCP (host \"acme-sign-in\") as Sam"), Behind::Verified(n) if n == "Sam"));
        assert!(matches!(behind("Nikifor Petrov via page"), Behind::Person(n) if n == "Nikifor Petrov"));
        assert_eq!(agent_label("agent via MCP (token \"nightly\", made 5 Dec)"), "nightly");
        assert_eq!(agent_label("agent via MCP (connection \"ChatGPT\", approved 27 Nov)"), "ChatGPT");
        assert_eq!(agent_label("agent via MCP (Claude Code)"), "Claude Code");
        // the library's own author line, and a name an agent gave at `initialize`, are never a token's
        assert_eq!(agent_label("agent via library (token nightly)"), "token nightly");
        assert_eq!(agent_label("agent via MCP (token nightly)"), "token nightly");
        assert_eq!(agent_label("agent via MCP (token \"\", made 5 Dec)"), "An agent");
        // a bound caller's tail (#68) changes no agent's name
        assert_eq!(agent_label("agent via MCP (token \"nightly\", made 5 Dec) as Restock bot"), "nightly");
        assert_eq!(agent_label("agent via MCP (connection \"ChatGPT\", approved 27 Nov) as support-agent"), "ChatGPT");
        assert_eq!(agent_label("agent via MCP (Claude Code) as Assistant"), "Claude Code");
        assert_eq!(agent_label("agent via MCP as Assistant"), agent_label("agent via MCP"));
        // a host's sign-in (#73) is named by who verified (its `verified_by`), whoever it verified
        assert_eq!(agent_label("agent via MCP (host \"acme-sign-in\")"), "acme-sign-in");
        assert_eq!(agent_label("agent via MCP (host \"acme-sign-in\") as support-agent"), "acme-sign-in");
        assert_eq!(agent_label("agent via library (host acme)"), "host acme");
    }

    /// 0.4.16, seen live: an app that runs Lorefile connects ChatGPT for a person and signs it in as
    /// `host "sam-via-chatgpt"`. Headlines said "An agent", Needs you "From an agent". The AI app is read back
    /// from the label's `-via-` part, the host's own words; a label that names no app stays as it was.
    #[test]
    fn an_apps_connection_is_named_by_the_ai_app_it_connected() {
        let live = "agent via MCP (host \"sam-via-chatgpt\") as sam at globex.com";
        assert_eq!(host_app(live).as_deref(), Some("ChatGPT"));
        assert_eq!(agent_name(live), "ChatGPT");
        assert_eq!(agent_label(live), "ChatGPT");
        assert_eq!(how_words(live), "asked in a chat with ChatGPT");
        // whose ChatGPT it is, as the sign-in gives it where People isn't at hand (0.4.21)
        assert_eq!(sender(live), json!({ "name": "ChatGPT for sam at globex.com", "how": "an AI connection" }));
        assert_eq!(host_app("agent via MCP (host \"jane.doe-via-claude-code\") as jane.doe at acme.com").as_deref(), Some("Claude Code"));
        // no app Lorefile knows in the label (a word that could be a person's name, or no app at all): as before
        for (via, label) in [("agent via MCP (host \"acme-sign-in\")", "acme-sign-in"), ("agent via MCP (host \"sam-via-agent-token\") as workspace token", "sam-via-agent-token"), ("agent via MCP (host \"someone-via-an-ai-app\")", "someone-via-an-ai-app"), ("agent via MCP (host \"x-via-priya\")", "x-via-priya"), ("agent via MCP (host \"okta-via-sso\")", "okta-via-sso")] {
            assert_eq!(host_app(via), None, "{}", via);
            assert_eq!(agent_label(via), label, "{}", via);
            assert_eq!(agent_name(via), "An agent", "{}", via);
        }
        // only a host's label is read so: an agent's own name never is, nor a token's
        assert_eq!(host_app("agent via MCP (sam-via-chatgpt)"), None);
        assert_eq!(host_app("agent via MCP (token \"sam-via-chatgpt\", made 5 Dec)"), None);
        // the other senders, as a card says them
        assert_eq!(sender("agent via MCP (connection \"ChatGPT\", approved 27 Nov)"), json!({ "name": "ChatGPT", "how": "an AI connection" }));
        assert_eq!(sender("agent via MCP (token \"Claude\", made 5 Dec, for Sam)"), json!({ "name": "Claude for Sam", "how": "an AI app" }));
        assert_eq!(sender("agent via MCP (Claude Code)"), json!({ "name": "Claude Code", "how": "" }));
        assert_eq!(sender("Sam via page"), json!({ "name": "Sam", "how": "" }));
    }

    /// One set of words for who made a save, everywhere (0.4.21): the spec's table, row by row.
    #[test]
    fn who_for_says_the_app_and_the_person_in_plain_words() {
        let names = vec!["Priya Shah".to_string(), "Sam Lee".to_string(), "Growth team".to_string()];
        let host = "agent via MCP (host \"priyashah-via-chatgpt\") as priyashah at harborpine.example";
        assert_eq!(who_for(host, &names), "ChatGPT for Priya Shah");
        assert_eq!(who_for_unsure(host, &names).1, None);
        assert_eq!(who_for("agent via MCP (connection \"ChatGPT\", approved 27 Nov, for Sam Lee)", &names), "ChatGPT for Sam Lee");
        assert_eq!(who_for("agent via MCP (token \"Claude\", made 5 Dec, for Sam Lee)", &names), "Claude for Sam Lee");
        assert_eq!(who_for("agent via MCP (Claude Code)", &names), "Claude Code");
        assert_eq!(who_for("agent via MCP (host \"priyashah-via-notes-bot\") as priyashah at harborpine.example", &names), "An AI app for Priya Shah");
        assert_eq!(who_for("Priya Shah via page", &names), "Priya Shah");
        // a sign-in nobody's full name spells: as the sign-in gives it, and the page asks "Which person is this?"
        let (w, unsure) = who_for_unsure("agent via MCP (host \"sam-via-chatgpt\") as samlee2 at globex.example", &names);
        assert_eq!((w.as_str(), unsure.as_deref()), ("ChatGPT for samlee2 at globex.example", Some("samlee2 at globex.example")));
        // no git name, no label: never `host--` or `-via-` in the words
        for via in [host, "agent via MCP (host \"priyashah-via-notes-bot\") as priyashah at harborpine.example"] {
            let w = who_for(via, &names);
            assert!(!w.contains("-via-") && !w.contains("host--"), "{}", w);
        }
        // said where People wasn't at hand, then tied once it is
        assert_eq!(tie_who(&who_for(host, &[]), &names), "ChatGPT for Priya Shah");
        assert_eq!(tie_who("ChatGPT for someone at nowhere.example", &names), "ChatGPT for someone at nowhere.example");
        let mut lanes = json!([{ "who": who_for(host, &[]), "steps": [{ "who": who_for(host, &[]) }] }]);
        tie_all(&mut lanes, &names);
        assert_eq!(lanes, json!([{ "who": "ChatGPT for Priya Shah", "steps": [{ "who": "ChatGPT for Priya Shah" }] }]));
        // the login token's bound caller (" as Assistant", #68) is not a person: said alone, as before
        assert_eq!(who_for("agent via MCP (Claude Code) as Assistant", &names), "Claude Code");
        // a look-alike sign-in among those named: neither is tied to Priya Shah (0.4.21 review)
        let evil = "agent via MCP (host \"priya-via-chatgpt\") as priya.shah at evil.example";
        let mut both = json!([{ "who": who_for(host, &[]) }, { "who": who_for(evil, &[]) }]);
        let mut seen = names.clone();
        add_signins(&both, &mut seen);
        tie_all(&mut both, &seen);
        assert_eq!(both, json!([{ "who": "ChatGPT for priyashah at harborpine.example" }, { "who": "ChatGPT for priya.shah at evil.example" }]));
    }

    /// 0.4.16: a suggestion of several changes is headlined by one rule, who, how many and what about; the first
    /// removal is never its headline. One change still says what it does.
    #[test]
    fn several_changes_are_headlined_by_one_rule_and_one_by_what_it_does() {
        let p = Proposal { via: "agent via MCP (host \"sam-via-chatgpt\") as sam at globex.com".into(), ..Default::default() };
        let c = |kind: &str, op: &str, label: &str| json!({ "kind": kind, "op": op, "label": label });
        let several = [c("link", "remove", "Business revenue daily defined by contract Marketing data contract"), c("entity", "change", "Media spend daily"), c("entity", "change", "Business revenue daily"), c("link", "remove", "Media spend daily defined by contract Marketing data contract")];
        assert_eq!(headline(&p, &several), "ChatGPT suggests 4 changes, including 2 removals: Media spend daily, Business revenue daily, Business revenue daily defined by contract Marketing data contract, …");
        assert_eq!(headline(&p, &several[1..3]), "ChatGPT suggests 2 changes: Media spend daily, Business revenue daily");
        let renamed = [json!({ "kind": "entity", "op": "rename", "from": "Order", "name": "Purchase", "label": "Purchase" }), c("link", "remove", "Order placed by Customer"), c("entity", "change", "Customer")];
        assert_eq!(headline(&p, &renamed), "ChatGPT wants to rename Order to Purchase, with 2 other changes");
        assert_eq!(headline(&p, &several[..1]), "ChatGPT wants to remove Business revenue daily defined by contract Marketing data contract");
        let t = tally(&several);
        assert_eq!((t["changes"].as_u64(), t["removes"].as_u64()), (Some(4), Some(2)), "{}", t);
    }

    /// A space in a temp folder, loaded; `more` lays texts over it (`None` deletes).
    fn space(tag: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lorefile-review-unit-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: t\nformat: 5\nareas:\n  - name: Core\n    entities: []\n").unwrap();
        for (f, t) in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        dir
    }

    fn load(dir: &Path, over: &[(&str, Option<&str>)]) -> (Ontology, Report) {
        overlay(dir, &over.iter().map(|(f, t)| (f.to_string(), t.map(|x| x.to_string()))).collect::<Vec<_>>()).unwrap()
    }

    const ORDER: &str = "# One checkout.\n# Kept by the shop team.\nentity: Order\ndescription: One checkout.\nproperties:\n  # the key\n  order_id: { type: string, key: true, description: The order number. }\n  total: { type: number, unit: USD, description: What was paid. }\n  coupon: { type: string, description: The coupon used. }\n";

    #[test]
    fn a_whole_file_rewrite_reads_as_three_column_changes_and_the_comments_it_drops() {
        let dir = space("rewrite", &[("types/order.yaml", ORDER)]);
        let after_text = "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n  total: { type: number, unit: USD, description: What the customer paid after discounts. }\n  gift_wrap: { type: boolean, description: True when gift-wrapped. }\n";
        let (before, _) = load(&dir, &[]);
        let (after, _) = load(&dir, &[("types/order.yaml", Some(after_text))]);
        let c = compare(&before, &after);
        assert_eq!(c.len(), 1, "{:?}", c);
        let fields = c[0]["fields"].as_array().unwrap();
        let ops: Vec<(&str, &str)> = fields.iter().map(|f| (f["op"].as_str().unwrap(), f["name"].as_str().unwrap())).collect();
        assert_eq!(ops.len(), 3, "{:?}", ops);
        assert!(ops.contains(&("add", "gift_wrap")) && ops.contains(&("remove", "coupon")) && ops.contains(&("change", "total")), "{:?}", ops);
        assert_eq!(c[0]["summary"], "1 field added, 1 field changed, 1 field removed");
        assert_eq!(comments_lost(ORDER, after_text), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_read_as_renames_and_removals_list_what_uses_them() {
        let link = "entity: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true }\nrelationships:\n  places: { to: Order, cardinality: one-to-many }\n";
        let dir = space("rename", &[("types/order.yaml", ORDER), ("types/customer.yaml", link), ("glossary.yaml", "terms:\n  - term: basket\n    means: Order\n")]);
        let (before, _) = load(&dir, &[]);
        // Order renamed Purchase, with the link and the word following it
        let purchase = ORDER.replace("entity: Order", "entity: Purchase");
        let (after, _) = load(&dir, &[("types/order.yaml", None), ("types/purchase.yaml", Some(&purchase)), ("types/customer.yaml", Some(&link.replace("to: Order", "to: Purchase"))), ("glossary.yaml", Some("terms:\n  - term: basket\n    means: Purchase\n"))]);
        let c = compare(&before, &after);
        let renames: Vec<&Json> = c.iter().filter(|x| x["op"] == "rename").collect();
        assert_eq!(renames.len(), 1, "{:?}", c);
        assert_eq!((renames[0]["from"].as_str(), renames[0]["name"].as_str()), (Some("Order"), Some("Purchase")));
        assert!(!c.iter().any(|x| x["op"] == "remove" || (x["kind"] == "entity" && x["op"] == "add")), "not a removal and an addition: {:?}", c);
        // a rename reads as one, and says how many other changes the review lists with it (0.4.16)
        let h = headline(&Proposal::default(), &c);
        assert_eq!(h, if c.len() == 1 { "An agent wants to rename Order to Purchase".to_string() } else { format!("An agent wants to rename Order to Purchase, with {}", plural(c.len() - 1, "other change")) });
        // a column with the same type and description under a new name
        let renamed_col = ORDER.replace("coupon: { type: string", "promo: { type: string");
        let (after, _) = load(&dir, &[("types/order.yaml", Some(&renamed_col))]);
        let c = compare(&before, &after);
        assert_eq!(c[0]["fields"][0]["sentence"], "looks like a rename of coupon → promo", "{:?}", c);
        // a removal lists the link, the word and a number whose recipe names it
        let metrics = "metrics:\n  - metric: coupon_orders\n    description: Orders with a coupon.\n    owner: growth\n    source: { connection: shop, table: orders, filter: \"coupon is not null\", measure: count(*) }\n";
        let dir2 = space("remove", &[("types/order.yaml", &ORDER.replace("properties:", "source: { connection: shop, table: orders, key: order_id }\nproperties:")), ("types/customer.yaml", link), ("glossary.yaml", "terms:\n  - term: basket\n    means: Order\n"), ("sources/shop.yaml", "connection: shop\nkind: bigquery\n"), ("logic/metrics.yaml", metrics)]);
        let (before, _) = load(&dir2, &[]);
        let (after, _) = load(&dir2, &[("types/order.yaml", None)]);
        let c = compare(&before, &after);
        let gone = c.iter().find(|x| x["kind"] == "entity" && x["op"] == "remove").unwrap();
        let uses: Vec<&str> = gone["uses"].as_array().unwrap().iter().filter_map(|u| u.as_str()).collect();
        assert!(uses.iter().any(|u| u.contains("link places")) && uses.iter().any(|u| u.contains("\"basket\"")) && uses.iter().any(|u| u.contains("metric coupon_orders")), "{:?}", uses);
        let (after, _) = load(&dir2, &[("types/order.yaml", Some(&ORDER.replace("properties:", "source: { connection: shop, table: orders, key: order_id }\nproperties:").replace("  coupon: { type: string, description: The coupon used. }\n", "")))]);
        let c = compare(&before, &after);
        let col = c[0]["fields"].as_array().unwrap().iter().find(|f| f["op"] == "remove").unwrap();
        assert!(col["uses"][0].as_str().unwrap().contains("coupon_orders"), "a metric whose filter names a removed column: {:?}", col);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn only_the_warnings_a_proposal_adds_are_asked() {
        let dir = space("warnings", &[("types/order.yaml", "entity: Order\nproperties:\n  order_id: { type: string, key: true }\n"), ("sources/shop.yaml", "connection: shop\nkind: bigquery\n")]);
        let (before, rb) = load(&dir, &[]);
        assert!(rb.diags.iter().any(|d| d.code == "W101"), "the space already has a warning of its own");
        let m = "metrics:\n  - metric: paid_orders\n    description: Paid orders.\n    source: { connection: shop, table: orders, measure: count(*) }\n";
        let (after, ra) = load(&dir, &[("logic/metrics.yaml", Some(m))]);
        let p = Proposal::default();
        let (qs, errors, other) = questions(&rb, &after, &ra, &p);
        assert!(errors.is_empty());
        assert_eq!(qs.len(), 1, "{:?}", qs);
        assert_eq!((qs[0]["code"].as_str(), qs[0]["ask"].as_str()), (Some("W109"), Some("Who decides what Paid orders means?")));
        assert_eq!(qs[0]["fix"], json!({ "op": "set_metric", "metric": "paid_orders", "field": "owner" }));
        assert_eq!(other, OldWarnings { fixes: 0, left: 1, after: 2 }, "the space's own warning is counted, not asked");
        assert_eq!(other.line().as_deref(), Some("Leaves 1 warning it didn't cause."));
        let ok = fix_op(&json!({ "op": "set_metric", "metric": "paid_orders", "owner": "growth" }), &qs, &after);
        assert!(ok.is_ok(), "{:?}", ok);
        assert!(fix_op(&json!({ "op": "set_metric", "metric": "paid_orders", "description": "x" }), &qs, &after).is_err(), "only what was asked");
        assert!(fix_op(&json!({ "op": "set_type_description", "type": "Order", "description": "x" }), &qs, &after).is_err(), "W101 on Order was the space's own");
        let _ = before;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_suggestion_that_fixes_the_space_s_warnings_says_so() {
        // 0.4.19: a suggestion that fixed both of the space's warnings said "2 other warnings this proposal
        // did not cause"; it now says what it fixes and what is left after it
        let order = "entity: Order\nproperties:\n  order_id: { type: string, key: true }\n";
        let dir = space("fixes", &[("types/order.yaml", order), ("types/shop.yaml", "entity: Shop\nproperties:\n  shop_id: { type: string, key: true }\n"), ("sources/shop.yaml", "connection: shop\nkind: bigquery\n")]);
        let (_, rb) = load(&dir, &[]);
        let had = rb.diags.iter().filter(|d| d.level == Level::Warning).count();
        assert!(had >= 2, "{:?}", rb.diags);
        let described = "entity: Order\ndescription: One order a customer placed.\nproperties:\n  order_id: { type: string, key: true }\n";
        let (after, ra) = load(&dir, &[("types/order.yaml", Some(described))]);
        let (_, _, w) = questions(&rb, &after, &ra, &Proposal::default());
        assert_eq!((w.fixes, w.left, w.after), (1, had - 1, had - 1), "{:?}", ra.diags);
        assert_eq!(w.line(), Some(format!("Fixes 1 of your {}. After this: {}.", plural(had, "warning"), plural(had - 1, "warning"))));
        let _ = std::fs::remove_dir_all(&dir);
        // the words, each way
        assert_eq!(OldWarnings { fixes: 2, left: 0, after: 0 }.line().as_deref(), Some("Fixes your 2 warnings. After this: 0 warnings."));
        assert_eq!(OldWarnings { fixes: 2, left: 1, after: 1 }.line().as_deref(), Some("Fixes 2 of your 3 warnings. After this: 1 warning."));
        assert_eq!(OldWarnings { fixes: 0, left: 1, after: 1 }.line().as_deref(), Some("Leaves 1 warning it didn't cause."));
        assert_eq!(OldWarnings { fixes: 0, left: 0, after: 3 }.line(), None, "what it adds is asked, not said here");
    }

    #[test]
    fn a_picture_card_says_what_changes_in_words() {
        // 0.4.19: a card said "~ changed" and nothing of what
        let before = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\n  budget: string\n  pilot: string\ninstances:\n  - client_id: harbor-pine\n    budget: \"Open: who approves the budget\"\n    pilot: \"Open. Which channel goes first.\"\n";
        let after = "entity: Client\nproperties:\n  client_id: { type: string, key: true }\n  budget: string\n  pilot: string\n  impressions: { type: integer, description: Times an ad was shown. }\n  reach: { type: integer, description: People who saw it. }\ninstances:\n  - client_id: harbor-pine\n    decided:\n      - { by: Priya Shah, at: 2026-12-15, statement: Who approves the budget?, status: open }\n      - { by: Priya Shah, at: 2026-12-15, statement: Which channel goes first?, status: open }\n      - { by: Priya Shah, at: 2026-12-15, statement: Which market goes first?, status: open }\n";
        let dir = space("card-words", &[("types/client.yaml", before)]);
        let (m, _) = load(&dir, &[]);
        let (a, _) = load(&dir, &[("types/client.yaml", Some(after))]);
        let c = compare(&m, &a);
        let client = c.iter().find(|x| x["kind"] == "entity" && x["name"] == "Client").unwrap();
        let g = super::picture::gained(&m, &a);
        let words = super::picture::card_words(&m, &a, client, g.get("Client").map(|v| v.as_slice()).unwrap_or(&[]));
        assert_eq!(words, vec!["+ 2 fields: impressions, reach".to_string(), "2 notes became 3 questions".to_string()], "{:?}", client);
        // notes dropped with no question asked are said (0.4.19 review), and questions on another row are not paired
        let dropped = after.replace("    decided:\n      - { by: Priya Shah, at: 2026-12-15, statement: Who approves the budget?, status: open }\n      - { by: Priya Shah, at: 2026-12-15, statement: Which channel goes first?, status: open }\n      - { by: Priya Shah, at: 2026-12-15, statement: Which market goes first?, status: open }\n", "  - client_id: fennel\n    decided:\n      - { by: Priya Shah, at: 2026-12-15, statement: Which market goes first?, status: open }\n");
        let (a2, _) = load(&dir, &[("types/client.yaml", Some(&dropped))]);
        let c2 = compare(&m, &a2);
        let client2 = c2.iter().find(|x| x["kind"] == "entity" && x["name"] == "Client").unwrap();
        let g2 = super::picture::gained(&m, &a2);
        let words = super::picture::card_words(&m, &a2, client2, g2.get("Client").map(|v| v.as_slice()).unwrap_or(&[]));
        assert!(words.contains(&"2 notes removed, no question asked".to_string()) && words.contains(&"+ 1 open question".to_string()), "{:?}", words);
        // a note reworded into what is known is gone; one still reading open is not
        let reworded = before.replace("\"Open. Which channel goes first.\"", "\"Open: which channel, Meta or search?\"").replace("\"Open: who approves the budget\"", "\"Sam Lee approves the budget.\"");
        let (a3, _) = load(&dir, &[("types/client.yaml", Some(&reworded))]);
        let c3 = compare(&m, &a3);
        let client3 = c3.iter().find(|x| x["kind"] == "entity" && x["name"] == "Client").unwrap();
        let words = super::picture::card_words(&m, &a3, client3, &[]);
        assert_eq!(words, vec!["1 note removed, no question asked".to_string()], "{:?}", client3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comments_are_counted_and_fingerprints_ignore_order() {
        assert_eq!(comments_lost("# a\n# b\nx: 1\n  # c\n", "x: 1\n"), 3);
        assert_eq!(comments_lost("x: 1\n", "# new\nx: 1\n"), 0);
        let a = vec![("a".to_string(), "1".to_string()), ("b".to_string(), "2".to_string())];
        let b = vec![("b".to_string(), "2".to_string()), ("a".to_string(), "1".to_string())];
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&[("a".to_string(), "1 ".to_string())]));
    }
}

#[cfg(test)]
mod about_items_tests {
    use super::about_items;

    /// 0.4.24's security review: an item is told changed by its print, never kept whole, and an item whose keys are
    /// only in another order reads as the same, as it compared equal before.
    #[test]
    fn an_item_is_told_changed_by_its_print_and_key_order_does_not_count() {
        let before = "entity: Gate\ndescription: A gate at Harbor & Pine.\nproperties:\n  code: { type: string, key: true }\n";
        let reordered = "description: A gate at Harbor & Pine.\nentity: Gate\nproperties:\n  code: { key: true, type: string }\n";
        let changed = "entity: Gate\ndescription: A door at Harbor & Pine.\nproperties:\n  code: { type: string, key: true }\n";
        let (a, b, c) = (about_items(before, "Gate"), about_items(reordered, "Gate"), about_items(changed, "Gate"));
        assert_eq!(a.len(), 1);
        assert_eq!(a, b, "the same item, its keys in another order");
        assert_ne!(a, c, "a changed description");
        assert_eq!(a, about_items(before, "Gate"), "asked again, answered as before");
    }
}
