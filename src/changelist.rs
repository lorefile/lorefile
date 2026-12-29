//! What a change does, as a list a person can read at a glance (0.4.38, experimental;
//! specs/2026-12-29-spaces-pr-view-and-advice.md, item 4): the counts, then for sources a small picture (source, its
//! tables, the entity each fills), then short groups of what was added, changed and taken out. One shape for a save's
//! answer and its chat card, the Publish screen, History and Needs you, in place of one sentence joined with "; ".
//!
//! `of` builds it from `review::compare_whole`'s rows, so a definition is listed once however much of it changed. What
//! the caller may not read (`hide`) is neither named nor counted. An entity the picture shows is not listed again below.
//! A list longer than `Cut` allows keeps its `total`, and whoever draws it says how many more there are.

use crate::ontology::Ontology;
use crate::private::{Kind as P, PrivateSet};
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::HashMap;

/// How much of each list is sent: an AI's answer is short, the page folds for itself.
#[derive(Clone, Copy)]
pub struct Cut {
    pub sources: usize,
    pub tables: usize,
    pub items: usize,
}

/// For a save's answer and its card.
pub const ANSWER: Cut = Cut { sources: 4, tables: 5, items: 6 };
/// For the page.
pub const PAGE: Cut = Cut { sources: 50, tables: 200, items: 200 };

/// How long what an item says of itself is, at most.
const SAYS_MAX: usize = 120;
/// How many counts the first line holds: the rest are one "and more".
const COUNTS_MAX: usize = 6;

/// The kinds in the order a person reads a new area, with their words for one and for many. Any other kind
/// `compare_whole` gives (the space itself, the policy, people, what stops being private) comes first, by its label.
const KINDS: [(&str, &str, &str); 10] = [
    ("area", "area", "areas"),
    ("entity", "entity", "entities"),
    ("field_set", "field set", "field sets"),
    ("link", "link", "links"),
    ("metric", "metric", "metrics"),
    ("rule", "guardrail", "guardrails"),
    ("action", "action", "actions"),
    ("function", "function", "functions"),
    ("source", "source", "sources"),
    ("word", "word", "words"),
];

fn s<'j>(v: &'j Json, key: &str) -> &'j str {
    v[key].as_str().unwrap_or("")
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", crate::ontology::grouped(n), if n == 1 { one } else { many })
}

fn private_kind(kind: &str) -> Option<P> {
    Some(match kind {
        "entity" => P::Entity,
        "link" => P::Link,
        "rule" => P::Guardrail,
        "action" => P::Action,
        "metric" => P::Metric,
        "function" => P::Function,
        "source" => P::Source,
        "word" => P::Word,
        "area" => P::Area,
        "field_set" => P::FieldSet,
        _ => return None,
    })
}

/// One line of plain text, cut at a word.
fn short(text: &str) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= SAYS_MAX {
        return t;
    }
    let head: String = t.chars().take(SAYS_MAX).collect();
    format!("{}…", head.rsplit_once(' ').map(|(h, _)| h).unwrap_or(&head).trim_end_matches([',', ';', ':', '.']))
}

/// One table an entity started or stopped reading, or reads now that its binding changed.
struct Table {
    table: String,
    entity: String,
    op: &'static str,
}

/// The list for `changes` (`review::compare_whole(before, after)`), with the save's own `title` when it has one. `null`
/// when nothing a caller may read changed. `hide`: the definitions it may not read, in the space before or after.
pub fn of(before: &Ontology, after: &Ontology, changes: &[Json], title: Option<&str>, hide: Option<&PrivateSet>, cut: Cut) -> Json {
    let hidden = |kind: &str, name: &str| hide.is_some_and(|h| private_kind(kind).is_some_and(|k| h.is_private(k, name)));
    let rows: Vec<&Json> = changes.iter().filter(|c| !hidden(s(c, "kind"), s(c, "name")) && !hidden(s(c, "kind"), s(c, "from"))).collect();

    // the tables each source fills entities from, where this change added, moved or removed the binding
    let mut tables: IndexMap<String, Vec<Table>> = IndexMap::new();
    let mut drawn: Vec<String> = Vec::new();
    let bound = |o: &Ontology, name: &str| o.types.get(name).and_then(|t| t.source.as_ref()).map(|b| (b.connection.clone(), b.table.trim().to_string()));
    for c in rows.iter().filter(|c| s(c, "kind") == "entity") {
        let (op, name) = (s(c, "op"), s(c, "name"));
        let was = bound(before, if op == "rename" { s(c, "from") } else { name });
        let now = bound(after, name);
        if was == now {
            continue;
        }
        if let Some((source, table)) = now.filter(|(src, _)| !hidden("source", src)) {
            tables.entry(source).or_default().push(Table { table, entity: name.to_string(), op: if was.is_some() { "change" } else { "add" } });
            // listed once: what the picture shows of a new entity is not said again under "new entities"
            if op == "add" {
                drawn.push(name.to_string());
            }
        } else if let Some((source, table)) = was.filter(|(src, _)| !hidden("source", src) && op != "remove") {
            tables.entry(source).or_default().push(Table { table, entity: name.to_string(), op: "remove" });
        }
    }
    let connected: usize = tables.values().flatten().filter(|t| t.op == "add").count();

    // the counts: what is new, then what changed, then what goes
    let of_op = |c: &Json, op: &str| s(c, "op") == op || (op == "change" && s(c, "op") == "rename");
    let n = |kind: &str, op: &str| rows.iter().filter(|c| s(c, "kind") == kind && of_op(c, op)).count();
    let mut counts: Vec<String> = Vec::new();
    for kind in ["source", "entity"] {
        let (_, one, many) = KINDS.iter().find(|k| k.0 == kind).copied().unwrap_or(("", "", ""));
        if n(kind, "add") > 0 {
            counts.push(count(n(kind, "add"), one, many));
        }
    }
    if connected > 0 {
        counts.push(format!("{} connected", count(connected, "table", "tables")));
    }
    for (kind, one, many) in KINDS.iter().filter(|k| k.0 != "source" && k.0 != "entity") {
        if n(kind, "add") > 0 {
            counts.push(count(n(kind, "add"), one, many));
        }
    }
    for (op, word) in [("change", "changed"), ("remove", "taken out")] {
        for (kind, one, many) in KINDS {
            if n(kind, op) > 0 {
                counts.push(format!("{} {}", count(n(kind, op), one, many), word));
            }
        }
    }
    // the space itself, its policy, its people, what stops being private: rare, and first when there
    let other: Vec<&&Json> = rows.iter().filter(|c| !KINDS.iter().any(|k| k.0 == s(c, "kind"))).collect();
    // the space's own words are said below when something else is counted, never first
    let alone = counts.is_empty();
    for c in other.iter().rev().filter(|c| alone || s(c, "kind") != "space") {
        counts.insert(0, if s(c, "kind") == "private" { format!("{} no longer private", s(c, "label")) } else { format!("{} changed", s(c, "label")) });
    }
    if counts.is_empty() {
        return Json::Null;
    }
    if counts.len() > COUNTS_MAX {
        counts.truncate(COUNTS_MAX);
        counts.push("and more".into());
    }

    // each source with its tables, in the order the space lists them; a changed one nothing new reads is a group's
    let mut sources: Vec<Json> = Vec::new();
    let new_source = |name: &str| rows.iter().any(|c| s(c, "kind") == "source" && s(c, "name") == name && s(c, "op") == "add");
    let mut names: Vec<String> = after.sources.keys().filter(|n| tables.contains_key(*n) || (new_source(n) && !hidden("source", n))).cloned().collect();
    names.extend(tables.keys().filter(|n| !after.sources.contains_key(*n)).cloned());
    let sources_total = names.len();
    for name in names.iter().take(cut.sources) {
        let def = after.sources.get(name).or_else(|| before.sources.get(name));
        let list = tables.get(name).map(Vec::as_slice).unwrap_or_default();
        let mut j = json!({ "name": name, "op": if new_source(name) { "add" } else { "" } });
        if let Some(d) = def.filter(|d| !d.kind.trim().is_empty()) {
            j["kind"] = json!(system_words(&d.kind));
        }
        j["tables"] = json!(list.iter().take(cut.tables).map(|t| json!({ "table": t.table, "entity": t.entity, "op": t.op })).collect::<Vec<_>>());
        j["total"] = json!(list.len());
        sources.push(j);
    }

    let asked = if rows.iter().any(|c| s(c, "op") == "change") { asked_since(before, after, hide) } else { HashMap::new() };
    let mut groups: Vec<Json> = Vec::new();
    for c in &other {
        groups.push(json!({ "kind": s(c, "kind"), "op": s(c, "op"), "words": s(c, "label"), "total": 1, "items": [item(before, after, c, &asked)] }));
    }
    for (op, words) in [("add", "new"), ("change", "changed"), ("remove", "taken out")] {
        for (kind, one, many) in KINDS {
            let list: Vec<&&Json> = rows
                .iter()
                .filter(|c| s(c, "kind") == kind && of_op(c, op))
                // in the picture already
                .filter(|c| !(op == "add" && ((kind == "entity" && drawn.iter().any(|d| d == s(c, "name"))) || kind == "source")))
                .collect();
            if list.is_empty() {
                continue;
            }
            let more = op == "add" && kind == "entity" && !drawn.is_empty();
            let noun = if list.len() == 1 { one } else { many };
            let n = crate::ontology::grouped(list.len());
            let said = match op {
                "add" if more => format!("{} more new {}", n, noun),
                "add" => format!("{} {} {}", n, words, noun),
                _ => format!("{} {} {}", n, noun, words),
            };
            groups.push(json!({ "kind": kind, "op": op, "words": said, "total": list.len(), "items": list.iter().take(cut.items).map(|c| item(before, after, c, &asked)).collect::<Vec<_>>() }));
        }
    }

    let mut j = json!({ "line": capital(&counts.join(" · ")) });
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        j["title"] = json!(t);
    }
    if !sources.is_empty() {
        j["sources"] = json!(sources);
        j["sources_total"] = json!(sources_total);
    }
    if !groups.is_empty() {
        j["groups"] = json!(groups);
    }
    j
}

/// One definition's line: its name, its area, and what changed of it in a few words.
fn item(before: &Ontology, after: &Ontology, c: &Json, asked: &HashMap<String, (usize, usize)>) -> Json {
    let (kind, name, op) = (s(c, "kind"), s(c, "name"), s(c, "op"));
    let mut j = json!({ "name": if name.is_empty() { s(c, "label") } else { name } });
    // a link's and a guardrail's name is not what a person reads; the others go by their name, as the picture does
    let label = s(c, "label");
    if matches!(kind, "link" | "rule") && !label.is_empty() && label != name {
        j["label"] = json!(label);
    }
    let here = if op == "remove" { before } else { after };
    let area = crate::review::big::areas_of_thing(here, kind, name).into_iter().next().filter(|a| a != "Other");
    if let Some(a) = area.filter(|_| kind != "area") {
        j["area"] = json!(a);
    }
    if op == "rename" {
        j["says"] = json!(format!("was {}", s(c, "from")));
    } else if op == "change" {
        let says = said_of(c, asked);
        if !says.is_empty() {
            j["says"] = json!(short(&says));
        }
    } else if let Some(n) = c["rows_written"].as_u64().filter(|n| op == "add" && *n > 0) {
        j["says"] = json!(count(n as usize, "row written", "rows written"));
    }
    j
}

/// What changed of a definition, in a few words: the review's, with its questions and decisions counted and its rows said
/// once. `asked`: the questions and decisions the change adds, by the definition each is on.
fn said_of(c: &Json, asked: &HashMap<String, (usize, usize)>) -> String {
    let rows = c["rows_written"].as_u64().unwrap_or(0) > 0;
    let mut parts: Vec<String> = Vec::new();
    match s(c, "summary").strip_suffix(" changed") {
        // "1 row written, its rows, decided and owner changed": what is counted first, then the names of what changed
        Some(body) if !body.rsplit([',', ' ']).any(|w| w == "more") => {
            let pieces: Vec<&str> = body.split(", ").flat_map(|p| p.split(" and ")).filter(|p| !p.is_empty()).collect();
            let counted = |p: &str| p.starts_with(|x: char| x.is_ascii_digit()) || p == "described differently" || p.starts_with("moves from ");
            let (n, names): (Vec<&str>, Vec<&str>) = pieces.iter().partition(|p| counted(p));
            // "1 field changed" ends with its own word
            let own = pieces.last().is_some_and(|p| counted(p));
            parts.extend(n.iter().enumerate().map(|(i, p)| if own && i + 1 == n.len() { format!("{} changed", p) } else { p.to_string() }));
            let left: Vec<&str> = names.into_iter().filter(|p| *p != "decided" && !(rows && *p == "its rows")).collect();
            match left.as_slice() {
                [] => {}
                [one] => parts.push(format!("{} changed", one)),
                [all @ .., last] => parts.push(format!("{} and {} changed", all.join(", "), last)),
            }
        }
        _ => parts.extend(s(c, "summary").split(", ").filter(|p| !p.is_empty()).map(str::to_string)),
    }
    let (questions, decisions) = asked.get(s(c, "name")).copied().unwrap_or_default();
    for (n, one, many) in [(questions, "question asked", "questions asked"), (decisions, "decision", "decisions")] {
        if n > 0 {
            parts.push(count(n, one, many));
        }
    }
    if parts.is_empty() && !s(c, "summary").is_empty() {
        parts.push("its decisions changed".into());
    }
    parts.join(", ")
}

/// The open questions and the decisions `after` has that `before` hasn't, counted by the definition each is on; one on a
/// field or a link this caller may not read isn't counted.
fn asked_since(before: &Ontology, after: &Ontology, hide: Option<&PrivateSet>) -> HashMap<String, (usize, usize)> {
    let was: std::collections::HashSet<(String, String, String)> = crate::decisions::all(before).into_iter().map(|r| (r.name, r.status, r.statement)).collect();
    let mut out: HashMap<String, (usize, usize)> = HashMap::new();
    let hidden = |on: &str, name: &str| hide.is_some_and(|h| match on {
        "field" => h.is_private(P::Field, name),
        "link" => h.is_private(P::Link, name),
        _ => false,
    });
    for r in crate::decisions::all(after).into_iter().filter(|r| !hidden(r.on, &r.name)) {
        let open = r.status == "open";
        let on = r.open.clone();
        if !was.contains(&(r.name, r.status, r.statement)) {
            let n = out.entry(on).or_default();
            if open {
                n.0 += 1;
            } else {
                n.1 += 1;
            }
        }
    }
    out
}

/// What a warning is about, for one and for many, where its count and the names say the rest.
const TO_FIX: [(&[&str], &str, &str); 12] = [
    (&["W199"], "entity lists where data lives as notes", "entities list where data lives as notes"),
    (&["W173"], "entity keeps where its data lives as text", "entities keep where their data lives as text"),
    (&["W171", "W103"], "entity has no key", "entities have no key"),
    (&["W115", "W116", "W117", "W180"], "thing may already be here", "things may already be here"),
    (&["W172"], "link doesn't say which rows meet", "links don't say which rows meet"),
    (&["W175"], "entity keeps a question as text", "entities keep questions as text"),
    (&["W176"], "entity lists its columns as text", "entities list their columns as text"),
    (&["W182"], "entity fills fields that don't apply", "entities fill fields that don't apply"),
    (&["W183"], "entity keeps dates or fixed values as text", "entities keep dates or fixed values as text"),
    (&["W101"], "thing has no description", "things have no description"),
    (&["W194"], "description is very long", "descriptions are very long"),
    (&["W185"], "question is by somebody who isn't here", "questions are by somebody who isn't here"),
];

/// The warnings a save adds, as a person reads them at a glance: `{total, words: ["2 entities have no key: A, B"]}`.
/// Its AI has each one in full, with its fix.
pub fn to_fix(warnings: &[&crate::validate::Diag]) -> Json {
    let mut words: Vec<String> = Vec::new();
    let mut said = 0;
    for (codes, one, many) in TO_FIX {
        let about: Vec<_> = warnings.iter().filter(|d| codes.contains(&d.code)).collect();
        if about.is_empty() {
            continue;
        }
        said += about.len();
        let mut names: Vec<&str> = Vec::new();
        for n in about.iter().filter_map(|d| d.subject.as_ref()).map(|s| s.name.as_str()) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let shown = match names.len() {
            0 => String::new(),
            1..=3 => format!(": {}", names.join(", ")),
            n => format!(": {} and {} more", names[..2].join(", "), n - 2),
        };
        words.push(format!("{}{}", count(about.len(), one, many), shown));
    }
    let rest = warnings.len() - said;
    if rest > 0 {
        words.push(if words.is_empty() { count(rest, "thing to look at", "things to look at") } else { format!("{} more", rest) });
    }
    json!({ "total": warnings.len(), "words": words })
}

/// `list` with what it leaves to fix, when there is any.
pub fn with_to_fix<'d>(list: &Json, warnings: impl Iterator<Item = &'d crate::validate::Diag>) -> Json {
    let mut j = list.clone();
    let found: Vec<&crate::validate::Diag> = warnings.filter(|d| d.level == crate::validate::Level::Warning).collect();
    if j.is_object() && !found.is_empty() {
        j["to_fix"] = to_fix(&found);
    }
    j
}

/// The warnings `after` has that `before` hasn't, as `to_fix` says them; `None` for none (Publish, 0.4.38).
pub fn left_to_fix(before: &crate::validate::Report, after: &crate::validate::Report) -> Option<Json> {
    let warns = |d: &&crate::validate::Diag| d.level == crate::validate::Level::Warning;
    let had: std::collections::HashSet<(&str, &str)> = before.diags.iter().filter(warns).map(|d| (d.code, d.message.as_str())).collect();
    let new: Vec<&crate::validate::Diag> = after.diags.iter().filter(warns).filter(|d| !had.contains(&(d.code, d.message.as_str()))).collect();
    (!new.is_empty()).then(|| to_fix(&new))
}

/// A source's kind as a person says it: `google_sheets` is "Google Sheets", `mcp` "MCP".
pub fn system_words(kind: &str) -> String {
    let k = kind.trim();
    match k.to_ascii_lowercase().as_str() {
        "mcp" => "MCP".into(),
        "csv" => "CSV".into(),
        "xlsx" => "Excel".into(),
        "s3" => "S3".into(),
        "gcs" => "Google Cloud Storage".into(),
        "google_sheets" | "google-sheets" | "gsheets" | "sheets" | "googlesheets" => "Google Sheets".into(),
        low if crate::warehouse::DATABASES.contains(&low) => crate::warehouse::kind_words(low),
        _ if k.chars().any(|c| c.is_uppercase() || c == ' ') => k.to_string(),
        _ => capital(&k.split(['_', '-']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")),
    }
}

/// One line for a save or a suggestion that is only named: its title, else its sentence, and of a long one ("22 changes:
/// …; …; …") its first two and how many more.
pub fn brief(title: &str, sentence: &str) -> String {
    const LONG: usize = 160;
    if !title.trim().is_empty() {
        return title.trim().to_string();
    }
    let all = sentence.trim();
    let parts: Vec<&str> = all.split("; ").collect();
    if all.chars().count() <= LONG || parts.len() < 4 {
        return all.to_string();
    }
    format!("{} and {} more", parts[..2].join("; "), crate::ontology::grouped(parts.len() - 2))
}

/// `list` as a short Markdown list, for an AI app that draws no card (`show_user` in a save's answer).
pub fn markdown(list: &Json) -> String {
    let mut out: Vec<String> = Vec::new();
    if !s(list, "title").is_empty() {
        out.push(format!("**{}**", s(list, "title")));
    }
    out.push(s(list, "line").to_string());
    let more = |total: &Json, shown: usize| total.as_u64().map(|t| t as usize).unwrap_or(0).saturating_sub(shown);
    let sources = list["sources"].as_array().map(Vec::as_slice).unwrap_or_default();
    for src in sources {
        let kind = s(src, "kind");
        out.push(format!("- {}{}", s(src, "name"), if kind.is_empty() { String::new() } else { format!(" ({})", kind) }));
        let tables = src["tables"].as_array().map(Vec::as_slice).unwrap_or_default();
        for t in tables {
            let table = if s(t, "table").is_empty() { "a table not named yet" } else { s(t, "table") };
            out.push(match s(t, "op") {
                "remove" => format!("  - {} no longer fills {}", table, s(t, "entity")),
                _ => format!("  - {} → {}", table, s(t, "entity")),
            });
        }
        let n = more(&src["total"], tables.len());
        if n > 0 {
            out.push(format!("  - {} more", n));
        }
    }
    let n = more(&list["sources_total"], sources.len());
    if n > 0 {
        out.push(format!("- {}", count(n, "more source", "more sources")));
    }
    for g in list["groups"].as_array().into_iter().flatten() {
        let items = g["items"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut names: Vec<String> = items.iter().map(|i| {
            let name = if s(i, "label").is_empty() { s(i, "name") } else { s(i, "label") };
            if s(i, "says").is_empty() { name.to_string() } else { format!("{} ({})", name, s(i, "says")) }
        }).collect();
        let n = more(&g["total"], names.len());
        if n > 0 {
            names.push(format!("{} more", n));
        }
        out.push(format!("- {}: {}", capital(s(g, "words")), names.join(", ")));
    }
    let fix: Vec<&str> = list["to_fix"]["words"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
    if !fix.is_empty() {
        out.push(format!("- To fix: {}", fix.join("; ")));
    }
    out.join("\n")
}

pub(crate) fn capital(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ont(files: &[(&str, &str)]) -> Ontology {
        crate::validate::ontology_of(files)
    }

    const BASE: (&str, &str) = ("ontology.yaml", "name: globex\nformat: 5\n");

    fn list(b: &Ontology, a: &Ontology, title: Option<&str>, hide: Option<&PrivateSet>, cut: Cut) -> Json {
        of(b, a, &crate::review::compare_whole(b, a), title, hide, cut)
    }

    /// Item 4's example: sources, their tables and the entity each fills, counted first; nothing said twice; a long list
    /// keeps its total.
    #[test]
    fn a_save_of_sources_and_tables_is_a_picture() {
        let b = ont(&[BASE]);
        let mut files: Vec<(String, String)> = vec![
            (BASE.0.into(), BASE.1.into()),
            ("sources/wh.yaml".into(), "connection: globex_warehouse\nkind: bigquery\n".into()),
            ("sources/sheets.yaml".into(), "connection: globex_sheets\nkind: google_sheets\n".into()),
            ("types/rev.yaml".into(), "entity: ShopifyRevenue\nproperties: { day: { type: date, key: true } }\nsource: { connection: globex_sheets, table: daily_revenue }\n".into()),
            ("types/note.yaml".into(), "entity: Season\nproperties: { name: { type: string, key: true } }\n".into()),
        ];
        for i in 0..8 {
            files.push((format!("types/a{i}.yaml"), format!("entity: AdsTable{i}\nproperties: {{ id: {{ type: string, key: true }} }}\nsource: {{ connection: globex_warehouse, table: ads_{i} }}\n")));
        }
        let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let a = ont(&refs);
        let j = list(&b, &a, Some("Globex's ad and revenue tables"), None, ANSWER);
        assert_eq!(j["line"], "2 sources · 10 entities · 9 tables connected", "{}", j);
        assert_eq!(j["title"], "Globex's ad and revenue tables");
        let wh = j["sources"].as_array().unwrap().iter().find(|s| s["name"] == "globex_warehouse").unwrap();
        assert_eq!((wh["kind"].as_str(), wh["total"].as_u64(), wh["tables"].as_array().unwrap().len()), (Some("BigQuery"), Some(8), ANSWER.tables));
        assert_eq!(wh["tables"][0], json!({ "table": "ads_0", "entity": "AdsTable0", "op": "add" }));
        // the one entity with no table is the only one listed below, and says it is one more
        assert_eq!(j["groups"].as_array().unwrap().len(), 1, "{}", j);
        assert_eq!((j["groups"][0]["words"].as_str(), j["groups"][0]["items"][0]["name"].as_str()), (Some("1 more new entity"), Some("Season")));
        let md = markdown(&j);
        assert!(md.starts_with("**Globex's ad and revenue tables**\n2 sources · 10 entities · 9 tables connected\n- "), "{}", md);
        assert!(md.contains("- globex_warehouse (BigQuery)\n  - ads_0 → AdsTable0\n") && md.contains("  - 3 more\n") && md.contains("- globex_sheets (Google Sheets)\n  - daily_revenue → ShopifyRevenue"), "{}", md);
        assert!(!md.contains("; "), "no paragraph joined with semicolons: {}", md);
        // the page is sent every table
        assert_eq!(list(&b, &a, None, None, PAGE)["sources"].as_array().unwrap().iter().find(|s| s["name"] == "globex_warehouse").unwrap()["tables"].as_array().unwrap().len(), 8);
        // nothing changed: nothing to list
        assert_eq!(list(&a, &a, None, None, ANSWER), Json::Null);
    }

    /// A changed definition is one line with what changed, a removed one is under what is taken out, a renamed one says
    /// what it was, and a private definition is neither named nor counted for a caller who may not read it.
    #[test]
    fn what_changed_is_listed_once_and_a_private_one_never() {
        let b = ont(&[BASE, ("types/o.yaml", "entity: Order\nproperties: { order_id: { type: string, key: true } }\n"), ("types/s.yaml", "entity: Secret\nprivate: true\nproperties: { id: { type: string, key: true } }\n"), ("types/x.yaml", "entity: Old\nproperties: { id: { type: string, key: true } }\n")]);
        let a = ont(&[BASE, ("types/o.yaml", "entity: Order\ndescription: One sale\nproperties: { order_id: { type: string, key: true }, total: number, placed_at: date }\n"), ("types/s.yaml", "entity: Secret\nprivate: true\ndescription: hush\nproperties: { id: { type: string, key: true } }\n")]);
        let set = PrivateSet::of(&a);
        let j = list(&b, &a, None, Some(&set), ANSWER);
        assert_eq!(j["line"], "1 entity changed · 1 entity taken out", "{}", j);
        assert!(!j.to_string().contains("Secret"), "{}", j);
        let g = j["groups"].as_array().unwrap();
        assert_eq!((g[0]["words"].as_str(), g[0]["items"][0]["name"].as_str()), (Some("1 entity changed"), Some("Order")));
        assert!(!g[0]["items"][0]["says"].as_str().unwrap_or("").is_empty(), "{}", j);
        assert_eq!((g[1]["words"].as_str(), g[1]["items"][0]["name"].as_str()), (Some("1 entity taken out"), Some("Old")));
        // a caller who may read it is told
        assert!(list(&b, &a, None, None, ANSWER).to_string().contains("Secret"));
    }

    /// Questions and decisions are counted, rows are said once, and the space's own words never lead the counts.
    #[test]
    fn questions_and_rows_are_said_plainly() {
        let b = ont(&[BASE, ("types/n.yaml", "entity: CallNote\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: Hello }\n")]);
        let a = ont(&[("ontology.yaml", "name: globex\nformat: 5\ndescription: What Globex sells.\n"), ("types/n.yaml", "entity: CallNote\ndecided:\n  - { id: d1, by: Ana, at: 2026-12-01, statement: Who writes these up?, status: open }\n  - { id: d2, by: Ana, at: 2026-12-01, statement: Every call gets one }\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: Hello }\n  - { id: c2, text: Bye }\n")]);
        let j = list(&b, &a, None, None, ANSWER);
        assert_eq!(j["line"], "1 entity changed", "{}", j);
        let says = j["groups"].as_array().unwrap().iter().flat_map(|g| g["items"].as_array().unwrap()).find(|i| i["name"] == "CallNote").unwrap()["says"].as_str().unwrap().to_string();
        assert_eq!(says, "1 row written, 1 question asked, 1 decision", "{}", j);
        let only = ont(&[("ontology.yaml", "name: globex\nformat: 5\ndescription: What Globex sells.\n"), ("types/n.yaml", "entity: CallNote\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: Hello }\n")]);
        assert_eq!(list(&b, &only, None, None, ANSWER)["line"], "The space itself changed");
        let found = crate::validate::validate(&a).diags;
        let words = to_fix(&found.iter().collect::<Vec<_>>());
        assert!(!words.to_string().contains("1 keeps"), "{}", words);
    }

    #[test]
    fn a_systems_name_as_a_person_says_it() {
        assert_eq!(["bigquery", "google_sheets", "mcp", "shopify", "tableau_server", "Acme ERP"].map(system_words), ["BigQuery", "Google Sheets", "MCP", "Shopify", "Tableau server", "Acme ERP"].map(String::from));
    }
}
