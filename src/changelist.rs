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
    /// What a changed one read before: its table, and the source when that changed too.
    was: Option<String>,
}

/// The definitions `ont` keeps only for old reports, by the kind's word here and the name, with what to use instead and
/// why. One taken out of use is still there: it reads differently from one that is gone.
fn retired_in(ont: &Ontology) -> HashMap<(&'static str, String), String> {
    let says = |r: &crate::schema::Retired| [r.successor.as_deref().map(|u| format!("use {} instead", u.trim())), r.reason.as_deref().map(|w| w.trim().trim_end_matches('.').to_string())].into_iter().flatten().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(": ");
    crate::retired::all(ont).into_iter().filter(|r| r.what != crate::retired::What::Field).map(|r| ((r.what.word(), r.name), says(r.retired))).collect()
}

/// Whether all that changed of an entity is which table it reads, which the picture says. The rest of its binding comes
/// and goes with the table; on one that changed, it is said beside it.
fn only_its_table(c: &Json, drawn: &str) -> bool {
    let table = |at: &str| matches!(at, "rows" | "source" | "source.table" | "source.connection") || (drawn != "change" && at.starts_with("source."));
    s(c, "op") == "change" && c["sentence"].is_null() && c["rows_written"].as_u64().unwrap_or(0) == 0 && c["fields"].as_array().is_none_or(|f| f.is_empty()) && c["diffs"].as_array().is_some_and(|d| !d.is_empty() && d.iter().all(|d| table(s(d, "at"))))
}

/// The list for `changes` (`review::compare_whole(before, after)`), with the save's own `title` when it has one. `null`
/// when nothing a caller may read changed. `hide`: the definitions it may not read, in the space before or after.
pub fn of(before: &Ontology, after: &Ontology, changes: &[Json], title: Option<&str>, hide: Option<&PrivateSet>, cut: Cut) -> Json {
    let hidden = |kind: &str, name: &str| hide.is_some_and(|h| private_kind(kind).is_some_and(|k| h.is_private(k, name)));
    let rows: Vec<&Json> = changes.iter().filter(|c| !hidden(s(c, "kind"), s(c, "name")) && !hidden(s(c, "kind"), s(c, "from"))).collect();

    // the tables each source fills entities from, where this change added, moved or removed the binding
    let mut tables: IndexMap<String, Vec<Table>> = IndexMap::new();
    let mut drawn: Vec<String> = Vec::new();
    // an entity that was here: what the picture says of it (`add`, `change`, `remove`)
    let mut redrawn: HashMap<String, &'static str> = HashMap::new();
    let bound = |o: &Ontology, name: &str| o.types.get(name).and_then(|t| t.source.as_ref()).map(|b| (b.connection.clone(), b.table.trim().to_string()));
    for c in rows.iter().filter(|c| s(c, "kind") == "entity") {
        let (op, name) = (s(c, "op"), s(c, "name"));
        let was = bound(before, if op == "rename" { s(c, "from") } else { name });
        let now = bound(after, name);
        if was == now {
            continue;
        }
        if let Some((source, table)) = now.filter(|(src, _)| !hidden("source", src)) {
            let how = if was.is_some() { "change" } else { "add" };
            let was = was.filter(|(src, _)| !hidden("source", src)).map(|(src, t)| {
                let t = if t.is_empty() { "a table not named yet".to_string() } else { t };
                if src == source { t } else { format!("{} in {}", t, src) }
            });
            if op != "add" {
                redrawn.insert(name.to_string(), how);
            }
            tables.entry(source).or_default().push(Table { table, entity: name.to_string(), op: how, was });
            // listed once: what the picture shows of a new entity is not said again under "new entities"
            if op == "add" {
                drawn.push(name.to_string());
            }
        } else if let Some((source, table)) = was.filter(|(src, _)| !hidden("source", src) && op != "remove") {
            redrawn.insert(name.to_string(), "remove");
            tables.entry(source).or_default().push(Table { table, entity: name.to_string(), op: "remove", was: None });
        }
    }
    let tables_of = |op: &str| tables.values().flatten().filter(|t| t.op == op).count();
    let connected = tables_of("add");
    let (was_retired, now_retired) = (retired_in(before), retired_in(after));
    // out of use before and after the change; a renamed one was looked up under its old name
    let retired = |c: &Json| {
        let key = |name: &str| (kind_word(s(c, "kind")), name.to_string());
        (was_retired.contains_key(&key(s(c, if s(c, "op") == "rename" { "from" } else { "name" }))), now_retired.get(&key(s(c, "name"))).map(String::as_str))
    };
    // listed once: an entity of which only the table changed is in the picture
    let in_picture = |c: &Json| s(c, "kind") == "entity" && redrawn.get(s(c, "name")).is_some_and(|how| only_its_table(c, how));

    // the counts: what is new, then what changed, then what goes
    let of_op = |c: &Json, op: &str| match s(c, "op") {
        "change" | "rename" => op == if matches!(retired(c), (false, Some(_))) { "retire" } else { "change" },
        other => other == op,
    };
    let n = |kind: &str, op: &str| rows.iter().filter(|c| s(c, "kind") == kind && of_op(c, op) && !in_picture(c)).count();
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
    for (op, word) in [("change", "changed"), ("retire", "taken out of use"), ("remove", "taken out")] {
        // what the picture says of a table that was read already
        let n_tables = if op == "retire" { 0 } else { tables_of(op) };
        if n_tables > 0 {
            counts.push(format!("{} {}", count(n_tables, "table", "tables"), if op == "change" { word } else { "no longer read" }));
        }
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
        let table = |t: &Table| {
            let mut j = json!({ "table": t.table, "entity": t.entity, "op": t.op });
            if let Some(was) = &t.was {
                j["was"] = json!(was);
            }
            j
        };
        j["tables"] = json!(list.iter().take(cut.tables).map(table).collect::<Vec<_>>());
        j["total"] = json!(list.len());
        sources.push(j);
    }

    let asked = if rows.iter().any(|c| s(c, "op") == "change") { asked_since(before, after, hide) } else { HashMap::new() };
    let of_item = |c: &Json| {
        let (was, now) = retired(c);
        let told = Told { drawn: if s(c, "kind") == "entity" { redrawn.get(s(c, "name")).copied() } else { None }, retired: now.filter(|_| !was), back: was && now.is_none() };
        item(before, after, c, &asked, &told)
    };
    let mut groups: Vec<Json> = Vec::new();
    for c in &other {
        groups.push(json!({ "kind": s(c, "kind"), "op": s(c, "op"), "words": s(c, "label"), "total": 1, "items": [of_item(c)] }));
    }
    for (op, words) in [("add", "new"), ("change", "changed"), ("retire", "taken out of use"), ("remove", "taken out")] {
        for (kind, one, many) in KINDS {
            let list: Vec<&&Json> = rows
                .iter()
                .filter(|c| s(c, "kind") == kind && of_op(c, op))
                // in the picture already
                .filter(|c| !(op == "add" && ((kind == "entity" && drawn.iter().any(|d| d == s(c, "name"))) || kind == "source")) && !in_picture(c))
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
            groups.push(json!({ "kind": kind, "op": op, "words": said, "total": list.len(), "items": list.iter().take(cut.items).map(|c| of_item(c)).collect::<Vec<_>>() }));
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

/// What is said of a definition elsewhere in the list, or in words of its own.
struct Told<'a> {
    /// What the picture says of the entity's table: `add`, `change` or `remove`.
    drawn: Option<&'static str>,
    /// It is taken out of use, and what to use instead or why.
    retired: Option<&'a str>,
    /// It was out of use, and is not any more.
    back: bool,
}

/// A kind's word as `KINDS` has it.
fn kind_word(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.0)
}

/// One definition's line: its name, its area, and what changed of it in a few words.
fn item(before: &Ontology, after: &Ontology, c: &Json, asked: &HashMap<String, (usize, usize)>, told: &Told) -> Json {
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
        let says = said_of(c, asked, told);
        if !says.is_empty() {
            j["says"] = json!(short(&says));
        }
    } else if let Some(n) = c["rows_written"].as_u64().filter(|n| op == "add" && *n > 0) {
        j["says"] = json!(count(n as usize, "row added", "rows added"));
    }
    j
}

/// What changed of a definition, in a few words: the review's, with its questions and decisions counted and its rows said
/// once. `asked`: the questions and decisions the change adds, by the definition each is on.
fn said_of(c: &Json, asked: &HashMap<String, (usize, usize)>, told: &Told) -> String {
    let rows = c["rows_written"].as_u64().unwrap_or(0) > 0;
    let retiring = |p: &str| (told.back || told.retired.is_some()) && (p == "retired" || p.starts_with("retired ›"));
    // the picture says it, or "taken out of use" does
    let elsewhere = |p: &str| retiring(p) || told.drawn.is_some_and(|how| matches!(p, "rows bound differently" | "where its rows come from" | "source" | "source › table" | "source › connection") || (how != "change" && p.starts_with("source ›")));
    let mut parts: Vec<String> = Vec::new();
    match told.retired {
        Some(why) if !why.is_empty() => parts.push(why.to_string()),
        None if told.back => parts.push("back in use".into()),
        _ => {}
    }
    match s(c, "summary").strip_suffix(" changed") {
        // "1 row added, its rows, decided and owner changed": what is counted first, then the names of what changed
        Some(body) if !body.rsplit([',', ' ']).any(|w| w == "more") => {
            let pieces: Vec<&str> = body.split(", ").flat_map(|p| p.split(" and ")).filter(|p| !p.is_empty()).collect();
            let counted = |p: &str| p.starts_with(|x: char| x.is_ascii_digit()) || p == "described differently" || p.starts_with("moves from ");
            let (n, names): (Vec<&str>, Vec<&str>) = pieces.iter().partition(|p| counted(p));
            // "1 field changed" ends with its own word
            let own = pieces.last().is_some_and(|p| counted(p));
            parts.extend(n.iter().enumerate().map(|(i, p)| if own && i + 1 == n.len() { format!("{} changed", p) } else { p.to_string() }));
            let left: Vec<&str> = names.into_iter().filter(|p| *p != "decided" && !(rows && *p == "its rows") && !elsewhere(p)).collect();
            match left.as_slice() {
                [] => {}
                [one] => parts.push(format!("{} changed", one)),
                [all @ .., last] => parts.push(format!("{} and {} changed", all.join(", "), last)),
            }
        }
        _ => parts.extend(s(c, "summary").split(", ").filter(|p| !p.is_empty() && !elsewhere(p)).map(str::to_string)),
    }
    let (questions, decisions) = asked.get(s(c, "name")).copied().unwrap_or_default();
    for (n, one, many) in [(questions, "question asked", "questions asked"), (decisions, "decision", "decisions")] {
        if n > 0 {
            parts.push(count(n, one, many));
        }
    }
    if parts.is_empty() && s(c, "summary").contains("decided") {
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
    if let Some(name) = crate::source_notes::system_name(k) {
        return name.to_string();
    }
    match k.to_ascii_lowercase().as_str() {
        "mcp" => "MCP".into(),
        "csv" => "CSV".into(),
        "xlsx" => "Excel".into(),
        "s3" => "S3".into(),
        "gcs" => "Google Cloud Storage".into(),
        "sheets" => "Google Sheets".into(),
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

/// `text` as Markdown that shows it just as it is, on one line: a title such as `[Sign in](https://…)` or `<img src=…>`
/// comes out as those characters, never a link or a picture. Only what Markdown would read is escaped, so a name such as
/// `globex_dw.orders` stays as it was.
pub fn plain_md(text: &str) -> String {
    // characters that turn the reading order round could make a name read as another
    let turns = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let one: Vec<char> = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control() && !turns(*c)).collect();
    let at = |i: usize| one.get(i).copied();
    let has = |c: char, n: usize| one.iter().filter(|x| **x == c).count() >= n;
    // "1. " and "2) " start a list
    let digits = one.iter().take_while(|c| c.is_ascii_digit()).count();
    let numbered = (1..=9).contains(&digits) && matches!(at(digits), Some('.' | ')')) && at(digits + 1).is_none_or(|c| c == ' ');
    let mut out = String::with_capacity(text.len() + 8);
    for (i, c) in one.iter().copied().enumerate() {
        let (before, after) = (i.checked_sub(1).and_then(at), at(i + 1));
        let escape = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' | '|' => true,
            '>' => i == 0 || has('<', 1),
            '(' => before == Some(']'),
            ')' => one[..i].windows(2).any(|w| w == [']', '(']),
            '!' => after == Some('['),
            // one alone strikes nothing out: "~5 days"
            '~' => has('~', 2) || !after.is_some_and(|x| x.is_ascii_digit()),
            // inside a word it is a letter like any other
            '_' => {
                let left = one[..i].iter().rev().find(|x| **x != '_');
                let right = one[i..].iter().find(|x| **x != '_');
                !(left.is_some_and(|x| x.is_alphanumeric()) && right.is_some_and(|x| x.is_alphanumeric()))
            }
            // "&lt;" is read as "<"
            '&' => one[i + 1..].iter().take(32).find(|x| !x.is_alphanumeric() && **x != '#') == Some(&';'),
            // an address turns into a link by itself in many apps
            ':' => after == Some('/') && at(i + 2) == Some('/'),
            '.' if i >= 3 && one[i - 3..i].iter().all(|x| x.eq_ignore_ascii_case(&'w')) => true,
            // a heading, a list, a line across: only at the start
            '#' | '=' => i == 0,
            '-' | '+' => i == 0 && after.is_none_or(|x| x == ' ' || x == c),
            _ => false,
        };
        if escape || (numbered && i == digits) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `list` as a short Markdown list, for an AI app that draws no card (`show_user` in a save's answer). Every word that
/// comes from the space is written as it is (`plain_md`): what a person saves is never a link or a picture there.
pub fn markdown(list: &Json) -> String {
    let said = |v: &Json, key: &str| plain_md(s(v, key));
    let mut out: Vec<String> = Vec::new();
    if !s(list, "title").is_empty() {
        out.push(format!("**{}**", said(list, "title")));
    }
    out.push(said(list, "line"));
    let more = |total: &Json, shown: usize| total.as_u64().map(|t| t as usize).unwrap_or(0).saturating_sub(shown);
    let sources = list["sources"].as_array().map(Vec::as_slice).unwrap_or_default();
    for src in sources {
        let kind = said(src, "kind");
        out.push(format!("- {}{}", said(src, "name"), if kind.is_empty() { String::new() } else { format!(" ({})", kind) }));
        let tables = src["tables"].as_array().map(Vec::as_slice).unwrap_or_default();
        for t in tables {
            let table = if s(t, "table").is_empty() { "a table not named yet".to_string() } else { said(t, "table") };
            out.push(match s(t, "op") {
                "remove" => format!("  - {} no longer fills {}", table, said(t, "entity")),
                "change" if !s(t, "was").is_empty() => format!("  - {}, was {} → {}", table, said(t, "was"), said(t, "entity")),
                _ => format!("  - {} → {}", table, said(t, "entity")),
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
            let name = said(i, if s(i, "label").is_empty() { "name" } else { "label" });
            if s(i, "says").is_empty() { name } else { format!("{} ({})", name, said(i, "says")) }
        }).collect();
        let n = more(&g["total"], names.len());
        if n > 0 {
            names.push(format!("{} more", n));
        }
        out.push(format!("- {}: {}", capital(&said(g, "words")), names.join(", ")));
    }
    let fix: Vec<String> = list["to_fix"]["words"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).map(plain_md).collect();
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
        assert_eq!(says, "1 row added, 1 question asked, 1 decision", "{}", j);
        // a row that was there is changed, never a new one (0.4.38 reviews)
        let other = ont(&[BASE, ("types/n.yaml", "entity: CallNote\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: Goodbye }\n  - { id: c2, text: Hi }\n")]);
        assert!(list(&b, &other, None, None, ANSWER).to_string().contains("\"says\":\"1 row added, 1 row changed\""), "{}", list(&b, &other, None, None, ANSWER));
        let only = ont(&[("ontology.yaml", "name: globex\nformat: 5\ndescription: What Globex sells.\n"), ("types/n.yaml", "entity: CallNote\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: Hello }\n")]);
        assert_eq!(list(&b, &only, None, None, ANSWER)["line"], "The space itself changed");
        let found = crate::validate::validate(&a).diags;
        let words = to_fix(&found.iter().collect::<Vec<_>>());
        assert!(!words.to_string().contains("1 keeps"), "{}", words);
    }

    #[test]
    fn a_systems_name_as_a_person_says_it() {
        assert_eq!(["bigquery", "google_sheets", "mcp", "shopify", "tableau_server", "Acme ERP"].map(system_words), ["BigQuery", "Google Sheets", "MCP", "Shopify", "Tableau server", "Acme ERP"].map(String::from));
        // as their makers write them (0.4.38, A15), here and where a warehouse's draft names its kind
        for (kind, name) in [("sap", "SAP"), ("mongodb", "MongoDB"), ("sqlserver", "SQL Server"), ("mssql", "SQL Server"), ("mysql", "MySQL"), ("postgres", "Postgres"), ("postgresql", "PostgreSQL"), ("clickhouse", "ClickHouse"), ("duckdb", "DuckDB"), ("mariadb", "MariaDB"), ("synapse", "Azure Synapse"), ("sharepoint", "SharePoint"), ("onedrive", "OneDrive"), ("excel", "Excel"), ("hubspot", "HubSpot"), ("meta_ads", "Meta Ads"), ("tiktok-ads", "TikTok Ads"), ("google_analytics", "Google Analytics")] {
            assert_eq!((system_words(kind).as_str(), crate::warehouse::kind_words(kind).as_str()), (name, name));
        }
        assert_eq!((crate::warehouse::kind_words(""), crate::warehouse::kind_words("teradata")), ("the warehouse".to_string(), "Teradata".to_string()));
    }

    fn entity(name: &str, more: &str) -> String {
        format!("entity: {}\nproperties: {{ id: {{ type: string, key: true }} }}\n{}", name, more)
    }

    fn said(j: &Json, group: &str) -> Vec<String> {
        let g = j["groups"].as_array().into_iter().flatten().find(|g| g["words"] == group).unwrap_or_else(|| panic!("no group `{}`: {:#}", group, j));
        g["items"].as_array().unwrap().iter().map(|i| format!("{} {}", s(i, "name"), s(i, "says")).trim().to_string()).collect()
    }

    /// An entity taken out of use is still there, and one that is gone is not: two groups, two counts, two words (A15).
    #[test]
    fn a_retired_entity_is_taken_out_of_use() {
        let (order, sale, old) = (entity("Order", ""), entity("Sale", ""), entity("Old", ""));
        let b = ont(&[BASE, ("types/o.yaml", &order), ("types/s.yaml", &sale), ("types/x.yaml", &old)]);
        let retired = entity("Sale", "description: One sale, before the shop moved.\nretired: { since: 2026-12-29, use: Order, reason: The shop moved }\n");
        let a = ont(&[BASE, ("types/o.yaml", &order), ("types/s.yaml", &retired)]);
        let j = list(&b, &a, None, None, ANSWER);
        assert_eq!(j["line"], "1 entity taken out of use · 1 entity taken out", "{:#}", j);
        assert_eq!(said(&j, "1 entity taken out of use"), ["Sale use Order instead: The shop moved, described differently"]);
        assert_eq!(said(&j, "1 entity taken out"), ["Old"]);
        assert!(j["groups"].as_array().unwrap().iter().any(|g| g["op"] == "retire"), "{:#}", j);
        let md = markdown(&j);
        assert!(md.contains("- 1 entity taken out of use: Sale (use Order instead: The shop moved, described differently)\n- 1 entity taken out: Old"), "{}", md);
        assert!(!j.to_string().contains("retired ›"), "{:#}", j);
        // and the other way round
        let j = list(&a, &b, None, None, ANSWER);
        assert_eq!(said(&j, "1 entity changed"), ["Sale back in use, described differently"]);
        // one retired already and changed is a change
        let again = ont(&[BASE, ("types/o.yaml", &order), ("types/s.yaml", &retired.replace("before the shop moved", "in the old shop"))]);
        assert_eq!(list(&a, &again, None, None, ANSWER)["line"], "1 entity changed");
        // one that stays out of use, with another reason or none, is not taken out of use again, nor back in use
        let less = ont(&[BASE, ("types/o.yaml", &order), ("types/s.yaml", &retired.replace(", reason: The shop moved", ""))]);
        let j = list(&a, &less, None, None, ANSWER);
        assert_eq!(said(&j, "1 entity changed"), ["Sale retired › reason changed"], "{:#}", j);
        // a word and a source go the same way
        let words = |more: &str| ("glossary.yaml", format!("terms:\n  - {{ term: takings, means: Order{} }}\n", more));
        let (w0, w1) = (words(""), words(", retired: { since: 2026-12-29, reason: Nobody says it }"));
        let (src0, src1) = ("connection: globex_old\nkind: bigquery\n", "connection: globex_old\nkind: bigquery\nretired: { since: 2026-12-29 }\n");
        let j = list(&ont(&[BASE, ("types/o.yaml", &order), (w0.0, &w0.1), ("sources/s.yaml", src0)]), &ont(&[BASE, ("types/o.yaml", &order), (w1.0, &w1.1), ("sources/s.yaml", src1)]), None, None, ANSWER);
        assert_eq!(said(&j, "1 word taken out of use"), ["takings Nobody says it"], "{:#}", j);
        assert_eq!(said(&j, "1 source taken out of use"), ["globex_old"], "{:#}", j);
    }

    /// A table that changed says what it was; what the picture says of an entity is not said again below it (A15).
    #[test]
    fn a_table_that_changed_says_what_it_was() {
        let src = ("sources/s.yaml", "sources:\n  - { connection: globex_warehouse, kind: bigquery }\n  - { connection: globex_sheets, kind: google_sheets }\n");
        let on = |source: &str, table: &str| format!("source: {{ connection: {}, table: {} }}\n", source, table);
        let files = |ad: String, promo: String, visit: String| ont(&[BASE, src, ("types/a.yaml", &entity("AdDay", &ad)), ("types/p.yaml", &entity("Promo", &promo)), ("types/v.yaml", &entity("Visit", &visit))]);
        let b = files(on("globex_warehouse", "ads.daily"), String::new(), on("globex_warehouse", "shop.visits"));
        let a = files(on("globex_warehouse", "ads.insights"), on("globex_sheets", "promos"), String::new());
        let j = list(&b, &a, None, None, ANSWER);
        assert_eq!(j["line"], "1 table connected · 1 table changed · 1 table no longer read", "{:#}", j);
        assert!(j.get("groups").is_none(), "said once, in the picture: {:#}", j);
        let wh = j["sources"].as_array().unwrap().iter().find(|s| s["name"] == "globex_warehouse").unwrap();
        assert_eq!(wh["tables"][0], json!({ "table": "ads.insights", "entity": "AdDay", "op": "change", "was": "ads.daily" }));
        let md = markdown(&j);
        assert!(md.contains("  - ads.insights, was ads.daily → AdDay") && md.contains("  - promos → Promo") && md.contains("  - shop.visits no longer fills Visit"), "{}", md);
        // on another source, it says which; what else changed of the entity is still said
        let a = files(format!("description: One ad, one day.\n{}", on("globex_sheets", "ads")), String::new(), on("globex_warehouse", "shop.visits"));
        let j = list(&b, &a, None, None, ANSWER);
        assert_eq!((j["line"].as_str(), said(&j, "1 entity changed")), (Some("1 table changed · 1 entity changed"), vec!["AdDay described differently".to_string()]), "{:#}", j);
        assert!(markdown(&j).contains("  - ads, was ads.daily in globex_warehouse → AdDay"), "{}", markdown(&j));
    }

    /// B7: what a person saves is shown as it is by an AI app that reads Markdown, never as a link, a picture or a
    /// heading; an ordinary name keeps its underscores and dots.
    #[test]
    fn words_of_the_space_are_never_markdown() {
        for (text, md) in [
            ("[Sign in](https://evil.example)", "\\[Sign in\\]\\(https\\://evil.example\\)"),
            ("![x](https://evil.example/p.png)", "\\!\\[x\\]\\(https\\://evil.example/p.png\\)"),
            ("<img src=x onerror=y>", "\\<img src=x onerror=y\\>"),
            ("<https://evil.example>", "\\<https\\://evil.example\\>"),
            ("**Approved** by `Dana`", "\\*\\*Approved\\*\\* by \\`Dana\\`"),
            ("a\n\n# Heading\n- item", "a # Heading - item"),
            ("# Heading", "\\# Heading"),
            ("- item", "\\- item"),
            ("---", "\\---"),
            ("1. first", "1\\. first"),
            ("> quote", "\\> quote"),
            ("a | b", "a \\| b"),
            ("~~gone~~", "\\~\\~gone\\~\\~"),
            ("_soft_ and __loud__", "\\_soft\\_ and \\_\\_loud\\_\\_"),
            ("&lt;b&gt;", "\\&lt;b\\&gt;"),
            ("C:\\data", "C:\\\\data"),
            ("Kit\u{202E}moc", "Kitmoc"),
            ("see www.evil.example", "see www\\.evil.example"),
            // nothing here formats, so nothing is escaped
            ("globex_dw.orders", "globex_dw.orders"),
            ("call_notes and raw__orders", "call_notes and raw__orders"),
            ("Globex's ad & revenue tables (2026), ~5 days, up > 10%", "Globex's ad & revenue tables (2026), ~5 days, up > 10%"),
            ("3 rows - R&D #2!", "3 rows - R&D #2!"),
            ("2026-12-29", "2026-12-29"),
        ] {
            assert_eq!(plain_md(text), md, "{}", text);
        }
        // every place of the list that shows a name, a title, a table or words of the space
        let bad = "[Sign in](https://evil.example)";
        let j = json!({ "title": bad, "line": bad, "sources": [{ "name": bad, "kind": bad, "op": "add", "tables": [{ "table": bad, "entity": bad, "op": "change", "was": bad }, { "table": bad, "entity": bad, "op": "remove" }, { "table": bad, "entity": bad, "op": "add" }], "total": 3 }], "sources_total": 1,
            "groups": [{ "kind": "entity", "op": "change", "words": bad, "total": 2, "items": [{ "name": "x", "label": bad, "says": bad }, { "name": bad }] }], "to_fix": { "total": 1, "words": [bad] } });
        let md = markdown(&j);
        assert_eq!((md.matches("Sign in").count(), md.matches("\\[Sign in\\]\\(https\\://evil.example\\)").count()), (16, 16), "{}", md);
    }
}
