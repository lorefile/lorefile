//! The comparison a person decides by. `compare` (which sync reads too) says in plain words what it
//! knows; here every definition is compared once more, key by key, as it is written out, and each key
//! that has no line yet gets one, with what it was and what it becomes. So a reworded description can't
//! stand in front of a guardrail switched off, and a key a later release adds is listed the day it is
//! there: nothing in here names the keys it looks at.

use super::*;
use crate::schema::{Approval, Constraint, FieldSet, GlossaryTerm, Severity, Waiver};
use std::collections::{BTreeSet, HashSet};

type Map = serde_json::Map<String, Json>;

/// Keys that decide what is allowed, who may read, or what a number is: listed before the words.
const WEIGHTY: [&str; 20] = [
    "rule", "sql", "severity", "applies_to", "checks", "skips", "waivers", "approvals", "may_be_called_by", "private", "sensitivity", "unit", "basis", "source", "variants", "derived", "means", "type", "extends", "where",
];

/// What a key is called on the screen. One without words here goes by its own name.
fn what(kind: &str, key: &str) -> String {
    match (kind, key) {
        ("rule", "rule") => "the rule",
        ("rule", "sql") | ("metric", "sql") => "the SQL",
        ("rule", "severity") => "what it does",
        ("rule", "applies_to") => "applies to",
        ("rule", "rationale") => "why",
        ("action", "checks") => "guardrails it checks",
        ("action", "skips") => "guardrails it skips",
        ("action", "approvals") => "who approves it",
        ("action" | "function", "may_be_called_by") => "who may ask for it",
        ("action", "does") => "what it runs",
        ("action", "effects") => "links it makes or removes",
        (_, "waivers") => "rows let past a guardrail",
        ("word", "means") => "what it means",
        ("word", "in") => "where it means that",
        ("link", "to") => "points to",
        (_, "source.connection") => "the source",
        (_, "source.table") => "the table",
        (_, "source.tool") => "the tool",
        (_, "source.measure") => "what is counted",
        (_, "source.filter") => "which rows count",
        ("entity" | "field_set", "instances") => "its rows",
        ("entity", "extends") => "a kind of",
        (_, "private") => "who may read it",
        (_, "iri") => "IRI",
        (_, "file") => "kept in",
        (_, "review_by") => "to be looked at again by",
        ("space", "") => "the space",
        _ => return key.rsplit('.').next().unwrap_or(key).replace('_', " "),
    }
    .to_string()
}

/// A value as a person reads it: `id: HR-001, reason: busy season`.
fn plain(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::String(s) => s.trim().to_string(),
        Json::Array(list) => list.iter().map(inner).collect::<Vec<_>>().join(", "),
        Json::Object(o) => o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| format!("{}: {}", k.replace('_', " "), inner(v))).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn inner(v: &Json) -> String {
    match v {
        Json::Object(_) => format!("({})", plain(v)),
        Json::Array(l) if l.len() > 1 => format!("[{}]", plain(v)),
        _ => plain(v),
    }
}

fn text<'j>(v: &'j Json, key: &str) -> &'j str {
    v[key].as_str().unwrap_or("").trim()
}

/// `item` without the keys its words say already.
fn rest(item: &Json, said: &[&str]) -> String {
    let left: Map = item.as_object().into_iter().flatten().filter(|(k, v)| !said.contains(&k.as_str()) && !empty(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    if left.is_empty() { String::new() } else { format!(" ({})", plain(&Json::Object(left))) }
}

/// One entry of a list, in words.
fn item(key: &str, v: &Json) -> String {
    let said = |keys: &[&str], t: String| format!("{}{}", t, rest(v, keys));
    let why = |t: &str| if t.is_empty() { String::new() } else { format!(": {}", t) };
    match key {
        "skips" if v.is_object() => said(&["id", "reason"], format!("{}{}", text(v, "id"), why(text(v, "reason")))),
        "waivers" if v.is_object() => said(&["rule", "row", "reason"], format!("{} for row {}{}", text(v, "rule"), text(v, "row"), why(text(v, "reason")))),
        "decided" if v.is_object() => {
            let id = if text(v, "id").is_empty() { String::new() } else { format!("{}, ", text(v, "id")) };
            let at = if text(v, "at").is_empty() { String::new() } else { format!(" on {}", text(v, "at")) };
            said(&["id", "by", "at", "statement"], format!("{}by {}{}: {}", id, text(v, "by"), at, text(v, "statement")))
        }
        _ => plain(v),
    }
}

/// Nothing written: a key left out and one that says the same as leaving it out.
fn empty(v: &Json) -> bool {
    match v {
        Json::Null | Json::Bool(false) => true,
        Json::String(s) => s.trim().is_empty(),
        Json::Array(a) => a.is_empty(),
        Json::Object(o) => o.is_empty(),
        Json::Bool(true) | Json::Number(_) => false,
    }
}

/// Two texts that differ only in the space around them are the same.
fn equal(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::String(x), Json::String(y)) => x.trim() == y.trim(),
        _ => a == b,
    }
}

/// One line: a key, what it is called, and both values. An address's password is shown in neither.
fn line(key: &str, what: &str, before: String, after: String) -> Json {
    let (b, a) = (crate::sources::mask_text(&before), crate::sources::mask_text(&after));
    let (b, a) = if a == b && before != after { ("a password (not shown)".to_string(), "another password (not shown)".to_string()) } else { (b, a) };
    json!({ "at": key, "what": what, "before": b, "after": a })
}

/// A line whose two values read alike (`"1"` and `1`) shows them as they are written.
fn told(key: &str, what: &str, b: &Json, a: &Json, say: impl Fn(&Json) -> String) -> Json {
    let (x, y) = (say(b), say(a));
    if x == y { line(key, what, b.to_string(), a.to_string()) } else { line(key, what, x, y) }
}

/// Every difference between two values of one key.
fn lines(kind: &str, key: &str, name: &str, b: &Json, a: &Json) -> Vec<Json> {
    if equal(b, a) {
        return vec![];
    }
    let top = key.split('.').next().unwrap_or(key);
    let list = |v: &Json| v.as_array().cloned().unwrap_or_default();
    match (top, b, a) {
        ("private", ..) if top == key => {
            let w = |v: &Json| if v == &Json::Bool(true) { "only those who ask for what is private" } else { "AI apps and exports" };
            vec![line(key, name, w(b).into(), w(a).into())]
        }
        ("severity", Json::String(x), Json::String(y)) if kind == "rule" => vec![line(key, name, words::severity_word(x).into(), words::severity_word(y).into())],
        ("approvals", ..) if top == key => {
            let w = |v: &Json| {
                let t = serde_json::from_value::<Vec<Approval>>(v.clone()).map(|l| Approval::words(&l)).unwrap_or_else(|_| plain(v));
                if t.is_empty() { "nobody".to_string() } else { t }
            };
            vec![told(key, name, b, a, w)]
        }
        ("may_be_called_by", ..) if top == key => vec![told(key, name, b, a, |v| if empty(v) { "any caller".into() } else { plain(v) })],
        // a map says which of its keys
        (_, Json::Object(_) | Json::Null, Json::Object(_) | Json::Null) => {
            let none = Map::new();
            let (bo, ao) = (b.as_object().unwrap_or(&none), a.as_object().unwrap_or(&none));
            let keys: Vec<&String> = bo.keys().chain(ao.keys().filter(|k| !bo.contains_key(*k))).collect();
            keys.into_iter()
                .flat_map(|k| {
                    let path = format!("{}.{}", key, k);
                    // a word of its own (the table), or the path to it (window › days)
                    let own = what(kind, &path);
                    let said = if own == k.replace('_', " ") { format!("{} › {}", name, k.replace('_', " ")) } else { own };
                    lines(kind, &path, &said, bo.get(k).unwrap_or(&Json::Null), ao.get(k).unwrap_or(&Json::Null))
                })
                .collect()
        }
        (_, Json::Array(_) | Json::Null, Json::Array(_) | Json::Null) => {
            let (bl, al) = (list(b), list(a));
            let gone: Vec<&Json> = bl.iter().filter(|x| !al.contains(x)).collect();
            let new: Vec<&Json> = al.iter().filter(|x| !bl.contains(x)).collect();
            let say = |v: &Json| item(top, v);
            let short = bl.iter().chain(&al).all(|v| !v.is_object() && !v.is_array()) && bl.len().max(al.len()) <= 12;
            if short || (gone.is_empty() && new.is_empty()) {
                // short and plain, or the same entries in another order (or one of them twice)
                vec![told(key, name, b, a, |v| list(v).iter().map(say).collect::<Vec<_>>().join(", "))]
            } else if key == "instances" && gone.iter().chain(&new).all(|v| v.is_object()) {
                // rows (0.4.18): a row kept under its key is changed field by field, never "taken out" and added again
                rows_lines(kind, key, name, &gone, &new, &[])
            } else if gone.len() == new.len() {
                gone.iter().zip(&new).map(|(x, y)| told(key, name, x, y, say)).collect()
            } else {
                gone.iter().map(|x| line(key, name, say(x), String::new())).chain(new.iter().map(|x| line(key, name, String::new(), say(x)))).collect()
            }
        }
        _ => vec![told(key, name, b, a, plain)],
    }
}

/// What names one row: its first field and that field's value (`client_id`, `acme`), as rows are written key first; every
/// field of the key when it is `several`.
fn row_id(v: &Json, several: &[String]) -> Option<Vec<(String, Json)>> {
    let row = v.as_object()?;
    if !several.is_empty() {
        return several.iter().map(|k| Some((k.clone(), row.get(k)?.clone()))).collect();
    }
    row.iter().next().filter(|(k, _)| k.as_str() != "decided").map(|(k, v)| vec![(k.clone(), v.clone())])
}

/// The fields of an entity's key when it has more than one, else none.
fn several_keys(entity: &Map) -> Vec<String> {
    let all: Vec<String> = entity.get("properties").and_then(|p| p.as_object()).into_iter().flatten().filter(|(_, p)| p["key"] == true).map(|(f, _)| f.clone()).collect();
    if all.len() > 1 { all } else { vec![] }
}

/// Rows that differ (0.4.18): one under the same key before and after is changed, each field that differs a
/// line of its own ("row acme › status"); one that is only before is taken out, one only after is added.
fn rows_lines(kind: &str, key: &str, name: &str, gone: &[&Json], new: &[&Json], several: &[String]) -> Vec<Json> {
    let mut out = Vec::new();
    let mut paired: Vec<usize> = Vec::new();
    for x in gone {
        let mate = row_id(x, several).and_then(|id| new.iter().position(|y| row_id(y, several).as_ref() == Some(&id)).filter(|j| !paired.contains(j)).map(|j| (id, j)));
        match mate {
            Some((id, j)) => {
                paired.push(j);
                let id = id.iter().map(|(_, v)| plain(v)).collect::<Vec<_>>().join(", ");
                let row = format!("row {}", id);
                out.extend(lines(kind, &format!("{}.{}", key, id), &row, x, new[j]).into_iter().map(|mut d| {
                    // "row acme › status", from the map's own words for each key
                    if let Some(w) = d["what"].as_str().map(|w| w.to_string()) {
                        if !w.starts_with(&row) {
                            d["what"] = json!(format!("{} › {}", row, w));
                        }
                    }
                    d
                }));
            }
            None => out.push(with_row(line(key, name, item("instances", x), String::new()), x)),
        }
    }
    for (j, y) in new.iter().enumerate() {
        if !paired.contains(&j) {
            out.push(with_row(line(key, name, String::new(), item("instances", y)), y));
        }
    }
    out
}

/// A row added or taken out, as its fields (0.4.19), for the review to show the rows as a small table: who decided
/// it is said apart, and a password in a value is shown as in the line's words.
fn with_row(mut d: Json, row: &Json) -> Json {
    let fields: Map = row
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "decided")
        .map(|(k, v)| (k.clone(), match v { Json::String(s) => json!(crate::sources::mask_text(s)), Json::Null => Json::Null, other => json!(crate::sources::mask_text(&plain(other))) }))
        .collect();
    d["row"] = Json::Object(fields);
    d
}

/// Every key two definitions differ in, the weighty ones first. `skip`: keys with a place of their own.
fn all_lines(kind: &str, b: &Json, a: &Json, skip: &[&str]) -> Vec<Json> {
    let none = Map::new();
    let (bo, ao) = (b.as_object().unwrap_or(&none), a.as_object().unwrap_or(&none));
    let mut out: Vec<Json> = Vec::new();
    for k in bo.keys().chain(ao.keys().filter(|k| !bo.contains_key(*k))).filter(|k| !skip.contains(&k.as_str())) {
        let (x, y) = (bo.get(k).unwrap_or(&Json::Null), ao.get(k).unwrap_or(&Json::Null));
        // rows with a key of several fields are told apart by all of them: one day has a row for each campaign
        let several = if k == "instances" { several_keys(ao) } else { vec![] };
        let only = |l: &Json, other: &Json| l.as_array().into_iter().flatten().filter(|r| !other.as_array().is_some_and(|o| o.contains(r))).cloned().collect::<Vec<Json>>();
        let (gone, new) = if several.is_empty() { (vec![], vec![]) } else { (only(x, y), only(y, x)) };
        if !gone.is_empty() || !new.is_empty() {
            out.extend(rows_lines(kind, k, &what(kind, k), &gone.iter().collect::<Vec<_>>(), &new.iter().collect::<Vec<_>>(), &several));
        } else if !(empty(x) && empty(y)) {
            out.extend(lines(kind, k, &what(kind, k), x, y));
        }
    }
    weighty_first(&mut out);
    out
}

/// Every key of a definition that is new (`gone`: that goes), one value each.
fn one_side(kind: &str, j: &Json, skip: &[&str], gone: bool) -> Vec<Json> {
    let mut out = all_lines(kind, &Json::Null, j, skip);
    // a field that is no key and may be empty, as any is
    out.retain(|d| !(d["after"] == "false" && [".key", ".required"].iter().any(|k| text(d, "at").ends_with(k))));
    out.iter_mut().for_each(|d| only(d, gone));
    out
}

/// A line with the value of the side that is there; the other side has no such thing at all.
fn only(d: &mut Json, gone: bool) {
    let v = d["after"].take();
    d["before"] = if gone { v.clone() } else { json!("") };
    d["after"] = if gone { json!("") } else { v };
}

fn top_key(d: &Json) -> &str {
    d["at"].as_str().unwrap_or("").split('.').next().unwrap_or("")
}

fn weighty_first(out: &mut [Json]) {
    out.sort_by_key(|d| WEIGHTY.iter().position(|w| *w == top_key(d)).unwrap_or(WEIGHTY.len()));
}

/// The key a line of `compare` is about; `None` for one that says only that something changed, and for
/// the decided facts, which it lists only when they are new.
fn key_of(d: &Json) -> Option<&'static str> {
    if d["after"] == "changed" {
        return None;
    }
    Some(match d["what"].as_str().unwrap_or("") {
        "description" => "description",
        "owner" => "owner",
        "grain" => "grain",
        "caveats" => "caveats",
        "basis" => "basis",
        "name" => "name",
        "cardinality" => "cardinality",
        "kind" => "kind",
        "path" => "path",
        "server" => "server",
        "authority" => "authority",
        "sensitivity" => "sensitivity",
        "retention" => "retention",
        "type" => "type",
        "key" => "key",
        "required" => "required",
        "area" => "area",
        "why" => "rationale",
        "the rule" => "rule",
        "what it does" => "severity",
        "applies to" => "applies_to",
        "what it means" => "means",
        "points to" => "to",
        "a kind of" => "extends",
        "how it is counted" => "how",
        "where rows come from" => "rows",
        _ => return None,
    })
}

/// `compare`'s lines, each with its key, and a line for every key they leave out.
fn filled(kind: &str, had: &Json, b: &Json, a: &Json, skip: &[&str]) -> Vec<Json> {
    let mut out: Vec<Json> = Vec::new();
    for d in had.as_array().into_iter().flatten() {
        if let Some(k) = key_of(d).filter(|_| d["before"] != d["after"]) {
            let mut d = d.clone();
            d["at"] = json!(k);
            out.push(d);
        }
    }
    // the sentence about the rows names the source and the table
    let in_rows = |d: &Json| matches!(d["at"].as_str(), Some("source.connection" | "source.table" | "source.tool")) && out.iter().any(|r| r["at"] == "rows" && ["before", "after"].iter().all(|s| r[s].as_str().unwrap_or("").contains(d[s].as_str().unwrap_or(""))));
    let more: Vec<Json> = all_lines(kind, b, a, skip).into_iter().filter(|d| !out.iter().any(|o| o["at"] == d["at"]) && !in_rows(d)).collect();
    out.extend(more);
    weighty_first(&mut out);
    out
}

/// "skips, approvals and description changed", in the keys' own names.
fn summary(diffs: &[Json]) -> String {
    let mut names: Vec<String> = Vec::new();
    for d in diffs {
        let n = match d["at"].as_str().unwrap_or("") {
            "how" => "how it is counted".to_string(),
            "rows" => "where its rows come from".to_string(),
            // a row's own fields are said once, as its rows (0.4.18): the line below each names the row and field
            k if k == "instances" || k.starts_with("instances.") => "its rows".to_string(),
            k => k.split('.').map(|p| p.replace('_', " ")).collect::<Vec<_>>().join(" › "),
        };
        if !names.contains(&n) {
            names.push(n);
        }
    }
    match names.as_slice() {
        [] => String::new(),
        [one] if one == "description" => "described differently".into(),
        [one] => format!("{} changed", one),
        [all @ .., last] if names.len() <= 4 => format!("{} and {} changed", all.join(", "), last),
        _ => format!("{} and {} more changed", names[..3].join(", "), names.len() - 3),
    }
}

// ---------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------

fn json_of<T: serde::Serialize>(v: &T) -> Json {
    serde_json::to_value(v).unwrap_or_default()
}

/// What two versions of one field differ in. Its type's words say the unit of a number and the values
/// of a list too.
fn field_lines(b: &Property, a: &Property) -> Vec<Json> {
    let (wb, wa) = (words::type_word(b), words::type_word(a));
    let number = |p: &Property| matches!(p.kind.as_str(), "integer" | "number");
    let mut skip: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    if wb != wa {
        out.push(line("type", "type", wb, wa));
        skip.push("type");
        if number(b) && number(a) {
            skip.push("unit");
        }
        if b.kind == "enum" && a.kind == "enum" {
            skip.push("values");
        }
    }
    let flag = |k: &str, was: bool, is: bool, yes: &str, no: &str| (was != is).then(|| line(k, k, if was { yes } else { no }.into(), if is { yes } else { no }.into()));
    out.extend(flag("key", b.key, a.key, "the key", "not the key"));
    out.extend(flag("required", b.required, a.required, "true", "false"));
    skip.extend(["key", "required"]);
    out.extend(all_lines("field", &json_of(b), &json_of(a), &skip));
    weighty_first(&mut out);
    out
}

/// What a new field says besides its type, its description and that it is the key.
fn new_field_lines(p: &Property) -> Vec<Json> {
    let mut skip = vec!["type", "description", "key"];
    if matches!(p.kind.as_str(), "integer" | "number") {
        skip.push("unit");
    }
    if p.kind == "enum" {
        skip.push("values");
    }
    one_side("field", &json_of(p), &skip, false)
}

type Fields = Vec<(String, Property)>;

/// The fields of one entity or field set, before and after, from `compare`'s list (`had`), which pairs a
/// renamed one with the one it was: each with everything that differs.
fn fields(had: &Json, b: &Fields, a: &Fields) -> Vec<Json> {
    let get = |l: &Fields, n: &str| l.iter().find(|(x, _)| x == n).map(|(_, p)| p.clone());
    let mut out: Vec<Json> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for f in had.as_array().into_iter().flatten() {
        let mut f = f.clone();
        let name = text(&f, "name").to_string();
        let was = if f["op"] == "rename" { text(&f, "from").to_string() } else { name.clone() };
        let diffs = match (f["op"].as_str().unwrap_or(""), get(b, &was), get(a, &name)) {
            ("add", _, Some(p)) => new_field_lines(&p),
            ("change" | "rename", Some(x), Some(y)) => field_lines(&x, &y),
            ("remove", Some(p), _) => {
                let mut l = new_field_lines(&p);
                l.iter_mut().for_each(|d| only(d, true));
                l
            }
            _ => vec![],
        };
        if !diffs.is_empty() {
            f["diffs"] = json!(diffs);
        }
        seen.insert(name);
        out.push(f);
    }
    for (n, y) in a.iter().filter(|(n, _)| !seen.contains(n)) {
        if let Some(diffs) = get(b, n).map(|x| field_lines(&x, y)).filter(|d| !d.is_empty()) {
            out.push(json!({ "op": "change", "name": n, "type": words::type_word(y), "description": y.description, "diffs": diffs }));
        }
    }
    out
}

/// Fields of a field set, which `compare` doesn't look at.
fn set_fields(b: &Fields, a: &Fields) -> Vec<Json> {
    let has = |l: &Fields, n: &str| l.iter().any(|(x, _)| x == n);
    let had: Vec<Json> = a.iter().filter(|(n, _)| !has(b, n)).map(|(n, p)| field_json("add", n, p)).chain(b.iter().filter(|(n, _)| !has(a, n)).map(|(n, p)| field_json("remove", n, p))).collect();
    fields(&json!(had), b, a)
}

fn set_props(s: &FieldSet) -> Fields {
    s.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect()
}

// ---------------------------------------------------------------------------
// The definitions
// ---------------------------------------------------------------------------

/// Each kind's definitions as they are written out, by name, and the keys that have a place of their own.
fn definitions(o: &Ontology, kind: &str) -> BTreeMap<String, Json> {
    fn all<'a, T: serde::Serialize + 'a>(it: impl Iterator<Item = (String, &'a T)>) -> BTreeMap<String, Json> {
        it.map(|(n, d)| (n, json_of(d))).collect()
    }
    match kind {
        "entity" => all(o.types.values().map(|t| (t.name.clone(), t))),
        "link" => all(o.relationships.iter().map(|r| (r.qualified(), r))),
        "metric" => all(o.metrics.values().map(|m| (m.name.clone(), m))),
        "rule" => all(o.constraints.values().map(|c| (c.id.clone(), c))),
        "function" => all(o.functions.values().map(|f| (f.name.clone(), f))),
        "action" => all(o.actions.values().map(|a| (a.name.clone(), a))),
        "area" => all(o.manifest.domains.iter().map(|d| (d.name.clone(), d))),
        "field_set" => all(o.field_sets.values().map(|s| (s.name.clone(), s))),
        "source" => o.sources.values().map(|s| (s.connection.clone(), source_json(s))).collect(),
        _ => BTreeMap::new(),
    }
}

/// A source with its settings under one key and no password in an address.
fn source_json(s: &crate::schema::SourceDef) -> Json {
    let mut j = json_of(s);
    crate::sources::mask_location(s, &mut j);
    if let Some(o) = j.as_object_mut() {
        o.retain(|k, _| !s.config.contains_key(k));
    }
    j
}

/// A source's settings, one line each. A value that could be a secret is never shown, not even here.
fn setting_lines(b: Option<&crate::schema::SourceDef>, a: Option<&crate::schema::SourceDef>) -> Vec<Json> {
    let shown = |s: &crate::schema::SourceDef, k: &str| crate::sources::safe_config(s).get(k).cloned().unwrap_or(Json::Null);
    let keys: BTreeSet<&String> = b.iter().chain(a.iter()).flat_map(|s| s.config.keys()).collect();
    let mut out = Vec::new();
    for k in keys.into_iter().filter(|k| b.and_then(|s| s.config.get(*k)) != a.and_then(|s| s.config.get(*k))) {
        let of = |s: Option<&crate::schema::SourceDef>| s.map(|s| shown(s, k)).unwrap_or(Json::Null);
        let (x, y) = (of(b), of(a));
        let (key, name) = (format!("config.{}", k), k.replace('_', " "));
        let said = lines("source", &key, &name, &x, &y);
        if said.is_empty() {
            out.push(line(&key, &name, "a value that could be a secret (not shown)".into(), "another one (not shown)".into()));
        }
        out.extend(said);
    }
    out
}

/// The keys of a definition its row on the screen already says when it is new.
fn shown_when_new(kind: &str) -> &'static [&'static str] {
    match kind {
        "entity" => &["entity", "description", "properties", "relationships", "file"],
        "link" => &["name", "from", "to", "cardinality", "description", "file"],
        "metric" => &["metric", "description", "grain", "owner", "basis", "caveats", "sql", "file"],
        "rule" => &["id", "name", "applies_to", "severity", "rationale", "rule", "file"],
        "source" => &["connection", "kind", "server", "description", "file"],
        "function" => &["function", "description", "file"],
        "action" => &["action", "description", "file"],
        "area" => &["name", "description", "entities"],
        "field_set" => &["field_set", "description", "properties", "file"],
        "word" => &["term", "means", "decided"],
        _ => &[],
    }
}

/// The keys that have a place of their own when a definition is compared with what it was.
fn own_place(kind: &str) -> &'static [&'static str] {
    match kind {
        // its links are links, its fields fields
        "entity" => &["entity", "properties", "relationships"],
        "link" => &["name", "from"],
        "metric" => &["metric"],
        "rule" => &["id"],
        "source" => &["connection"],
        "function" => &["function"],
        "action" => &["action"],
        "area" => &["name", "entities"],
        "field_set" => &["field_set", "properties"],
        _ => &[],
    }
}

fn label_of(kind: &str, name: &str, j: &Json) -> String {
    match kind {
        "rule" if !text(j, "name").is_empty() => text(j, "name").to_string(),
        "rule" | "source" | "area" => name.to_string(),
        "link" => link_label(text(j, "from"), text(j, "name"), text(j, "to")),
        _ => label(name),
    }
}

const KINDS: [&str; 9] = ["area", "entity", "field_set", "link", "metric", "rule", "source", "function", "action"];

/// `compare`, and everything it leaves out. What stops being private and what changed of the space
/// itself (its description is the first thing an agent reads, its time zone is what `today()` means) come
/// first, so the headline names them.
pub fn compare_whole(before: &Ontology, after: &Ontology) -> Vec<Json> {
    let mut had = compare(before, after);
    renumbered(before, after, &mut had);
    words_by_scope(before, after, &mut had);
    let ren: HashMap<String, String> = had.iter().filter(|c| c["kind"] == "entity" && c["op"] == "rename").map(|c| (text(c, "from").to_string(), text(c, "name").to_string())).collect();

    let shown_now = made_public(before, after, &had, &ren);
    let mut listed: Vec<Json> = Vec::new();
    for kind in KINDS {
        // one that goes is looked up as it was; a link of a renamed entity is compared under the new name
        let (as_was, a) = (definitions(before, kind), definitions(after, kind));
        let mut b = as_was.clone();
        if kind == "link" {
            for (old, new) in &ren {
                let own: Vec<String> = b.keys().filter(|n| n.strip_prefix(old.as_str()).is_some_and(|l| l.starts_with('.'))).cloned().collect();
                for n in own {
                    if let Some(j) = b.remove(&n) {
                        b.insert(format!("{}{}", new, &n[old.len()..]), j);
                    }
                }
            }
        }
        let mut done: HashSet<String> = HashSet::new();
        for c in had.iter().filter(|c| c["kind"] == kind) {
            let mut c = c.clone();
            let name = text(&c, "name").to_string();
            let op = text(&c, "op").to_string();
            let was = match op.as_str() {
                "rename" => text(&c, "from").to_string(),
                _ => name.clone(),
            };
            if !name.is_empty() {
                done.insert(name.clone());
            }
            const NOT_THERE: &Json = &Json::Null;
            match op.as_str() {
                "add" => new_one(kind, &name, a.get(&name).unwrap_or(NOT_THERE), after, &mut c),
                "remove" => gone_one(kind, &name, as_was.get(&name).unwrap_or(NOT_THERE), before, &mut c),
                // the order of the areas, which is no definition's
                _ if name.is_empty() => {}
                // one side not found by its name is listed whole: a row never goes out with nothing under it
                _ => {
                    if !changed(kind, (&was, b.get(&was).unwrap_or(NOT_THERE)), (&name, a.get(&name).unwrap_or(NOT_THERE)), (before, after), &shown_now, &mut c) {
                        continue;
                    }
                }
            }
            listed.push(c);
        }
        for (name, y) in a.iter().filter(|(n, _)| !done.contains(*n)) {
            let mut c = match b.get(name) {
                Some(x) if x == y && kind != "entity" && kind != "source" => continue,
                Some(_) => json!({ "kind": kind, "op": "change", "name": name, "label": label_of(kind, name, y) }),
                // of these kinds `compare` lists every new one; a field set it doesn't know
                None if kind == "field_set" => json!({ "kind": kind, "op": "add", "name": name, "label": label(name), "description": y["description"], "sentence": y["description"] }),
                None => continue,
            };
            if kind == "rule" {
                c["applies_to"] = y["applies_to"].clone();
            }
            let keep = match b.get(name) {
                Some(x) => changed(kind, (name, x), (name, y), (before, after), &shown_now, &mut c),
                None => {
                    new_one(kind, name, y, after, &mut c);
                    true
                }
            };
            if keep {
                listed.push(c);
            }
        }
        if kind == "field_set" {
            for (name, x) in b.iter().filter(|(n, _)| !a.contains_key(*n)) {
                let mut c = json!({ "kind": kind, "op": "remove", "name": name, "label": label(name), "uses": after.types.values().filter(|t| json_of(&t.includes).to_string().contains(&format!("\"{}\"", name))).map(|t| format!("the entity {}", t.name)).collect::<Vec<_>>() });
                gone_one(kind, name, x, before, &mut c);
                listed.push(c);
            }
        }
    }
    listed.extend(had.into_iter().filter(|c| c["kind"] == "word"));

    let mut out: Vec<Json> = Vec::new();
    for (i, was) in shown_now {
        // "The link Crew.first_shift"; an entity goes by its name alone
        let said = if i.words() == i.name { i.words() } else { format!("The {}", i.words()) };
        let words = if was == i.name { said } else { format!("{} ({} before)", said, was) };
        out.push(json!({ "kind": "private", "op": "change", "of_kind": kind_of(i.kind), "name": i.name, "label": i.name, "diffs": [{ "at": "private", "what": "private", "before": "private", "after": "no longer private" }], "sentence": format!("{} is no longer private: AI apps and exports read it.", words), "summary": "no longer private" }));
    }
    out.extend(whole_space(before, after));
    out.extend(listed);
    out
}

/// What stops being private, each with the name it had: also what got a new name on the way, and a link
/// whose entity did.
fn made_public(before: &Ontology, after: &Ontology, had: &[Json], ren: &HashMap<String, String>) -> Vec<(crate::private::Item, String)> {
    crate::private::made_public_as(before, after, &|i| {
        let row = had.iter().find(|c| c["op"] == "rename" && text(c, "kind") == kind_of(i.kind) && text(c, "from") == i.name);
        let name = row.map(|c| text(c, "name").to_string());
        let link = || i.name.split_once('.').and_then(|(e, l)| Some(format!("{}.{}", ren.get(e)?, l))).filter(|_| i.kind == crate::private::Kind::Link);
        crate::private::Item::new(i.kind, name.or_else(link).unwrap_or_else(|| i.name.clone()))
    })
}

const ALL_PRIVATE: [crate::private::Kind; 10] = {
    use crate::private::Kind as P;
    [P::Entity, P::Link, P::Guardrail, P::Action, P::Metric, P::Function, P::Source, P::Word, P::Area, P::FieldSet]
};

/// What changed of `ontology.yaml`'s own keys (its areas are listed as areas), the policy, and people.
fn whole_space(before: &Ontology, after: &Ontology) -> Vec<Json> {
    let mut out = Vec::new();
    let (b, a) = (json_of(&before.manifest), json_of(&after.manifest));
    let diffs = all_lines("space", &b, &a, &["areas", "policy"]);
    if !diffs.is_empty() {
        let mut names: Vec<&str> = diffs.iter().filter_map(|d| d["what"].as_str()).collect();
        names.dedup();
        let said = if names.len() > 3 { format!("{} and {} more", names[..3].join(", "), names.len() - 3) } else { names.join(", ") };
        out.push(json!({ "kind": "space", "op": "change", "name": after.manifest.name, "label": "the space itself", "diffs": diffs, "summary": format!("{} changed", said) }));
    }
    let diffs = lines("space", "policy", "entry", b.get("policy").unwrap_or(&Json::Null), a.get("policy").unwrap_or(&Json::Null));
    if !diffs.is_empty() {
        out.push(json!({ "kind": "policy", "op": "change", "name": "policy", "label": "the space's policy", "diffs": diffs, "summary": "changed" }));
    }
    let people = |o: &Ontology| o.people.as_ref().map(json_of).unwrap_or(Json::Null);
    let (b, a) = (people(before), people(after));
    let by_name = |v: &Json| -> Json { v["people"].as_array().map(|l| Json::Object(l.iter().map(|p| (text(p, "name").to_string(), p.clone())).collect())).unwrap_or(Json::Null) };
    let mut diffs = Vec::new();
    let (bp, ap) = (by_name(&b), by_name(&a));
    let none = Map::new();
    let (bo, ao) = (bp.as_object().unwrap_or(&none), ap.as_object().unwrap_or(&none));
    for n in bo.keys().chain(ao.keys().filter(|k| !bo.contains_key(*k))) {
        let (x, y) = (bo.get(n).unwrap_or(&Json::Null), ao.get(n).unwrap_or(&Json::Null));
        if !equal(x, y) {
            diffs.push(told("people", n, x, y, plain));
        }
    }
    diffs.extend(lines("people", "not_same", "not the same person", b.get("not_same").unwrap_or(&Json::Null), a.get("not_same").unwrap_or(&Json::Null)));
    if !diffs.is_empty() {
        out.push(json!({ "kind": "people", "op": "change", "name": "people", "label": "the list of people", "diffs": diffs, "summary": "changed" }));
    }
    out
}

/// A new definition's row, with the keys it doesn't say.
fn new_one(kind: &str, name: &str, j: &Json, after: &Ontology, c: &mut Json) {
    let mut diffs = one_side(kind, j, shown_when_new(kind), false);
    // where it reads and which rows, when its sentence says them already; a link has no such sentence
    let told = format!("{} {}", text(c, "binding"), text(c, "sentence"));
    diffs.retain(|d| !(text(d, "at").starts_with("source.") && !text(d, "after").is_empty() && super::word_in(&told, text(d, "after"))));
    match kind {
        "source" => diffs.extend(after.sources.get(name).map(|s| setting_lines(None, Some(s))).unwrap_or_default()),
        "entity" => {
            if let Some(t) = after.types.get(name) {
                c["fields"] = json!(fields(&c["fields"], &vec![], &props(t)));
            }
        }
        "field_set" => {
            if let Some(s) = after.field_sets.get(name) {
                c["fields"] = json!(set_fields(&vec![], &set_props(s)));
            }
        }
        _ => {}
    }
    if !diffs.is_empty() {
        c["diffs"] = json!(diffs);
    }
}

/// A definition that goes, with all it said: what decides something (who approved it, what was restricted)
/// in `diffs`, the rest in `said`. One like it under another name may be new beside it.
fn gone_one(kind: &str, name: &str, j: &Json, before: &Ontology, c: &mut Json) {
    let skip: Vec<&str> = own_place(kind).iter().copied().filter(|k| *k != "entities").chain(["file"]).collect();
    let mut all = one_side(kind, j, &skip, true);
    match kind {
        "source" => all.extend(setting_lines(before.sources.get(name), None)),
        "entity" => {
            if let Some(t) = before.types.get(name) {
                let own: Fields = t.local_properties().map(|(n, p)| (n.clone(), p.normalize())).collect();
                c["fields"] = json!(fields(&json!(own.iter().map(|(n, p)| field_json("remove", n, p)).collect::<Vec<_>>()), &own, &vec![]));
            }
        }
        "field_set" => {
            if let Some(s) = before.field_sets.get(name) {
                c["fields"] = json!(set_fields(&set_props(s), &vec![]));
            }
        }
        _ => {}
    }
    let (weighty, rest): (Vec<Json>, Vec<Json>) = all.into_iter().partition(|d| WEIGHTY.contains(&top_key(d)));
    c["diffs"] = json!(weighty);
    c["said"] = json!(rest);
}

/// What a private definition's kind is called among the changes.
fn kind_of(k: crate::private::Kind) -> &'static str {
    use crate::private::Kind as P;
    match k {
        P::Entity => "entity",
        P::Link => "link",
        P::Guardrail => "rule",
        P::Action => "action",
        P::Metric => "metric",
        P::Function => "function",
        P::Source => "source",
        P::Word => "word",
        P::Area => "area",
        P::FieldSet => "field_set",
        _ => "",
    }
}

/// A changed (or renamed) definition's row, with every key that differs. `false`: nothing of its own did.
fn changed(kind: &str, (was, x): (&str, &Json), (name, y): (&str, &Json), (before, after): (&Ontology, &Ontology), shown_now: &[(crate::private::Item, String)], c: &mut Json) -> bool {
    let mut diffs = filled(kind, &c["diffs"], x, y, own_place(kind));
    // its row among what stops being private says it (this one's, not another kind's of the same name)
    if empty(&y["private"]) && shown_now.iter().any(|(i, _)| kind_of(i.kind) == kind && (i.name == name || i.name == was)) {
        diffs.retain(|d| d["at"] != "private");
    }
    let mut own_fields = 0;
    match kind {
        "entity" => {
            if let (Some(b), Some(a)) = (before.types.get(was), after.types.get(name)) {
                let mut f = fields(&c["fields"], &props(b), &props(a));
                // written on the kind itself now and on its parent before, or the other way: it says the same
                // today, and no longer follows the same one
                for (n, p) in props(a).iter().filter(|(n, _)| b.properties.contains_key(n) && b.inherited.contains_key(n) != a.inherited.contains_key(n)) {
                    if !f.iter().any(|x| x["name"] == n.as_str()) {
                        let on = |t: &TypeDef| label(t.inherited.get(n).unwrap_or(&t.name));
                        f.push(json!({ "op": "change", "name": n, "type": words::type_word(p), "description": p.description, "diffs": [line("written", "written on", on(b), on(a))] }));
                    }
                }
                own_fields = f.len();
                c["fields"] = json!(f);
            }
        }
        "field_set" => {
            if let (Some(b), Some(a)) = (before.field_sets.get(was), after.field_sets.get(name)) {
                let f = set_fields(&set_props(b), &set_props(a));
                own_fields = f.len();
                c["fields"] = json!(f);
            }
        }
        "source" => {
            if let (Some(b), Some(a)) = (before.sources.get(was), after.sources.get(name)) {
                let masked_only = |p: &Option<String>, q: &Option<String>| p != q && crate::sources::masked(p) == crate::sources::masked(q);
                for (k, p, q) in [("path", &b.path, &a.path), ("server", &b.server, &a.server)] {
                    if masked_only(p, q) && !diffs.iter().any(|d| d["at"] == k) {
                        diffs.push(json!({ "at": k, "what": k, "before": "a password (not shown)", "after": "another password (not shown)" }));
                    }
                }
                diffs.extend(setting_lines(Some(b), Some(a)));
            }
        }
        "area" => {
            // an entity that moves, comes or goes has a row of its own
            let of = |j: &Json| -> BTreeSet<String> { j["entities"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect() };
            let (b, a) = (of(x), of(y));
            let there = |o: &Ontology, e: &str| o.type_(e).is_some();
            let told_already = |e: &&String| there(before, e) != there(after, e) || (there(after, e) && before.domain_of(e) != after.domain_of(e));
            if b.symmetric_difference(&a).any(|e| !told_already(&e)) {
                diffs.extend(lines(kind, "entities", "entities", &x["entities"], &y["entities"]));
            }
        }
        _ => {}
    }
    if diffs.is_empty() && own_fields == 0 && c["op"] != "rename" && c["sentence"].is_null() {
        return false;
    }
    let said = summary(&diffs);
    match kind {
        "entity" | "field_set" => {
            // its own words (fields added, a kind of, where it moves), then the keys they don't cover
            let more: Vec<Json> = diffs.iter().filter(|d| !matches!(d["at"].as_str(), Some("description" | "area" | "rows" | "extends"))).cloned().collect();
            let own = text(c, "summary").to_string();
            let own = if own == UNLISTED || own.is_empty() {
                let changed = c["fields"].as_array().map(|f| f.len()).unwrap_or(0);
                let words_changed = diffs.iter().any(|d| d["at"] == "description");
                [(changed > 0).then(|| format!("{} changed", plural(changed, "field"))), words_changed.then(|| "described differently".to_string())].into_iter().flatten().collect::<Vec<_>>().join(", ")
            } else {
                own
            };
            let more = summary(&more);
            let renamed = if c["op"] == "rename" { text(c, "sentence").to_string() } else { String::new() };
            c["summary"] = json!([renamed, own, more].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "));
        }
        _ if said.is_empty() => {}
        "area" if !c["summary"].is_null() && diffs.len() == 1 => {}
        _ => c["summary"] = json!(if c["op"] == "rename" && !text(c, "sentence").is_empty() { format!("{}; {}", text(c, "sentence").trim_end_matches('.'), said) } else { said.clone() }),
    }
    if kind == "metric" && c["op"] == "change" {
        c["sentence"] = if said == "described differently" { json!(said) } else { Json::Null };
        c["words_only"] = json!(diffs.iter().all(|d| matches!(d["at"].as_str(), Some("description" | "caveats"))));
    }
    c["diffs"] = json!(diffs);
    true
}

/// A guardrail that only got another id: one row, not one that goes and one that comes.
fn renumbered(before: &Ontology, after: &Ontology, had: &mut Vec<Json>) {
    let shape = |c: &Constraint| {
        let mut j = json_of(c);
        if let Some(o) = j.as_object_mut() {
            o.remove("id");
            o.remove("file");
        }
        j
    };
    let gone: Vec<&Constraint> = before.constraints.values().filter(|c| !after.constraints.contains_key(&c.id)).collect();
    let mut new: Vec<&Constraint> = after.constraints.values().filter(|c| !before.constraints.contains_key(&c.id)).collect();
    for g in gone {
        let Some(i) = new.iter().position(|n| shape(n) == shape(g)) else { continue };
        let n = new.remove(i);
        had.retain(|c| !(c["kind"] == "rule" && (c["name"] == g.id.as_str() || c["name"] == n.id.as_str())));
        had.push(json!({ "kind": "rule", "op": "rename", "name": n.id, "from": g.id, "label": if n.name.is_empty() { n.id.clone() } else { n.name.clone() }, "applies_to": n.applies_to, "sentence": format!("its id is {} instead of {}, and it says the same", n.id, g.id) }));
    }
}

/// The also-called words: `compare` knows one of each, and a word can mean one thing in one area and
/// another elsewhere (`in:`). Each is compared with the one it was.
fn words_by_scope(before: &Ontology, after: &Ontology, had: &mut Vec<Json>) {
    let by = |o: &Ontology| -> BTreeMap<String, Vec<GlossaryTerm>> {
        let mut m: BTreeMap<String, Vec<GlossaryTerm>> = BTreeMap::new();
        for g in &o.glossary {
            m.entry(g.term.to_lowercase()).or_default().push(g.clone());
        }
        m
    };
    let (b, a) = (by(before), by(after));
    let file = |g: &GlossaryTerm| {
        let mut j = json_of(g);
        j["file"] = json!(g.file_or_default());
        j
    };
    let keys: BTreeSet<&String> = b.keys().chain(a.keys()).collect();
    let mut out: Vec<Json> = Vec::new();
    for k in keys {
        let none = Vec::new();
        let (mut old, mut new): (Vec<&GlossaryTerm>, Vec<&GlossaryTerm>) = (b.get(k).unwrap_or(&none).iter().collect(), a.get(k).unwrap_or(&none).iter().collect());
        let many = old.len() > 1 || new.len() > 1;
        let of = |g: &GlossaryTerm| match g.scope.as_deref().filter(|_| many) {
            Some(s) => format!("{} (in {})", g.term, s),
            None => g.term.clone(),
        };
        let mut pairs: Vec<(&GlossaryTerm, &GlossaryTerm)> = Vec::new();
        for how in 0..3 {
            old.retain(|o| {
                let fits = new.iter().position(|n| match how {
                    0 => same(*o, *n),
                    1 => o.scope == n.scope,
                    _ => !many || o.means == n.means,
                });
                match fits {
                    Some(i) => {
                        pairs.push((o, new.remove(i)));
                        false
                    }
                    None => true,
                }
            });
        }
        for (o, n) in pairs {
            let diffs = filled("word", &Json::Null, &file(o), &file(n), &[]);
            if !diffs.is_empty() {
                out.push(json!({ "kind": "word", "op": "change", "name": n.term, "label": of(n), "diffs": diffs, "summary": summary(&diffs) }));
            }
        }
        for n in new {
            let facts: Vec<String> = n.decided.iter().map(decided_line).collect();
            let tail = if facts.is_empty() { String::new() } else { format!("; decided {}", facts.join("; ")) };
            let mut c = json!({ "kind": "word", "op": "add", "name": n.term, "label": of(n), "means": n.means, "sentence": format!("people say \"{}\" for {}{}", n.term, crate::review::words::means_words(after, &n.means), tail), "description": n.description, "decided": facts });
            let diffs = one_side("word", &json_of(n), shown_when_new("word"), false);
            if !diffs.is_empty() {
                c["diffs"] = json!(diffs);
            }
            out.push(c);
        }
        out.extend(old.iter().map(|o| {
            let mut c = json!({ "kind": "word", "op": "remove", "name": o.term, "label": of(o), "sentence": format!("\"{}\" will no longer mean {}", o.term, label(&o.means)) });
            gone_one("word", &o.term, &json_of(*o), before, &mut c);
            c
        }));
    }
    had.retain(|c| c["kind"] != "word");
    had.extend(out);
}

// ---------------------------------------------------------------------------
// What gets through now
// ---------------------------------------------------------------------------

/// "HR-001 (short_enough)"
fn rule_name(c: &Constraint) -> String {
    if c.name.trim().is_empty() || c.name == c.id { c.id.clone() } else { format!("{} ({})", c.id, c.name.trim()) }
}

/// What a change lets through that was stopped, asked about or hidden before, each as a sentence for the
/// top of the review; and what may, where Lorefile can't tell ("it may stop fewer"). A changed rule is not
/// here: whether another condition is weaker can't be told from its text, and the list has both texts.
pub fn lets_through(before: &Ontology, after: &Ontology, changes: &[Json]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let renamed = |kind: &str, name: &str| changes.iter().find(|c| c["kind"] == kind && c["op"] == "rename" && c["from"] == name).map(|c| text(c, "name").to_string()).unwrap_or_else(|| name.to_string());
    let did = |s: Severity| match s {
        Severity::Block => "It stopped an action",
        Severity::Warn => "It warned",
        Severity::Info => "It gave a note",
    };
    let mut gone: HashSet<&str> = HashSet::new();
    for was in before.constraints.values() {
        match after.constraints.get(&renamed("rule", &was.id)) {
            None => {
                gone.insert(&was.id);
                out.push(format!("{} is taken out. {} before.", rule_name(was), did(was.severity)));
            }
            Some(now) if now.severity < was.severity => out.push(format!("{} only {} now. {} before.", rule_name(now), if now.severity == Severity::Warn { "warns" } else { "gives a note" }, did(was.severity))),
            Some(_) => {}
        }
    }
    // the same guardrail, on other rows or another day: what the gate holds for a person too
    for l in edit::let_through(before, after, &|n| renamed("entity", n)) {
        let of = |id: &str| before.constraints.get(id).map(rule_name).unwrap_or_else(|| id.to_string());
        match l.what {
            edit::Loose::Rows(kind, id) => out.push(format!("Which rows are {} changes, and {} is on them: it may stop fewer.", label(&kind), of(&id))),
            edit::Loose::On(id) => out.push(format!("What {} is on changes: it may stop fewer.", of(&id))),
            edit::Loose::Day => out.push("The space's time zone changes, which decides what day a blocking guardrail reads: one may stop less.".into()),
            // said here for every guardrail, not only those that block; a changed rule is in the list
            edit::Loose::Said => {}
        }
    }
    // an action by its own name, or a new one that takes what one that goes took
    let takes = |a: &crate::schema::ActionDef| -> Vec<String> {
        let mut t: Vec<String> = a.inputs.values().map(|v| renamed("entity", v.trim())).collect();
        t.sort();
        t
    };
    for now in after.actions.values() {
        let plan = after.check_plan(now);
        let skipped = |id: &str| plan.skipped.iter().find(|(p, _)| p.rule.id == id).map(|(_, why)| if why.trim().is_empty() { String::new() } else { format!(" (skipped: {})", why.trim()) });
        let was: Vec<&crate::schema::ActionDef> = match before.actions.get(&now.name) {
            Some(was) => vec![was],
            None => {
                out.extend(plan.skipped.iter().map(|(p, why)| format!("The new action {} skips {}{}.", label(&now.name), rule_name(p.rule), if why.trim().is_empty() { String::new() } else { format!(": {}", why.trim().trim_end_matches('.')) })));
                before.actions.values().filter(|b| !after.actions.contains_key(&b.name) && !now.inputs.is_empty() && b.inputs.values().map(|v| renamed("entity", v.trim())).collect::<BTreeSet<_>>() == now.inputs.values().map(|v| v.trim().to_string()).collect() && takes(b).len() == now.inputs.len()).collect()
            }
        };
        for was in was {
            let mut said: Vec<String> = Vec::new();
            for p in before.check_plan(was).runs.iter().filter(|p| !gone.contains(p.rule.id.as_str())) {
                let id = renamed("rule", &p.rule.id);
                match plan.planned(&id) {
                    None => said.push(format!("{} no longer runs {}{}.", label(&now.name), rule_name(p.rule), skipped(&id).unwrap_or_default())),
                    Some(n) if was.name == now.name && p.runs_less_as(n, |i| now.input(i).is_some()) => said.push(format!("{} runs {} on less than before.", label(&now.name), rule_name(p.rule))),
                    Some(_) => {}
                }
            }
            said.extend(approvals_gone(&label(&now.name), &was.approvals, &now.approvals));
            said.extend(callers_added(&label(&now.name), &was.may_be_called_by, &now.may_be_called_by));
            if was.name != now.name && !said.is_empty() {
                out.push(format!("{} is gone, and {}, which takes the same, is new:", label(&was.name), label(&now.name)));
            }
            out.extend(said);
        }
    }
    for now in after.functions.values() {
        if let Some(was) = before.functions.get(&now.name) {
            out.extend(callers_added(&label(&now.name), &was.may_be_called_by, &now.may_be_called_by));
        }
    }
    let mut waived = |on: String, old: &[Waiver], new: &[Waiver]| {
        for w in new.iter().filter(|w| !old.iter().any(|o| o.rule.trim().eq_ignore_ascii_case(w.rule.trim()) && o.row == w.row && o.input == w.input)) {
            let rule = after.constraint(w.rule.trim()).map(rule_name).unwrap_or_else(|| w.rule.trim().to_string());
            out.push(format!("{} no longer holds for {} {}{}.", rule, on, w.row.trim(), if w.reason.trim().is_empty() { String::new() } else { format!(": {}", w.reason.trim().trim_end_matches('.')) }));
        }
    };
    let none: Vec<Waiver> = Vec::new();
    for t in after.types.values() {
        let old = before.types.values().find(|b| renamed("entity", &b.name) == t.name).map(|b| &b.waivers).unwrap_or(&none);
        waived(label(&t.name), old, &t.waivers);
    }
    for a in after.actions.values() {
        waived(format!("{}, row", label(&a.name)), before.actions.get(&a.name).map(|b| &b.waivers).unwrap_or(&none), &a.waivers);
    }
    let came: Vec<&TypeDef> = after.types.values().filter(|t| !before.types.contains_key(&t.name) && !changes.iter().any(|c| c["kind"] == "entity" && c["op"] == "rename" && c["name"] == t.name.as_str())).collect();
    let and = |l: &[String]| crate::validate::and_words(&l.iter().map(String::as_str).collect::<Vec<_>>());
    for was in before.types.values() {
        let masked_before = was.masked_fields();
        let name = renamed("entity", &was.name);
        let Some(now) = after.types.get(&name) else {
            // gone, and others came: one of them may be it
            if !masked_before.is_empty() && !came.is_empty() {
                out.push(format!("{} is gone, whose {} was restricted, and {} is new: AI apps may read there what they didn't before.", label(&was.name), and(&masked_before), and(&came.iter().map(|t| label(&t.name)).collect::<Vec<_>>())));
            }
            continue;
        };
        let moved = changes.iter().find(|c| c["kind"] == "entity" && c["name"] == name.as_str()).map(|c| c["fields"].clone()).unwrap_or_default();
        let masked: HashSet<String> = now.masked_fields().into_iter().collect();
        let fresh: Vec<String> = now.properties.keys().filter(|f| !was.properties.contains_key(*f) && !masked.contains(*f)).cloned().collect();
        for f in masked_before {
            let to = moved.as_array().into_iter().flatten().find(|x| x["op"] == "rename" && x["from"] == f.as_str()).map(|x| text(x, "name").to_string()).unwrap_or_else(|| f.clone());
            let word = was.properties.get(&f).and_then(|p| p.normalize().sensitivity).unwrap_or_default().trim().to_lowercase();
            if !now.properties.contains_key(&to) {
                let new = if fresh.is_empty() { String::new() } else { format!(" New there, and not restricted: {}.", and(&fresh)) };
                out.push(format!("{}'s {}, which was {}, is gone.{}", label(&name), f, word, new));
            } else if !masked.contains(&to) {
                out.push(format!("{}'s {} is no longer {}: AI apps read its values.", label(&name), to, word));
            }
        }
    }
    out.extend(changes.iter().filter(|c| c["kind"] == "private").filter_map(|c| c["sentence"].as_str().map(str::to_string)));
    // private, and gone under its name: another one of its kind that came is read by AI apps
    let (was, now) = (crate::private::PrivateSet::of(before), crate::private::PrivateSet::of(after));
    for k in ALL_PRIVATE {
        let of = |op: &'static str| changes.iter().filter(move |c| c["kind"] == kind_of(k) && c["op"] == op);
        let new: Vec<String> = of("add").filter(|c| !now.is_private(k, text(c, "name"))).map(|c| text(c, "label").to_string()).collect();
        for c in of("remove").filter(|c| was.is_private(k, text(c, "name"))) {
            if !new.is_empty() {
                out.push(format!("{}, which was private, is gone, and {} is new: AI apps may read there what they didn't before.", text(c, "label"), and(&new)));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// What stops now (0.4.34)
// ---------------------------------------------------------------------------

/// The most characters of a guardrail's rule a sentence quotes.
const RULE_SHOWN: usize = 80;

/// "SUP-002 (verified == true)": a guardrail by its id and its rule, so whoever reads it sees what it tests.
fn rule_said(c: &Constraint) -> String {
    let r = c.rule.split_whitespace().collect::<Vec<_>>().join(" ");
    let r = if r.chars().count() > RULE_SHOWN { format!("{}…", r.chars().take(RULE_SHOWN - 1).collect::<String>().trim_end()) } else { r };
    if r.is_empty() { c.id.clone() } else { format!("{} ({})", c.id, r) }
}

/// When what a save stops takes effect, as its sentences say it (0.4.34 review): a save written to main stops it
/// now; one on a person's branch once it is published; a suggestion once a person accepts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Takes {
    #[default]
    Now,
    Published,
    Accepted,
}

impl Takes {
    /// What a sentence starts with when it isn't now: "Once published, ".
    fn lead(self) -> &'static str {
        match self {
            Takes::Now => "",
            Takes::Published => "Once published, ",
            Takes::Accepted => "Once accepted, ",
        }
    }
}

/// Who reads what a change stops (0.4.34 review): when it takes effect (`takes`); the private definitions they may not
/// read (`hide`: a private guardrail is said as "a private rule", with neither its id nor its rule, and a private
/// action or function is left out); and whether a person reads it on the page (`page`: an action by its label and a
/// guardrail by its id and name, never its rule, as the page's other lists say them).
#[derive(Debug, Clone, Copy, Default)]
pub struct StopsFor<'a> {
    pub takes: Takes,
    pub hide: Option<&'a crate::private::PrivateSet>,
    pub page: bool,
}

/// One thing a change stops that went through before, and the action or function it is about (none for a
/// guardrail no action runs); `new`: that action is new with this change.
pub(crate) struct Stop {
    pub(crate) on: Option<String>,
    pub(crate) new: bool,
    pub(crate) sentence: String,
}

/// What a change stops that went through before, each as a sentence (0.4.34): each action that stops on more once it
/// is in (a blocking guardrail its check runs now and didn't, or ran only to warn), a new action's blocking guardrails,
/// an approval it then needs, fewer who may ask for it, and a new blocking guardrail no action here runs. `lets_through`'s
/// other half: said, never warned, since Lorefile can't tell a right gate ("shipping stops an unpaid order") from a
/// wrong one. A guardrail renamed (as `changes` says, or the same rule on the same thing under another id) is the
/// same one. `to`: who reads it, and when the change takes effect.
pub fn stops_more(before: &Ontology, after: &Ontology, changes: &[Json], to: StopsFor<'_>) -> Vec<String> {
    stops(before, after, changes, to).into_iter().map(|s| s.sentence).collect()
}

pub(crate) fn stops(before: &Ontology, after: &Ontology, changes: &[Json], to: StopsFor<'_>) -> Vec<Stop> {
    use crate::private::Kind as P;
    let mut out: Vec<Stop> = Vec::new();
    let hidden = |kind: P, name: &str| to.hide.is_some_and(|s| s.is_private(kind, name));
    let lead = to.takes.lead();
    // "Once published, the new action …": what follows the lead starts small, a name keeps its case
    let opening = |s: &str| if lead.is_empty() { edit::sentence(s) } else { format!("{}{}", lead, s) };
    let name_of = |n: &str| if to.page { label(n) } else { n.to_string() };
    let rule_of = |c: &Constraint| if to.page { rule_name(c) } else { rule_said(c) };
    let gone: Vec<&Constraint> = before.constraints.values().filter(|c| !after.constraints.contains_key(&c.id)).collect();
    // the id a guardrail had before
    let was_id = |id: &str| -> String {
        if let Some(c) = changes.iter().find(|c| c["kind"] == "rule" && c["op"] == "rename" && c["name"] == id) {
            return text(c, "from").to_string();
        }
        if before.constraints.contains_key(id) {
            return id.to_string();
        }
        let same = after.constraints.get(id).and_then(|now| gone.iter().find(|g| g.rule.trim() == now.rule.trim() && g.applies_to.trim() == now.applies_to.trim() && g.severity == now.severity));
        same.map(|g| g.id.clone()).unwrap_or_else(|| id.to_string())
    };
    let and = |l: &[String]| crate::validate::and_words(&l.iter().map(String::as_str).collect::<Vec<_>>());
    let takes = |a: &crate::schema::ActionDef| -> BTreeSet<String> { a.inputs.values().map(|v| v.trim().to_string()).collect() };
    let mut ran: HashSet<String> = HashSet::new();
    for now in after.actions.values() {
        let plan = after.check_plan(now);
        ran.extend(plan.runs.iter().map(|p| p.rule.id.clone()));
        // a private action, to whoever may not read it: never named, nor what stops it
        if hidden(P::Action, &now.name) {
            continue;
        }
        // the same action, or the one that went taking what this one takes (renamed)
        let was = before.actions.get(&now.name).or_else(|| {
            let like: Vec<&crate::schema::ActionDef> = before.actions.values().filter(|b| !after.actions.contains_key(&b.name) && !now.inputs.is_empty() && takes(b) == takes(now)).collect();
            (like.len() == 1).then(|| like[0])
        });
        let had: HashMap<String, Severity> = was.map(|w| before.check_plan(w).runs.iter().map(|p| (p.rule.id.clone(), p.rule.severity)).collect()).unwrap_or_default();
        let new: Vec<&crate::reach::Planned<'_>> = plan.runs.iter().filter(|p| p.rule.severity == Severity::Block && had.get(&was_id(&p.rule.id)) != Some(&Severity::Block)).collect();
        if !new.is_empty() {
            // a private guardrail as a check holds it back (B4): "a private rule", never its id or its words
            let mut rules: Vec<String> = new.iter().filter(|p| !hidden(P::Guardrail, &p.rule.id)).map(|p| rule_of(p.rule)).collect();
            match new.len() - rules.len() {
                0 => {}
                1 => rules.push("a private rule".into()),
                n => rules.push(format!("{} private rules", n)),
            }
            let pass = if new.len() == 1 { "passes" } else { "pass" };
            let mut s = match (was, to.takes) {
                (Some(_), Takes::Now) => format!("{} now stops unless {} {}", name_of(&now.name), and(&rules), pass),
                (Some(_), _) => format!("{}{} stops unless {} {}", lead, name_of(&now.name), and(&rules), pass),
                (None, _) => opening(&format!("the new action {} stops unless {} {}", name_of(&now.name), and(&rules), pass)),
            };
            let raised: Vec<String> = new.iter().filter(|p| !hidden(P::Guardrail, &p.rule.id)).filter_map(|p| had.get(&was_id(&p.rule.id)).map(|sv| format!("{} only {} before", p.rule.id, if *sv == Severity::Warn { "warned" } else { "gave a note" }))).collect();
            if !raised.is_empty() {
                s = format!("{}: {}", s, and(&raised));
            }
            out.push(Stop { on: Some(now.name.clone()), new: was.is_none(), sentence: format!("{}.", s) });
        }
        let Some(w) = was else { continue };
        // an approval it needs now, from somebody who didn't approve it before
        let approved: HashSet<String> = w.approvals.iter().flat_map(|a| a.names()).map(|n| n.to_lowercase()).collect();
        for a in now.approvals.iter().filter(|a| !w.approvals.contains(a)) {
            let names: Vec<String> = a.names().into_iter().filter(|n| !approved.contains(&n.to_lowercase())).collect();
            if !names.is_empty() {
                let when = a.when.as_deref().map(str::trim).filter(|x| !x.is_empty()).map(|x| format!(" when {}", x)).unwrap_or_default();
                let s = match to.takes {
                    Takes::Now => format!("{} now needs {} to approve it{}.", name_of(&now.name), and(&names), when),
                    _ => format!("{}{} needs {} to approve it{}.", lead, name_of(&now.name), and(&names), when),
                };
                out.push(Stop { on: Some(now.name.clone()), new: false, sentence: s });
            }
        }
        out.extend(callers_removed(&name_of(&now.name), &w.may_be_called_by, &now.may_be_called_by, to.takes).into_iter().map(|s| Stop { on: Some(now.name.clone()), new: false, sentence: s }));
    }
    for now in after.functions.values().filter(|f| !hidden(P::Function, &f.name)) {
        if let Some(was) = before.functions.get(&now.name) {
            out.extend(callers_removed(&name_of(&now.name), &was.may_be_called_by, &now.may_be_called_by, to.takes).into_iter().map(|s| Stop { on: Some(now.name.clone()), new: false, sentence: s }));
        }
    }
    // a new blocking guardrail no action's check runs here. On a space others build on (a shared base), the actions
    // that take what it guards live in those spaces, and they run it: said so, without naming them, as a caller of this
    // space may have no access to them (`edit::person_only` says the same)
    let mut built: Option<bool> = None;
    for c in after.constraints.values().filter(|c| c.severity == Severity::Block && !ran.contains(&c.id) && !before.constraints.contains_key(&was_id(&c.id)) && !hidden(P::Guardrail, &c.id)) {
        let base = *built.get_or_insert_with(|| !crate::compose::built_on(&after.named).is_empty());
        let sentence = match (base, after.type_(c.applies_to.trim())) {
            (true, Some(t)) => format!("{} is new: no action in this space runs it, but each space built on this one runs it before its actions that take {}.", rule_of(c), name_of(&t.name)),
            (true, None) => format!("{} is new: no action in this space runs it, but a space built on this one may.", rule_of(c)),
            (false, _) => format!("{} is new; no action runs it yet.", rule_of(c)),
        };
        out.push(Stop { on: None, new: false, sentence });
    }
    out
}

/// Fewer who may ask for an action or a function: `callers_added`'s other half. A list made empty lets anybody ask,
/// which `lets_through` says. `takes`: said as it is now, or once the change is published or accepted.
fn callers_removed(name: &str, was: &[String], now: &[String], takes: Takes) -> Vec<String> {
    if now.is_empty() {
        return vec![];
    }
    let of = |l: &[String]| -> Vec<String> { l.iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(crate::schema::NOBODY)).collect() };
    let (w, n) = (of(was), of(now));
    let lead = takes.lead();
    if was.is_empty() {
        return vec![match (n.is_empty(), takes) {
            (true, Takes::Now) => format!("No AI app may ask for {} now. Before, any could.", name),
            (true, _) => format!("{}no AI app may ask for {}. Today any can.", lead, name),
            (false, Takes::Now) => format!("Only {} may ask for {} now. Before, any AI app could.", n.join(", "), name),
            (false, _) => format!("{}only {} may ask for {}. Today any AI app can.", lead, n.join(", "), name),
        }];
    }
    let gone: Vec<String> = w.into_iter().filter(|x| !n.iter().any(|y| y.eq_ignore_ascii_case(x))).collect();
    if gone.is_empty() { vec![] } else { vec![format!("{}{} may no longer ask for {}.", lead, gone.join(", "), name)] }
}

/// What a save does as a whole, in one line (0.4.34): the headline of a corrected save's card on the Publish screen,
/// and a bundle's save message. What changes what agents may do comes first, then a preview turned on or off and a
/// change to the space itself, then how many of each kind it adds, changes and takes out. Empty when none of these.
/// `hide`: the private definitions it never names (a commit message, which Push takes off the computer).
pub fn save_words(before: &Ontology, after: &Ontology, changes: &[Json], hide: Option<&crate::private::PrivateSet>) -> String {
    let and = |l: &[String]| crate::validate::and_words(&l.iter().map(String::as_str).collect::<Vec<_>>());
    let mut parts: Vec<String> = Vec::new();
    let lets = lets_through(before, after, changes);
    if !lets.is_empty() {
        parts.push(format!("lets agents do more ({})", plural(lets.len(), "change")));
    }
    // an action that went through before and stops on more (a new action is counted among what it adds, 0.4.34 review)
    let mut stopped: Vec<String> = Vec::new();
    for s in stops(before, after, changes, StopsFor { hide, ..Default::default() }).into_iter().filter(|s| !s.new) {
        if let Some(a) = s.on.filter(|a| !stopped.contains(a)) {
            stopped.push(a);
        }
    }
    if !stopped.is_empty() {
        let mut shown: Vec<String> = stopped.iter().take(3).cloned().collect();
        if stopped.len() > 3 {
            shown.push(format!("{} more", stopped.len() - 3));
        }
        parts.push(format!("stops more: {}", and(&shown)));
    }
    let on_in = |o: &Ontology| -> Vec<String> { o.previews_on.iter().map(|n| n.name.clone()).collect() };
    let (pb, pa) = (on_in(before), on_in(after));
    for (names, word) in [(pa.iter().filter(|n| !pb.contains(n)).cloned().collect::<Vec<_>>(), "on"), (pb.iter().filter(|n| !pa.contains(n)).cloned().collect(), "off")] {
        if !names.is_empty() {
            parts.push(format!("turns the preview{} {} {}", if names.len() == 1 { "" } else { "s" }, and(&names), word));
        }
    }
    // the space itself, but for its previews (said above)
    for c in changes.iter().filter(|c| c["kind"] == "space") {
        let mut what: Vec<String> = Vec::new();
        for d in c["diffs"].as_array().into_iter().flatten().filter(|d| !text(d, "at").starts_with("preview")) {
            let w = text(d, "what").to_string();
            if !w.is_empty() && !what.contains(&w) {
                what.push(w);
            }
        }
        if !what.is_empty() {
            parts.push(format!("changes the space itself ({})", and(&what)));
        }
    }
    if changes.iter().any(|c| c["kind"] == "policy") {
        parts.push("changes the space's policy".into());
    }
    if changes.iter().any(|c| c["kind"] == "people") {
        parts.push("changes the list of people".into());
    }
    // how many of each kind, in the order a person reads a new area
    let order = ["area", "entity", "field_set", "link", "action", "rule", "metric", "function", "source", "word"];
    let (mut adds, mut changed, mut removes) = (Vec::new(), Vec::new(), Vec::new());
    let count = |k: &str, op: &str| changes.iter().filter(|c| c["kind"] == k && (c["op"] == op || (op == "change" && c["op"] == "rename"))).count();
    let questions = |n: usize| format!("{} known question{}", crate::ontology::grouped(n), if n == 1 { "" } else { "s" });
    let (qb, qa) = (&before.questions, &after.questions);
    let q_json = |q: &crate::questions::QuestionDef| serde_json::to_value(q).unwrap_or_default();
    let q_add = qa.keys().filter(|k| !qb.contains_key(*k)).count();
    let q_gone = qb.keys().filter(|k| !qa.contains_key(*k)).count();
    let q_changed = qa.iter().filter(|(k, q)| qb.get(*k).is_some_and(|b| q_json(b) != q_json(q))).count();
    for k in order {
        if k == "word" {
            for (n, list) in [(q_add, &mut adds), (q_changed, &mut changed), (q_gone, &mut removes)] {
                if n > 0 {
                    list.push(questions(n));
                }
            }
        }
        for (op, list) in [("add", &mut adds), ("change", &mut changed), ("remove", &mut removes)] {
            let n = count(k, op);
            if n > 0 {
                list.push(super::kind_noun(k, n));
            }
        }
    }
    for (word, list) in [("adds", adds), ("changes", changed), ("takes out", removes)] {
        if !list.is_empty() {
            parts.push(format!("{} {}", word, and(&list)));
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("{}.", edit::sentence(&parts.join("; ")))
}

/// An approval that is gone with none in its place. One that only reads differently (another name,
/// another `when`) is a change, and whether it asks less can't be told.
fn approvals_gone(action: &str, was: &[Approval], now: &[Approval]) -> Vec<String> {
    let when = |a: &Approval| a.when.as_deref().map(str::trim).filter(|w| !w.is_empty()).map(|w| format!(" when {}", w)).unwrap_or_default();
    let names = |l: &[Approval]| -> Vec<String> { l.iter().flat_map(|a| a.names()).collect() };
    let gone: Vec<&Approval> = was.iter().filter(|a| !now.contains(a) && !a.names().is_empty()).collect();
    let new: Vec<(usize, &Approval)> = now.iter().enumerate().filter(|(_, a)| !was.contains(a)).collect();
    if names(now).is_empty() && !names(was).is_empty() {
        return vec![format!("Nobody has to approve {} any more. It was {}.", action, Approval::words(was))];
    }
    let mut out = Vec::new();
    // always needed before, and only sometimes now
    let always = |l: &[Approval]| l.iter().find(|a| when(a).is_empty() && !a.names().is_empty()).map(|a| a.names().join(" and "));
    if let (Some(who), None) = (always(was), always(now)) {
        if new.iter().any(|(_, a)| !a.names().is_empty()) {
            return vec![format!("{} is approved only sometimes now: {}. Before, {} always did.", action, Approval::words(now), who)];
        }
    }
    if new.is_empty() {
        out.extend(gone.iter().map(|a| format!("{} no longer approves {}{}.", a.names().join(" and "), action, when(a))));
    } else if !gone.is_empty() && names(now).iter().all(|n| names(was).contains(n)) {
        let left: BTreeSet<String> = names(was).into_iter().filter(|n| !names(now).contains(n)).collect();
        out.extend(left.iter().map(|n| format!("{} no longer approves {}.", n, action)));
    }
    // "nobody when …", ahead of somebody who was asked: the first entry that fits counts
    for (i, a) in new.iter().filter(|(_, a)| a.names().is_empty()) {
        if now[*i..].iter().any(|l| !l.names().is_empty()) || !gone.is_empty() {
            out.push(format!("Nobody has to approve {}{}.", action, when(a)));
        }
    }
    out
}

fn callers_added(name: &str, was: &[String], now: &[String]) -> Vec<String> {
    let of = |l: &[String]| -> Vec<String> { l.iter().map(|n| n.trim().to_string()).filter(|n| !n.eq_ignore_ascii_case(crate::schema::NOBODY)).collect() };
    if was.is_empty() {
        return vec![];
    }
    if now.is_empty() {
        let (w, only) = (of(was), was);
        return vec![format!("Any AI app may ask for {} now. Before, {} could.", name, if w.is_empty() { "none".to_string() } else { format!("only {}", only.join(", ")) })];
    }
    let new: Vec<String> = of(now).into_iter().filter(|n| !of(was).iter().any(|w| w.eq_ignore_ascii_case(n))).collect();
    if new.is_empty() { vec![] } else { vec![format!("{} may ask for {} now.", new.join(", "), name)] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_yaml::Value as Yaml;
    use std::path::PathBuf;

    /// Re-check of 0.4.38, F2: with a key of `day` and `campaign`, a row is changed only when both are the same; by the
    /// first field alone, one campaign's row read as another's.
    #[test]
    fn a_row_with_a_key_of_two_fields_is_paired_by_both() {
        let of = |rows: Json| json!({ "properties": { "day": { "type": "string", "key": true }, "campaign": { "type": "string", "key": true }, "spend": { "type": "number" } }, "instances": rows });
        let row = |c: &str, n: i64| json!({ "day": "2026-12-01", "campaign": c, "spend": n });
        let said: Vec<String> = all_lines("entity", &of(json!([row("brand", 5), row("shop", 6)])), &of(json!([row("shop", 7), row("search", 8)])), &[]).iter().map(|d| format!("{}: {} > {}", text(d, "what"), text(d, "before"), text(d, "after"))).collect();
        assert_eq!(said.len(), 3, "{:?}", said);
        assert!(said.iter().any(|w| w.contains("row 2026-12-01, shop") && w.ends_with(": 6 > 7")), "{:?}", said);
        assert!(!said.iter().any(|w| w.contains("brand") && w.contains("shop")), "{:?}", said);
    }

    type Format = BTreeMap<String, BTreeMap<String, String>>;

    /// The format's own list: each struct, its keys and what each key holds.
    fn format() -> Format {
        let mut out = Format::new();
        for l in include_str!("../../stability/format-5.txt").lines().filter(|l| !l.starts_with('#')) {
            let Some((name, holds)) = l.split_once("  ") else { continue };
            if let Some((s, k)) = name.split_once('.').filter(|(s, _)| !s.contains(' ')) {
                out.entry(s.into()).or_default().insert(k.into(), holds.trim().into());
            }
        }
        out
    }

    /// The structs a key's words name: "list of (text | does_step)" holds a `does_step`.
    fn inside<'f>(f: &'f Format, holds: &str) -> Option<&'f str> {
        holds.split(|c: char| !(c.is_alphanumeric() || c == '_')).find_map(|w| f.get_key_value(w).map(|(k, _)| k.as_str()))
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Step {
        Key(String),
        At(usize),
    }

    /// One place in a file where a key of the format is written.
    #[derive(Clone, Debug)]
    struct Site {
        file: String,
        /// `approval.when`
        key: String,
        holds: String,
        path: Vec<Step>,
        /// How much of `path` is the definition the key is in.
        def: usize,
        /// The definition's struct.
        of: String,
    }

    fn at<'y>(v: &'y mut Yaml, path: &[Step]) -> &'y mut Yaml {
        path.iter().fold(v, |v, s| match s {
            Step::Key(k) => v.get_mut(k.as_str()).unwrap(),
            Step::At(i) => v.get_mut(*i).unwrap(),
        })
    }

    fn walk(f: &Format, s: &str, v: &Yaml, at: &Site, out: &mut Vec<Site>) {
        for (k, v) in v.as_mapping().into_iter().flatten() {
            let Some(k) = k.as_str() else { continue };
            // a source takes settings of any name (`source.*`)
            let (named, Some(holds)) = (if f[s].contains_key(k) { k } else { "*" }, f[s].get(k).or_else(|| f[s].get("*"))) else { continue };
            let mut path = at.path.clone();
            path.push(Step::Key(k.into()));
            let here = Site { key: format!("{}.{}", s, named), holds: holds.clone(), path, ..at.clone() };
            out.push(here.clone());
            let Some(t) = inside(f, holds) else { continue };
            let deeper = |step: Step| Site { path: [here.path.clone(), vec![step]].concat(), ..here.clone() };
            match v {
                Yaml::Mapping(m) if holds.contains("map of") => m.iter().for_each(|(k, v)| walk(f, t, v, &deeper(Step::Key(k.as_str().unwrap_or("").into())), out)),
                Yaml::Mapping(_) => walk(f, t, v, &here, out),
                Yaml::Sequence(l) => l.iter().enumerate().for_each(|(i, v)| walk(f, t, v, &deeper(Step::At(i)), out)),
                _ => {}
            }
        }
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format5-everything")
    }

    /// Every key written in the fixture that uses every line of the format.
    fn sites(f: &Format) -> Vec<Site> {
        // what a file's top key says it holds, and the list it may be in
        let one = [("action", "action"), ("entity", "entity"), ("field_set", "field_set"), ("function", "function"), ("metric", "metric"), ("relationship", "relationship_standalone"), ("connection", "source"), ("name", "ontology")];
        let many = [("actions", "action"), ("entities", "entity"), ("field_sets", "field_set"), ("functions", "function"), ("metrics", "metric"), ("relationships", "relationship_standalone"), ("sources", "source"), ("constraints", "constraint"), ("terms", "glossary_term"), ("people", "person")];
        let mut out = Vec::new();
        for e in walkdir::WalkDir::new(fixture()).sort_by_file_name().into_iter().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "yaml")) {
            let file = e.path().strip_prefix(fixture()).unwrap().to_str().unwrap().to_string();
            if file == "trust.yaml" {
                continue;
            }
            let v: Yaml = serde_yaml::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
            let site = |path: Vec<Step>, of: &str| Site { file: file.clone(), key: String::new(), holds: String::new(), def: path.len(), path, of: of.into() };
            let top = if file == "ontology.yaml" { Some("ontology") } else { one.iter().find(|(k, _)| *k != "name" && v.get(*k).is_some()).map(|(_, s)| *s) };
            if let Some(s) = top {
                walk(f, s, &v, &site(vec![], s), &mut out);
            }
            for (k, s) in many.iter().filter(|_| top.is_none()) {
                for (i, d) in v.get(*k).and_then(|l| l.as_sequence()).into_iter().flatten().enumerate() {
                    walk(f, s, d, &site(vec![Step::Key(k.to_string()), Step::At(i)], s), &mut out);
                }
            }
            if let Some(l) = v.get("not_same") {
                assert!(l.is_sequence());
                out.push(Site { key: "people_file.not_same".into(), holds: f["people_file"]["not_same"].clone(), path: vec![Step::Key("not_same".into())], ..site(vec![], "people_file") });
            }
        }
        // an area is a definition of its own, in the manifest
        for s in out.iter_mut().filter(|s| s.file == "ontology.yaml" && s.path.len() > 2 && s.path[0] == Step::Key("areas".into())) {
            s.def = 2;
            s.of = "area".into();
        }
        out
    }

    /// Other values a key could hold, the likeliest to be read first.
    fn others(v: &Yaml, holds: &str) -> Vec<Yaml> {
        let words: Vec<Yaml> = holds.split_once("one of: ").map(|(_, w)| w.split(", ").map(|w| Yaml::from(w.trim())).filter(|w| w != v).collect()).unwrap_or_default();
        match v {
            Yaml::Bool(b) => vec![Yaml::Bool(!b)],
            Yaml::Number(n) => vec![Yaml::from(n.as_f64().unwrap() + 1.0), Yaml::from(n.as_i64().unwrap_or(0) + 1)],
            Yaml::String(s) => words.into_iter().chain([format!("{}x", s), "2031-01-31".into(), "9".into()].map(Yaml::from)).collect(),
            Yaml::Sequence(l) => {
                let mut less = l.clone();
                let last = less.pop();
                let more = last.iter().flat_map(|x| others(x, holds)).map(|x| Yaml::Sequence(l.iter().cloned().chain([x]).collect()));
                more.chain([Yaml::Sequence(less)]).collect()
            }
            Yaml::Mapping(m) => m.iter().flat_map(|(k, x)| others(x, holds).into_iter().map(|x| (k.clone(), x))).map(|(k, x)| {
                let mut m = m.clone();
                m.insert(k, x);
                Yaml::Mapping(m)
            }).collect(),
            _ => vec![],
        }
    }

    /// Each line on the screen: which definition, which key, what it was and what it becomes.
    fn shown(changes: &[Json]) -> BTreeSet<(String, String, String)> {
        let mut out = BTreeSet::new();
        for c in changes {
            let name = format!("{} {} {}", c["kind"], c["op"], c["name"]);
            out.insert((name.clone(), String::new(), String::new()));
            let mut add = |at: String, d: &Json| {
                assert_ne!(d["before"], d["after"], "a line that shows no difference: {} {}", at, d);
                out.insert((at, d["what"].to_string(), format!("{} -> {}", d["before"], d["after"])));
            };
            c["diffs"].as_array().into_iter().flatten().for_each(|d| add(name.clone(), d));
            for f in c["fields"].as_array().into_iter().flatten() {
                let at = format!("{} {} {}", name, f["op"], f["name"]);
                f["diffs"].as_array().into_iter().flatten().for_each(|d| add(at.clone(), d));
                add(at.clone(), &json!({ "what": "field", "before": "", "after": format!("{} {}", f["type"], f["op"]) }));
            }
        }
        out
    }

    /// Two things with one name: what is said of one is not left out for the other.
    #[test]
    fn a_line_belongs_to_its_own_kind() {
        let root = std::env::temp_dir().join(format!("lorefile-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let space = |entity: bool, metric: bool| {
            let p = |on: bool| if on { "private: true\n" } else { "" };
            let files = [("ontology.yaml", "name: hr\nformat: 5\n".to_string()), ("a.yaml", format!("entity: Pay\n{}description: Wages.\nproperties:\n  id: {{ type: string, key: true }}\n", p(entity))), ("b.yaml", format!("metric: Pay\n{}description: All wages.\nsql: select 1\n", p(metric)))];
            edit::compile_many(&root, &files.into_iter().map(|(f, t)| (f.to_string(), Some(t))).collect()).unwrap()
        };
        let got = compare_whole(&space(true, false), &space(false, true));
        let of = |k: &str| got.iter().find(|c| c["kind"] == k).map(|c| c["diffs"].to_string()).unwrap_or_default();
        assert!(of("private").contains("no longer private") && of("metric").contains("who may read it") && of("entity").is_empty(), "{:?}", got);
        let _ = std::fs::remove_dir_all(&root);
    }

    const REWORDED: &str = "Reworded, and nothing else to see here.";

    /// `any`: also with a problem (a base of another name is one that isn't there).
    fn compiled(file: &str, v: &Yaml, any: bool) -> Option<Ontology> {
        let ov: Overrides = [(file.to_string(), Some(serde_yaml::to_string(v).unwrap()))].into_iter().collect();
        edit::compile_many(&fixture(), &ov).ok().filter(|o| any || (o.load_problems.is_empty() && o.failed_files.is_empty()))
    }

    /// All of a space, as it compiles: where two are the same, a key only said what leaving it out says.
    fn everything(o: &Ontology) -> Json {
        json!([o.manifest, o.types, o.relationships, o.constraints, o.actions, o.sources, o.glossary, o.metrics, o.functions, o.field_sets, o.people])
    }

    /// The test behind "a review never leaves out a change": every key the format has, taken from its own
    /// list, is changed (and taken out) in the fixture that uses them all, each time together with the
    /// description of the definition it is in. Both have to be on the screen, the old value and the new.
    #[test]
    fn every_key_of_the_format_has_its_line_beside_a_reworded_description() {
        let f = format();
        let before = edit::compile_many(&fixture(), &Overrides::new()).unwrap();
        let all = sites(&f);
        // a name: another one is another definition
        let names = ["action.action", "entity.entity", "field_set.field_set", "function.function", "metric.metric", "source.connection", "constraint.id", "glossary_term.term", "area.name", "sub_area.name", "relationship_standalone.relationship", "relationship_standalone.from", "person.name"];
        // the number only Lorefile writes: any other than 5 is another format, which is not read or not saved
        let unread = ["ontology.format"];
        let mut first: BTreeMap<&str, Vec<&Site>> = BTreeMap::new();
        for s in &all {
            let l = first.entry(&s.key).or_default();
            if l.len() < 3 {
                l.push(s);
            }
        }
        let reach: BTreeSet<&str> = all.iter().map(|s| s.key.split('.').next().unwrap()).collect();
        let wanted: Vec<String> = f.iter().filter(|(s, _)| reach.contains(s.as_str())).flat_map(|(s, k)| k.keys().map(move |k| format!("{}.{}", s, k))).collect();
        for s in ["action", "approval", "skip", "waiver", "constraint", "entity", "property", "entity_source", "copy_binding", "relationship_inline", "relationship_standalone", "edge_source", "metric", "metric_source", "metric_variant", "function", "runs", "source", "field_set", "glossary_term", "area", "sub_area", "decision", "ontology", "use_spec", "person"] {
            assert!(reach.contains(s), "{} is not in the fixture's files as this test reads them", s);
        }
        // whether the key was read with another value here; an error is a line that isn't there
        let one = |s: &Site| -> Result<bool, String> {
            let text = std::fs::read_to_string(fixture().join(&s.file)).unwrap();
            let mut base: Yaml = serde_yaml::from_str(&text).unwrap();
            let (def, name) = (s.path[..s.def].to_vec(), names.contains(&s.key.as_str()));
            let worded = f[&s.of].contains_key("description") && s.path[s.def..] != [Step::Key("description".into())];
            if worded {
                at(&mut base, &def).as_mapping_mut().unwrap().insert("description".into(), REWORDED.into());
            }
            let reworded = compiled(&s.file, &base, false).ok_or("the reworded file does not load")?;
            let words_only = shown(&compare_whole(&before, &reworded));
            let (last, up) = s.path.split_last().unwrap();
            let was = at(&mut base.clone(), &s.path).clone();
            let mut tries: Vec<(String, Yaml)> = others(&was, &s.holds).into_iter().map(|o| { let mut v = base.clone(); *at(&mut v, &s.path) = o.clone(); (format!("{:?}", o), v) }).collect();
            let changed = tries.len();
            let mut without = base.clone();
            if let Step::Key(k) = last {
                at(&mut without, up).as_mapping_mut().unwrap().remove(k.as_str());
                tries.push(("taken out".into(), without));
            }
            let mut read = [false, false];
            for (i, (how, v)) in tries.iter().enumerate() {
                let kind = usize::from(i >= changed);
                if read[kind] {
                    continue;
                }
                let Some(after) = compiled(&s.file, v, s.key.starts_with("use_spec.")) else { continue };
                let got = shown(&compare_whole(&before, &after));
                // `severity: warn`, written out, says what leaving it out says
                if kind == 1 && everything(&after) == everything(&reworded) {
                    read[kind] = true;
                    continue;
                }
                if got.difference(&words_only).next().is_none() {
                    return Err(format!("{} ({:?} in {}) -> {}: no line", s.key, s.path, s.file, how));
                }
                if worded && !name && !got.iter().any(|(_, _, t)| t.contains(REWORDED)) {
                    return Err(format!("{} ({:?} in {}) -> {}: the reworded description has no line: {:#?}", s.key, s.path, s.file, how, got));
                }
                read[kind] = true;
            }
            Ok(read[0] || unread.contains(&s.key.as_str()))
        };
        let work: Vec<(&str, Vec<&Site>)> = first.into_iter().collect();
        let found: Vec<(String, Vec<String>)> = std::thread::scope(|t| {
            let each = work.len().div_ceil(8);
            let run: Vec<_> = work.chunks(each).map(|w| t.spawn(|| w.iter().map(|(k, l)| {
                let said: Vec<Result<bool, String>> = l.iter().map(|s| one(s)).collect();
                let tried = said.contains(&Ok(true));
                let wrong = said.into_iter().filter_map(Result::err).chain((!tried).then(|| format!("{}: no other value is read", k))).collect::<Vec<_>>();
                (k.to_string(), wrong)
            }).collect::<Vec<_>>())).collect();
            run.into_iter().flat_map(|r| r.join().unwrap()).collect()
        });
        let wrong: Vec<&String> = found.iter().flat_map(|(_, w)| w).collect();
        assert!(wrong.is_empty(), "{} keys a review would leave out:\n{}", wrong.len(), wrong.iter().map(|w| w.as_str()).collect::<Vec<_>>().join("\n"));
        // the list of people is its people, each changed above; the fixture turns no preview on
        let aside = ["people_file.people", "ontology.preview"];
        let missed: Vec<&String> = wanted.iter().filter(|w| !aside.contains(&w.as_str()) && !found.iter().any(|(k, _)| k == *w)).collect();
        assert!(missed.is_empty(), "keys of the format that this test never changed: {:?}", missed);
        let mut v: Yaml = serde_yaml::from_str(&std::fs::read_to_string(fixture().join("ontology.yaml")).unwrap()).unwrap();
        v.as_mapping_mut().unwrap().insert("preview".into(), serde_yaml::from_str("[review-by@1]").unwrap());
        let got = shown(&compare_whole(&before, &compiled("ontology.yaml", &v, true).unwrap()));
        assert!(got.iter().any(|(_, w, t)| w.contains("preview") && t.contains("review-by")), "{:?}", got);
    }

    /// A scratch folder of spaces, each file written; removed by the caller.
    fn spaces(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let top = std::env::temp_dir().join(format!("lorefile-stops-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        for (rel, text) in files {
            let p = top.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        top
    }

    fn with(dir: &std::path::Path, files: &[(&str, &str)]) -> Ontology {
        let ov: crate::loader::Overrides = files.iter().map(|(f, t)| (f.to_string(), Some(t.to_string()))).collect();
        crate::edit::compile_many(dir, &ov).unwrap()
    }

    /// The 0.4.34 review: what a change stops is said as it takes effect (now, once published, once accepted), in the
    /// page's words on the Publish screen, and never names a private guardrail or action to whoever may not read it.
    #[test]
    fn what_a_change_stops_is_said_by_when_it_takes_effect_and_to_whom() {
        let top = spaces("said", &[
            ("acme/ontology.yaml", "name: acme\nformat: 5\n"),
            ("acme/types/supplier.yaml", "entity: Supplier\ndescription: Who acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: Its id. }\n  verified: { type: boolean, description: Checked. }\n  credit: { type: number, description: How much acme may owe it. }\n"),
            ("acme/actions/onboard.yaml", "action: OnboardSupplier\ndescription: Set one up.\ninputs:\n  supplier: Supplier\nmay_be_called_by: []\n"),
            ("acme/actions/audit.yaml", "action: QuietAudit\ndescription: Look one over unseen.\nprivate: true\ninputs:\n  supplier: Supplier\n"),
            ("acme/constraints/limits.yaml", "constraints:\n  - id: SEC-007\n    name: credit_cap\n    applies_to: Supplier\n    rule: credit < 48250\n    severity: block\n    private: true\n"),
        ]);
        let dir = top.join("acme");
        let before = with(&dir, &[]);
        let gate = "constraints:\n  - id: SUP-002\n    name: verified\n    applies_to: Supplier\n    rule: verified == true\n    severity: block\n";
        let pay = "action: PaySupplier\ndescription: Pay one.\ninputs:\n  supplier: Supplier\n";
        let onboard = "action: OnboardSupplier\ndescription: Set one up.\ninputs:\n  supplier: Supplier\nmay_be_called_by: [Claude]\n";
        let after = with(&dir, &[("constraints/gate.yaml", gate), ("actions/pay.yaml", pay), ("actions/onboard.yaml", onboard)]);
        let said = |to: StopsFor<'_>| stops_more(&before, &after, &[], to);
        let now = said(StopsFor::default());
        assert!(now.contains(&"OnboardSupplier now stops unless SUP-002 (verified == true) passes.".to_string()), "{:?}", now);
        assert!(now.contains(&"QuietAudit now stops unless SUP-002 (verified == true) passes.".to_string()), "{:?}", now);
        assert!(now.contains(&"The new action PaySupplier stops unless SEC-007 (credit < 48250) and SUP-002 (verified == true) pass.".to_string()), "{:?}", now);
        assert!(now.contains(&"Only Claude may ask for OnboardSupplier now. Before, any AI app could.".to_string()), "{:?}", now);
        // on a person's branch it stops once published; a suggestion, once accepted
        let later = said(StopsFor { takes: Takes::Published, ..Default::default() });
        assert!(later.contains(&"Once published, OnboardSupplier stops unless SUP-002 (verified == true) passes.".to_string()) && later.contains(&"Once published, the new action PaySupplier stops unless SEC-007 (credit < 48250) and SUP-002 (verified == true) pass.".to_string()), "{:?}", later);
        assert!(later.contains(&"Once published, only Claude may ask for OnboardSupplier. Today any AI app can.".to_string()), "{:?}", later);
        let queued = said(StopsFor { takes: Takes::Accepted, ..Default::default() });
        assert!(queued.iter().all(|l| l.starts_with("Once accepted, ")) && !queued.iter().any(|l| l.contains("now")), "{:?}", queued);
        // to whoever may not read private definitions: a private rule is "a private rule", a private action is not there
        let set = crate::private::PrivateSet::of(&after);
        let hidden = said(StopsFor { hide: Some(&set), ..Default::default() });
        assert!(hidden.contains(&"The new action PaySupplier stops unless SUP-002 (verified == true) and a private rule pass.".to_string()), "{:?}", hidden);
        assert!(!hidden.iter().any(|l| l.contains("SEC-007") || l.contains("48250") || l.contains("QuietAudit") || l.contains("credit_cap")), "{:?}", hidden);
        // a new private guardrail no action runs is never said to them either
        let lone = with(&dir, &[("constraints/lone.yaml", "constraints:\n  - id: SEC-008\n    applies_to: Supplier\n    rule: credit < 1\n    severity: block\n    private: true\n")]);
        assert!(stops_more(&before, &lone, &[], StopsFor { hide: Some(&crate::private::PrivateSet::of(&lone)), ..Default::default() }).iter().all(|l| !l.contains("SEC-008")));
        // the page's words: an action by its label, a guardrail by its id and name, never its rule
        let page = said(StopsFor { page: true, ..Default::default() });
        assert!(page.contains(&"Onboard supplier now stops unless SUP-002 (verified) passes.".to_string()) && page.contains(&"The new action Pay supplier stops unless SEC-007 (credit_cap) and SUP-002 (verified) pass.".to_string()), "{:?}", page);
        assert!(!page.iter().any(|l| l.contains("==")), "{:?}", page);
        // a brand-new action is no action that "stops more" in a save's headline: it is one the save adds
        let words = save_words(&before, &after, &[], None);
        assert_eq!(words, "Stops more: QuietAudit and OnboardSupplier.");
        // a commit message leaves the computer with Push: it never names a private action (the 0.4.34 re-check, S1)
        assert_eq!(save_words(&before, &after, &[], Some(&set)), "Stops more: OnboardSupplier.");
        let _ = std::fs::remove_dir_all(&top);
    }

    /// The 0.4.34 review (ontology 1): a new guardrail on a shared base runs in the spaces built on it, before their
    /// actions that take what it guards; it is never said to stop nothing. A space nobody builds on says it as before.
    #[test]
    fn a_new_guardrail_on_a_shared_base_runs_in_the_spaces_built_on_it() {
        let top = spaces("base", &[
            ("acme-base/ontology.yaml", "name: acme-base\nformat: 5\n"),
            ("acme-base/types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: Its id. }\n  paid: { type: boolean, description: Paid in full. }\n"),
            ("client-globex/ontology.yaml", "name: client-globex\nformat: 5\nuses: [{ space: acme-base }]\n"),
            ("client-globex/actions/ship.yaml", "action: ShipOrder\ndescription: Send it.\ninputs:\n  order: Order\n"),
            ("alone/ontology.yaml", "name: alone\nformat: 5\n"),
            ("alone/types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: Its id. }\n  paid: { type: boolean, description: Paid in full. }\n"),
        ]);
        let gate = "constraints:\n  - id: OR-001\n    name: paid_first\n    applies_to: Order\n    rule: paid == true\n    severity: block\n";
        let base = top.join("acme-base");
        let said = stops_more(&with(&base, &[]), &with(&base, &[("constraints/order.yaml", gate)]), &[], StopsFor::default());
        assert_eq!(said, vec!["OR-001 (paid == true) is new: no action in this space runs it, but each space built on this one runs it before its actions that take Order.".to_string()]);
        let alone = top.join("alone");
        assert_eq!(stops_more(&with(&alone, &[]), &with(&alone, &[("constraints/order.yaml", gate)]), &[], StopsFor::default()), vec!["OR-001 (paid == true) is new; no action runs it yet.".to_string()]);
        // the space built on it says what it stops there, as before
        let client = top.join("client-globex");
        let there = crate::compose::as_if(&base, &[("constraints/order.yaml".to_string(), Some(gate.to_string()))].into_iter().collect(), || with(&client, &[]));
        assert_eq!(stops_more(&with(&client, &[]), &there, &[], StopsFor::default()), vec!["ShipOrder now stops unless OR-001 (paid == true) passes.".to_string()]);
        let _ = std::fs::remove_dir_all(&top);
    }
}
