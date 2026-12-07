//! The data door. Inline `instances:` and `csv` connections are read in plain
//! Rust so `validate` can check real rows with no engine at all. Every other
//! readable kind (`parquet`, `duckdb`, `postgres`, `s3`/`httpfs`) goes through
//! DuckDB (`duck.rs`), opened lazily on first use and shared for the life of the
//! process. The interface is the same whichever path a type takes.

use crate::ontology::{Ontology, Relationship};
use crate::schema::*;
use anyhow::{anyhow, Context, Result};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

#[cfg(feature = "duckdb")]
use crate::duck::{self, Db};
#[cfg(feature = "duckdb")]
use std::{cell::OnceCell, sync::Arc};

pub type Record = IndexMap<String, Json>;

/// Hard cap on rows a `query` returns.
pub const MAX_QUERY_ROWS: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// What `query` returns: rows as JSON objects, capped.
#[derive(Debug, Clone, Serialize)]
pub struct QueryResult {
    pub columns: Vec<Column>,
    pub rows: Vec<Record>,
    pub row_count: usize,
    pub truncated: bool,
    pub limit: usize,
    pub elapsed_ms: u128,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// For each view the statement names whose rows are sample rows (format 3 `sample:`), the
    /// sentence that says so: try a rule on them, never take them for the real system's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from_sample: Vec<String>,
}

pub struct DataLayer<'a> {
    ont: &'a Ontology,
    cache: RefCell<HashMap<String, Vec<Record>>>,
    /// For an entity this space extends (#71): the file each row of `cache` comes from, in order.
    origins: RefCell<HashMap<String, Vec<String>>>,
    /// For an entity this space extends: each extension row left out because the base already has
    /// its key, inline or through its binding, as (key, file).
    clashes: RefCell<HashMap<String, Vec<(String, String)>>>,
    #[cfg(feature = "duckdb")]
    db: OnceCell<std::result::Result<Arc<Db>, String>>,
    /// The server's place for this space's DuckDB: the first layer that opens it leaves it there
    /// for the requests after (see `Shared`).
    #[cfg(feature = "duckdb")]
    shared: Option<Shared<'a>>,
}

/// Where a loaded space keeps its DuckDB once a request has opened it: the database itself, and
/// whether opening it failed (then each later request tries on its own, and the warning has
/// been printed once).
#[cfg(feature = "duckdb")]
pub struct Shared<'a> {
    pub db: &'a std::sync::OnceLock<Arc<Db>>,
    pub failed: &'a std::sync::atomic::AtomicBool,
    pub dir: &'a std::path::Path,
}

fn yaml_to_json(v: &serde_yaml::Value) -> Json {
    serde_json::to_value(v).unwrap_or(Json::Null)
}

/// Coerce a raw string (from CSV) into the JSON type the property declares.
pub fn coerce(raw: &str, prop: &Property) -> Json {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("null") || s.eq_ignore_ascii_case("na") {
        return Json::Null;
    }
    let as_int = || s.parse::<i64>().ok().map(Json::from);
    let as_float = || s.parse::<f64>().ok().map(|f| json!(f));
    let as_bool = || match s.to_lowercase().as_str() {
        "true" | "yes" | "y" | "1" => Some(Json::Bool(true)),
        "false" | "no" | "n" | "0" => Some(Json::Bool(false)),
        _ => None,
    };
    match prop.kind.as_str() {
        "integer" | "int" => as_int().or_else(as_float).unwrap_or_else(|| json!(s)),
        "number" | "float" | "decimal" => as_float().unwrap_or_else(|| json!(s)),
        "boolean" | "bool" => as_bool().unwrap_or_else(|| json!(s)),
        "json" => serde_json::from_str(s).unwrap_or_else(|_| json!(s)),
        "enum" => {
            let all_ints = !prop.values.is_empty() && prop.values.iter().all(|v| matches!(v, serde_yaml::Value::Number(n) if n.is_i64()));
            let all_bools = !prop.values.is_empty() && prop.values.iter().all(|v| matches!(v, serde_yaml::Value::Bool(_)));
            if all_ints {
                as_int().unwrap_or_else(|| json!(s))
            } else if all_bools {
                as_bool().unwrap_or_else(|| json!(s))
            } else {
                json!(s)
            }
        }
        _ => json!(s),
    }
}

/// A kind's own fields on a row read through its parent (a `where` kind, or a row of the
/// parent an action input was checked as the kind for), typed as declared, as the parent's
/// fields are: a boolean cell "true" is true, "12" in an integer field is 12. The parent typed
/// only the fields it knows; the rest arrived as text, under the header as written. An empty
/// cell, and a text field, are left as they are.
pub fn type_kind_fields(rec: &mut Record, props: &IndexMap<String, Property>) {
    for (p, prop) in props {
        if !matches!(prop.kind.as_str(), "integer" | "int" | "number" | "float" | "decimal" | "boolean" | "bool" | "json" | "enum") {
            continue;
        }
        let Some(k) = rec.keys().find(|k| k.eq_ignore_ascii_case(p)).cloned() else { continue };
        let Some(Json::String(s)) = rec.get(&k) else { continue };
        if s.trim().is_empty() {
            continue;
        }
        let v = coerce(s, prop);
        if v.is_null() || v.is_string() {
            continue;
        }
        if k == *p {
            rec.insert(k, v);
        } else {
            // the header as written in the file: the field's own name, as the parent's fields get
            let at = rec.get_index_of(&k).unwrap_or(rec.len());
            rec.shift_remove(&k);
            rec.shift_insert(at.min(rec.len()), p.clone(), v);
        }
    }
}

/// A field an entity declares that the file or table its rows are read from has no column for
/// (`DataLayer::missing_columns`): `column` is the one its binding's `columns:` names, else the
/// field's own name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MissingColumn {
    pub field: String,
    pub column: String,
}

/// The fields a kind declares that its parent's row lacks (no such column in the parent's file),
/// as null, as an empty cell is: what `csv_rows` does for the parent's own fields.
pub fn null_missing(rec: &mut Record, props: &IndexMap<String, Property>) {
    for p in props.keys() {
        if !rec.keys().any(|k| k.eq_ignore_ascii_case(p)) {
            rec.insert(p.clone(), Json::Null);
        }
    }
}

/// Align a typed value (from Parquet, DuckDB, Postgres…) with the property's
/// declared kind so both data paths hand rules identical records: strings are
/// coerced like CSV cells, `number` properties are always floats, `integer`
/// properties are integers when the value is whole. The CSV reader uses it too, for a value a
/// conversion or a JSON path gave (format 4).
pub fn coerce_json(v: Json, prop: &Property) -> Json {
    match (&v, prop.kind.as_str()) {
        (Json::String(s), _) => coerce(s, prop),
        (Json::Number(n), "number" | "float" | "decimal") => n.as_f64().map(|f| json!(f)).unwrap_or(v),
        (Json::Number(n), "integer" | "int") => match n.as_f64() {
            Some(f) if n.as_i64().is_none() && f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
            _ => v,
        },
        (Json::Number(n), "enum") => {
            let all_ints = !prop.values.is_empty() && prop.values.iter().all(|x| matches!(x, serde_yaml::Value::Number(m) if m.is_i64()));
            match (all_ints, n.as_f64()) {
                (true, Some(f)) if n.as_i64().is_none() && f.fract() == 0.0 => json!(f as i64),
                _ => v,
            }
        }
        _ => v,
    }
}

/// A YAML scalar as the text a filter compares: `workspace_plan`, `4900`, `true`.
pub fn yaml_text(v: &serde_yaml::Value) -> String {
    match v {
        serde_yaml::Value::String(s) => s.clone(),
        serde_yaml::Value::Number(n) => n.to_string(),
        serde_yaml::Value::Bool(b) => b.to_string(),
        serde_yaml::Value::Null => String::new(),
        other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
    }
}

/// A value inside JSON text by a dotted path (`plan`, `price.id`); `None` when the text is not
/// JSON or the path leads nowhere.
fn json_path(text: &str, path: &str) -> Option<Json> {
    let mut v: Json = serde_json::from_str(text).ok()?;
    for part in path.split('.') {
        v = match v {
            Json::Object(mut o) => o.remove(part)?,
            Json::Array(mut a) => {
                let i: usize = part.trim_matches(|c| c == '[' || c == ']').parse().ok()?;
                if i < a.len() { a.swap_remove(i) } else { return None }
            }
            _ => return None,
        };
    }
    Some(v)
}

/// A field's value converted as its binding says (format 4): cents divided by 100, Unix seconds
/// or milliseconds to a time (a date for a `date` field), or divided by a number (a finite one
/// above 0: any other reads as null). Null and text that is no number stay as they are.
pub fn convert_value(v: Json, c: &Convert, prop: &Property) -> Json {
    let n = match &v {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let Some(n) = n else { return v };
    let time = |secs: f64| -> Json {
        match chrono::DateTime::from_timestamp(secs.floor() as i64, ((secs.fract()) * 1e9) as u32) {
            Some(t) if prop.kind == "date" => json!(t.format("%Y-%m-%d").to_string()),
            Some(t) => json!(t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)),
            None => v.clone(),
        }
    };
    match c {
        Convert::Word(w) if w == "cents" => json!(n / 100.0),
        Convert::Word(w) if w == "unix_seconds" => time(n),
        Convert::Word(w) if w == "unix_millis" => time(n / 1000.0),
        Convert::Divide { divide_by } if Convert::divisor_ok(*divide_by) => json!(n / divide_by),
        // a divisor that is no finite number above 0 (E035): the field can't be read, so null
        Convert::Divide { .. } => Json::Null,
        _ => v,
    }
}

/// Whether a row read here is one a binding's `filter:` keeps: every column (or path) it names
/// holds one of the values given, compared as text, case ignored.
pub fn filter_keeps(filter: &IndexMap<String, OneOrMany<serde_yaml::Value>>, get: impl Fn(&str) -> Option<Json>) -> bool {
    filter.iter().all(|(col, vals)| {
        let have = match get(col) {
            Some(Json::String(s)) => s,
            Some(Json::Null) | None => return false,
            Some(other) => other.to_string(),
        };
        vals.all().iter().any(|w| yaml_text(w).trim().eq_ignore_ascii_case(have.trim()))
    })
}

/// What a masked value shows instead of itself.
pub const MASKED: &str = "•••";

/// Where each row `instances` lists comes from, for an entity this space extends (`extend: true`,
/// #71): the base's label (`pack personal`) for its rows, the space's file for each it adds, one
/// entry per row shown (`skip` rows in, `take` long). Beside the rows as `row_from`, never inside
/// one, so a field of the row's own called `from` keeps its value (the 0.4.4 review, ontology 1).
/// `None` for any other entity.
pub fn row_from(ont: &Ontology, data: &DataLayer, type_name: &str, skip: usize, take: usize) -> Option<Vec<String>> {
    let origins = data.row_origins(type_name);
    if origins.is_empty() {
        return None;
    }
    Some(origins.iter().skip(skip).take(take).map(|f| ont.layer_of(f).unwrap_or_else(|| f.clone())).collect())
}

/// `row_from` in one line for the command line's text: "rows 1–5 from space org, 6–7 from types/lead.yaml".
pub fn row_from_words(from: &[String]) -> String {
    let mut runs: Vec<(usize, usize, &str)> = Vec::new();
    for (i, f) in from.iter().enumerate() {
        match runs.last_mut() {
            Some((_, end, g)) if *g == f.as_str() => *end = i + 1,
            _ => runs.push((i + 1, i + 1, f.as_str())),
        }
    }
    let parts: Vec<String> = runs.iter().map(|(a, b, f)| if a == b { format!("{} from {}", a, f) } else { format!("{}–{} from {}", a, b, f) }).collect();
    format!("rows {}", parts.join(", "))
}

/// Rows as people and agents read them (`instances`, the page): a personal or restricted field's
/// value masked (format 4), null kept null so "is it filled in" still reads. A check reads the
/// values themselves.
pub fn mask_rows(ont: &Ontology, type_name: &str, rows: &mut [Record]) {
    let Some(t) = ont.type_(type_name) else { return };
    let mut fields = t.masked_fields();
    // a parent's rows carry its kinds' fields too
    for k in ont.all_kinds_of(&t.name) {
        if let Some(kt) = ont.types.get(&k) {
            fields.extend(kt.masked_fields());
        }
    }
    if fields.is_empty() {
        return;
    }
    for r in rows.iter_mut() {
        for (k, v) in r.iter_mut() {
            if !v.is_null() && fields.iter().any(|f| f.eq_ignore_ascii_case(k)) {
                *v = json!(MASKED);
            }
        }
    }
}

/// Is this source kind read through DuckDB (everything readable except csv)?
fn duck_kind(kind: &str) -> bool {
    #[cfg(feature = "duckdb")]
    {
        !kind.eq_ignore_ascii_case("csv") && duck::is_duck_kind(kind)
    }
    #[cfg(not(feature = "duckdb"))]
    {
        let _ = kind;
        false
    }
}

/// Rename columns to the property names they map to (case-insensitively) and
/// coerce values to the declared kinds. Extra columns are kept as they are.
#[cfg(feature = "duckdb")]
fn normalise(rec: Record, props: &IndexMap<String, Property>) -> Record {
    let mut out = Record::new();
    let mut used: Vec<String> = Vec::new();
    for (p, prop) in props {
        if let Some((k, v)) = rec.iter().find(|(k, _)| k.eq_ignore_ascii_case(p)) {
            out.insert(p.clone(), coerce_json(v.clone(), prop));
            used.push(k.clone());
        } else {
            // declared, but the table has no such column: null, as an empty cell is
            out.insert(p.clone(), Json::Null);
        }
    }
    for (k, v) in rec {
        if !used.contains(&k) {
            out.insert(k, v);
        }
    }
    out
}

/// 1240 → "1,240".
fn grouped(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The kinds an agent reads with SQL: their recipe names the query to run.
const SQL_KINDS: [&str; 19] = ["postgres", "postgresql", "mysql", "mariadb", "snowflake", "bigquery", "sqlserver", "mssql", "oracle", "redshift", "databricks", "duckdb", "sqlite", "clickhouse", "trino", "presto", "athena", "synapse", "sql"];

/// The ontology tables' names: an entity called one of these gets no view (`duck.rs`).
const ONTOLOGY_TABLES: [&str; 7] = ["nodes", "properties", "edges", "constraints", "actions", "sources", "decisions"];

/// A name as SQL writes it: as it is when it is a plain lower-case word, else in double quotes.
fn sql_ident(s: &str) -> String {
    let plain = !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit());
    if plain { s.to_string() } else { format!("\"{}\"", s.replace('"', "\"\"")) }
}

/// A table as SQL writes it, each dotted part on its own (`ops.public.bags`).
fn sql_table(t: &str) -> String {
    t.split('.').map(sql_ident).collect::<Vec<_>>().join(".")
}

/// A key as the `:name` placeholder of a copied query: lower-case letters, digits and `_` only, so
/// nothing a binding's `key:` holds rides along into the SQL an agent runs (`order_id` stays
/// `order_id`; `id; drop table x` becomes `id_drop_table_x`). A key that is not a field is E029.
fn placeholder(key: &str) -> String {
    let mut out = String::new();
    for c in key.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) { format!("key_{}", out).trim_end_matches('_').to_string() } else { out }
}

/// The query that opens an entity's rows in Data & SQL: its view (named after it, quoted), 20 rows.
/// `None` when it can have no view (an ontology table's name) or SQL is not in this build.
pub fn view_query(entity: &str) -> Option<String> {
    if !cfg!(feature = "duckdb") || ONTOLOGY_TABLES.iter().any(|r| r.eq_ignore_ascii_case(entity)) {
        return None;
    }
    Some(format!("select * from \"{}\" limit 20", entity.replace('"', "\"\"")))
}

/// How an agent reads a binding's rows when they are not read here, in the words `where_is` gives
/// and the page shows (screen-gaps theme B): the tool to call on another MCP server, the query to
/// run with its own connector, or the system to fetch from. Lorefile runs none of them.
pub fn agent_recipe(ont: &Ontology, t: &TypeDef, b: &TypeSource) -> Json {
    let mut j = agent_recipe_plain(ont, t, b);
    // which rows count and how a column becomes a field (format 4): said with the recipe
    let mut more: Vec<String> = Vec::new();
    if !b.filter.is_empty() {
        j["filter"] = json!(b.filter);
        more.push(format!("Keep only the rows where {}.", filter_words(&b.filter)));
    }
    if !b.convert.is_empty() {
        j["convert"] = json!(b.convert.iter().map(|(f, c)| (f.clone(), json!(c.words()))).collect::<serde_json::Map<String, Json>>());
        more.push(format!("Convert {}.", b.convert.iter().map(|(f, c)| format!("{} ({})", f, c.words())).collect::<Vec<_>>().join(", ")));
    }
    let paths: Vec<String> = b.columns.iter().filter(|(_, c)| TypeSource::path_of(c).is_some()).map(|(f, c)| { let (head, path) = TypeSource::path_of(c).unwrap_or_default(); format!("{} is `{}` inside the JSON in `{}`", f, path, head) }).collect();
    if !paths.is_empty() {
        more.push(format!("{}.", paths.join("; ")));
    }
    if !more.is_empty() {
        let w = j["words"].as_str().unwrap_or("").to_string();
        j["words"] = json!(format!("{} {}", w, more.join(" ")).trim().to_string());
    }
    j
}

/// "metadata.type is workspace_plan and status is active or trialing"
pub fn filter_words(filter: &IndexMap<String, OneOrMany<serde_yaml::Value>>) -> String {
    filter
        .iter()
        .map(|(c, vs)| {
            let vals: Vec<String> = vs.all().iter().map(yaml_text).collect();
            match vals.as_slice() {
                [one] => format!("{} is {}", c, one),
                many => format!("{} is {} or {}", c, many[..many.len() - 1].join(", "), many[many.len() - 1]),
            }
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

fn agent_recipe_plain(ont: &Ontology, t: &TypeDef, b: &TypeSource) -> Json {
    let src = ont.sources.get(&b.connection);
    let kind = src.map(|s| s.kind.to_ascii_lowercase()).unwrap_or_else(|| "unknown".into());
    let key = if b.key.is_empty() { t.key_property().unwrap_or_default() } else { b.key.clone() };
    if kind == "mcp" || !b.tool.is_empty() {
        let server = src.and_then(|s| crate::sources::masked(&s.server)).unwrap_or_default();
        let params = serde_json::to_string(&b.params).unwrap_or_else(|_| "{}".into());
        return json!({
            "how": "call", "connection": b.connection, "server": server, "tool": b.tool, "params": b.params, "key": key,
            "query": format!("{} {}", b.tool, params),
            "words": format!("Call tool `{}` on the `{}` MCP server with params {}; that server returns the rows, this ontology says what they mean.", b.tool, server, params),
        });
    }
    if crate::learn::is_from_user(&kind) {
        return json!({ "how": "file", "connection": b.connection, "table": b.table, "key": key, "words": crate::learn::hint(&t.name, &b.table) });
    }
    // a website (0.3.6, #10): open the page with the agent's own browser tool, signed in as the account
    if let Some(site) = src.and_then(crate::site::read) {
        let mut rc = crate::site::where_is_fields(&site, &b.table, None)["recipe"].clone();
        rc["key"] = json!(key);
        return rc;
    }
    let at = format!("{}.{}", b.connection, b.table);
    let keyed = if key.is_empty() { String::new() } else { format!(" (key {})", key) };
    if SQL_KINDS.contains(&kind.as_str()) {
        // a filter on plain columns goes into the query; one on a path inside JSON is said in words
        let kept: Vec<String> = b
            .filter
            .iter()
            .filter(|(c, _)| TypeSource::path_of(c).is_none())
            .map(|(c, vs)| {
                let vals: Vec<String> = vs.all().iter().map(|v| format!("'{}'", yaml_text(v).replace('\'', "''"))).collect();
                if vals.len() == 1 { format!("{} = {}", sql_ident(c), vals[0]) } else { format!("{} in ({})", sql_ident(c), vals.join(", ")) }
            })
            .collect();
        let also = |first: bool| if kept.is_empty() { String::new() } else { format!(" {} {}", if first { "where" } else { "and" }, kept.join(" and ")) };
        let keys: Vec<String> = if b.key.is_empty() { t.key_properties() } else { b.key_columns() };
        let by_key = keys.iter().map(|k| format!("{} = :{}", sql_ident(k), placeholder(k))).collect::<Vec<_>>().join(" and ");
        let query = if keys.is_empty() { format!("select * from {}{} limit 20", sql_table(&b.table), also(true)) } else { format!("select * from {} where {}{}", sql_table(&b.table), by_key, also(false)) };
        return json!({
            "how": "query", "connection": b.connection, "kind": kind, "table": b.table, "key": key, "query": query,
            "words": format!("Query {}{} with your own {} connector; the ontology only holds the binding.", at, keyed, kind),
        });
    }
    json!({
        "how": "fetch", "connection": b.connection, "kind": kind, "table": b.table, "key": key,
        "words": format!("Fetch the rows of {}{} with your own {} connector; the ontology only holds the binding.", at, keyed, kind),
    })
}

/// The recipe for rows read here: `instances`, or the SQL that opens them in Data & SQL.
pub fn read_here_recipe(entity: &str, sample: bool) -> Json {
    let sql = view_query(entity);
    let what = if sample { "Sample rows, read here" } else { "Readable here" };
    let words = match &sql {
        Some(q) => format!("{}: instances(type=\"{}\") lists them, and query runs SQL on them: {}", what, entity, q),
        None => format!("{}: instances(type=\"{}\") lists them.", what, entity),
    };
    let mut j = json!({ "how": "read_here", "words": words });
    if let Some(q) = sql {
        j["sql"] = json!(q);
    }
    if sample {
        j["sample"] = json!(true);
    }
    j
}

/// Which column holds each field: `{bag_id: "brs.bags.bag_id"}`, or for a tool `{passenger_id:
/// "list_passengers → passenger_id"}`. A field with no `columns:` entry is read from the column of
/// its own name.
pub fn field_columns(t: &TypeDef, b: &TypeSource) -> serde_json::Map<String, Json> {
    t.properties
        .keys()
        .map(|p| {
            let col = b.columns.get(p).cloned().unwrap_or_else(|| p.clone());
            let at = if b.table.is_empty() && !b.tool.is_empty() { format!("{} → {}", b.tool, col) } else { format!("{}.{}.{}", b.connection, b.table, col) };
            (p.clone(), json!(at))
        })
        .collect()
}

/// For the List's "Query these rows": the SQL that opens an entity's rows in Data & SQL when they
/// are read here (its own file or table, its sample's, or its parent's for a kind that picks the
/// parent's rows), and whether they are sample rows. `None` for rows an agent fetches elsewhere.
pub fn query_for(ont: &Ontology, entity: &str) -> Option<Json> {
    let t = ont.type_(entity)?;
    let base = if t.is_where_kind() { t.rows_of.as_ref().and_then(|b| ont.types.get(b))? } else { t };
    let here = !base.instances.is_empty() || base.rows_binding().and_then(|b| ont.sources.get(&b.connection)).map(|s| crate::sources::readable_kind(&s.kind)).unwrap_or(false);
    if !here {
        return None;
    }
    let sql = view_query(&t.name)?;
    Some(json!({ "sql": sql, "sample": base.sample.is_some() }))
}

impl<'a> DataLayer<'a> {
    pub fn new(ont: &'a Ontology) -> Self {
        DataLayer {
            ont,
            cache: RefCell::new(HashMap::new()),
            origins: RefCell::new(HashMap::new()),
            clashes: RefCell::new(HashMap::new()),
            #[cfg(feature = "duckdb")]
            db: OnceCell::new(),
            #[cfg(feature = "duckdb")]
            shared: None,
        }
    }

    /// A layer that opens the space's DuckDB only when a question needs it, and leaves it in
    /// `shared` for the requests after: loading a space no longer opens a database nobody asks.
    #[cfg(feature = "duckdb")]
    pub fn sharing(ont: &'a Ontology, shared: Shared<'a>) -> Self {
        DataLayer { shared: Some(shared), ..Self::new(ont) }
    }

    /// Reuse an already opened DuckDB (the web server shares one across requests).
    #[cfg(feature = "duckdb")]
    pub fn with_db(ont: &'a Ontology, db: Arc<Db>) -> Self {
        let layer = Self::new(ont);
        let _ = layer.db.set(Ok(db));
        layer
    }

    /// The process-wide DuckDB, opened on first use. Opening never retries:
    /// a failure is remembered and reported on every later call.
    #[cfg(feature = "duckdb")]
    pub fn db(&self) -> Result<Arc<Db>> {
        self.db
            .get_or_init(|| {
                let opened = Db::open(self.ont).map(Arc::new).map_err(|e| format!("{:#}", e));
                if let Some(sh) = &self.shared {
                    match &opened {
                        Ok(db) => {
                            let _ = sh.db.set(db.clone());
                        }
                        Err(e) => {
                            crate::notice(&format!("warn  DuckDB could not open for {}: {}", sh.dir.display(), e));
                            sh.failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
                opened
            })
            .clone()
            .map_err(|e| anyhow!("DuckDB is unavailable: {}", e))
    }

    /// Run one read-only SELECT/WITH statement over the ontology tables and the
    /// data views. Rows come back as JSON objects, at most `MAX_QUERY_ROWS`.
    #[cfg(feature = "duckdb")]
    pub fn query(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        let db = self.db()?;
        let mut res = db.query(sql, limit).map_err(|e| match self.user_file_named(sql) {
            // asked for rows that only ever arrive as a person's file: say so, not "table not found"
            Some(h) => anyhow!("{}", h),
            None => e,
        })?;
        // the views it names that hold sample rows (format 3) say so beside the rows
        let words = Self::sql_words(sql);
        res.from_sample = db
            .views()
            .into_iter()
            .filter(|(_, view, _)| words.iter().any(|w| w.eq_ignore_ascii_case(view)))
            .filter_map(|(name, _, _)| self.sample_note(&name))
            .collect();
        Ok(res)
    }

    /// The words of a statement, as names could be in it.
    #[cfg(feature = "duckdb")]
    fn sql_words(sql: &str) -> Vec<&str> {
        sql.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
    }

    /// The from_user sentence for the first entity the SQL names whose rows come from a person's file.
    #[cfg(feature = "duckdb")]
    fn user_file_named(&self, sql: &str) -> Option<String> {
        let words = Self::sql_words(sql);
        self.ont.types.values().find(|t| words.iter().any(|w| w.eq_ignore_ascii_case(&t.name))).and_then(|t| self.user_file_hint(&t.name))
    }

    /// Lorefile's own SQL (a guardrail's `sql:`, `validate --rows`): the same statement and guard as
    /// `query`, run over the unmasked rows, so a rule about a personal or restricted field reads the
    /// value itself. Its result is a verdict; it is never what a person or an agent reads.
    #[cfg(feature = "duckdb")]
    pub fn query_raw(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        let db = self.db()?;
        db.query_raw(sql, limit).map_err(|e| match self.user_file_named(sql) {
            Some(h) => anyhow!("{}", h),
            None => e,
        })
    }

    #[cfg(not(feature = "duckdb"))]
    pub fn query(&self, _sql: &str, _limit: usize) -> Result<QueryResult> {
        anyhow::bail!("this binary was built without the `duckdb` feature; rebuild with default features to use query")
    }

    #[cfg(not(feature = "duckdb"))]
    pub fn query_raw(&self, _sql: &str, _limit: usize) -> Result<QueryResult> {
        anyhow::bail!("this binary was built without the `duckdb` feature; rebuild with default features to use query")
    }

    fn file_path(&self, src: &SourceDef, table: &str) -> PathBuf {
        let folder = src.path.clone().unwrap_or_else(|| "data".into());
        let mut p = self.ont.root.join(folder);
        if table.ends_with(".csv") {
            p.push(table);
        } else {
            p.push(format!("{}.csv", table));
        }
        p
    }

    /// The csv file a binding reads, where it really is, when it is inside the space's folder or
    /// a `--data-dir` (`sources::fence`); one that is not there keeps its path, so opening it says
    /// so as before. Outside, it is never opened, and the error says why and what to do.
    fn readable_file(&self, src: &SourceDef, table: &str) -> Result<PathBuf> {
        let p = self.file_path(src, table);
        match crate::sources::fence(&self.ont.root, &p) {
            Ok(f) => Ok(f.path),
            Err(crate::sources::Unfenced::Missing) => Ok(p),
            Err(crate::sources::Unfenced::Outside(real)) => Err(anyhow!("{}", crate::sources::outside_words(&src.connection, &real))),
        }
    }

    fn props_of(t: &TypeDef) -> IndexMap<String, Property> {
        t.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect()
    }

    /// The binding a type's rows are read through, if it resolves: its `sample:` when it has one
    /// (format 3), else its source.
    fn binding_of<'b>(&'b self, t: &'b TypeDef) -> Option<(&'b SourceDef, &'b TypeSource)> {
        let b = t.rows_binding()?;
        self.ont.sources.get(&b.connection).map(move |s| (s, b))
    }

    /// When a type's rows here are sample rows (its own `sample:`, or its parent's for a kind that
    /// picks the parent's rows), the sentence that says so: "Sample rows (sample_day.bags), not
    /// the real ones: those are in brs." `None` when the rows are the real ones.
    pub fn sample_note(&self, type_name: &str) -> Option<String> {
        let t = self.ont.type_(type_name)?;
        let base = if t.is_where_kind() { t.rows_of.as_ref().and_then(|b| self.ont.types.get(b))? } else { t };
        let s = base.sample.as_ref()?;
        let at = if s.table.is_empty() { s.tool.as_str() } else { s.table.as_str() };
        Some(match &base.source {
            Some(real) => format!("From the sample rows ({}.{}), not from {}: the real {} rows are there, read them with your own connector.", s.connection, at, real.connection, base.name),
            None => format!("From the sample rows ({}.{}): {} names no real source yet.", s.connection, at, base.name),
        })
    }

    /// Does a row match a kind's `where` (every field one of its values, after the usual coercion)?
    pub fn where_matches(rec: &Record, w: &IndexMap<String, Vec<serde_yaml::Value>>, props: &IndexMap<String, Property>) -> bool {
        w.iter().all(|(f, vals)| {
            let Some(got) = rec.get(f) else { return false };
            vals.iter().any(|v| {
                let raw = match v {
                    serde_yaml::Value::String(x) => x.clone(),
                    other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
                };
                let want = match props.get(f) {
                    Some(p) => coerce(&raw, p),
                    None => yaml_to_json(v),
                };
                match (got, &want) {
                    (Json::String(a), Json::String(b)) => a.eq_ignore_ascii_case(b.as_str()),
                    (a, b) => a == b || a.to_string().trim_matches('"').eq_ignore_ascii_case(b.to_string().trim_matches('"')),
                }
            })
        })
    }

    /// Can rows of this type be read here (inline, csv, or a kind DuckDB reads)?
    pub fn is_local(&self, t: &TypeDef) -> bool {
        if let Some(base) = t.rows_of.as_ref().filter(|_| t.is_where_kind()).and_then(|b| self.ont.types.get(b)) {
            return self.is_local(base);
        }
        // `rows: kinds`: read here when every kind's rows are
        if t.rows_are_kinds() {
            let kinds = self.row_kinds(t);
            return !kinds.is_empty() && kinds.iter().all(|k| self.ont.types.get(k).map(|x| self.is_local(x)).unwrap_or(false));
        }
        if !t.instances.is_empty() {
            return true;
        }
        match self.binding_of(t) {
            Some((src, _)) => src.kind.eq_ignore_ascii_case("csv") || duck_kind(&src.kind),
            None => false,
        }
    }

    /// The fields `t` declares that the file or table its rows are read from here has no column
    /// for, with where that is (`data/flights.csv`). Each reads as null in every row, as an empty
    /// cell does, on purpose: one area adding a field to another's entity breaks no rule. W133 and
    /// a check whose rule reads one say so. A kind that picks its parent's rows answers for the
    /// fields it adds. `None` when its rows are not read from a file here, or the file can't be
    /// read (W106 and W132 say why).
    pub fn missing_columns(&self, t: &TypeDef) -> Option<(String, Vec<MissingColumn>)> {
        if t.is_where_kind() {
            let base = t.rows_of.as_ref().and_then(|b| self.ont.types.get(b))?;
            let (shown, cols, _) = self.columns_read(base)?;
            let added: Vec<MissingColumn> = t
                .properties
                .keys()
                .filter(|p| !base.properties.contains_key(*p) && !cols.iter().any(|c| c.eq_ignore_ascii_case(p)))
                .map(|p| MissingColumn { field: p.clone(), column: p.clone() })
                .collect();
            return Some((shown, added));
        }
        let (_, b) = self.binding_of(t)?;
        let (shown, cols, renamed) = self.columns_read(t)?;
        let missing: Vec<MissingColumn> = t
            .properties
            .keys()
            .filter_map(|p| {
                let column = b.columns.get(p).cloned().unwrap_or_else(|| p.clone());
                // a DuckDB view has the field's own name once `columns:` renamed the column
                let want = if renamed { p } else { &column };
                let has = |w: &str| cols.iter().any(|c| c.eq_ignore_ascii_case(w));
                // a path inside a JSON column (`metadata.plan`) is there when its column is
                let found = has(want) || (!renamed && TypeSource::path_of(&column).map(|(head, _)| has(head)).unwrap_or(false));
                (!found).then(|| MissingColumn { field: p.clone(), column })
            })
            .collect();
        Some((shown, missing))
    }

    /// The columns a type's own rows are read with, and where from in words: a csv file's header
    /// as written, or a DuckDB view's (renamed to the fields `columns:` maps them to: `true`).
    fn columns_read(&self, t: &TypeDef) -> Option<(String, Vec<String>, bool)> {
        let (src, b) = self.binding_of(t)?;
        if src.kind.eq_ignore_ascii_case("csv") {
            if b.table.contains('*') {
                return None;
            }
            let path = self.readable_file(src, &b.table).ok()?;
            let mut rdr = csv::ReaderBuilder::new().trim(csv::Trim::All).flexible(true).from_path(&path).ok()?;
            let headers: Vec<String> = rdr.headers().ok()?.iter().map(|h| h.to_string()).collect();
            return Some((self.rows_file_words(src, &b.table), headers, false));
        }
        #[cfg(feature = "duckdb")]
        if duck_kind(&src.kind) {
            let db = self.db().ok()?;
            let view = db.view(&t.name)?;
            return Some((self.rows_file_words(src, &b.table), view.columns.clone(), true));
        }
        None
    }

    /// Where a binding's rows are, as a person finds them in the space: `data/flights.csv`,
    /// `data/parts.parquet`, or `warehouse.duckdb, table orders`.
    fn rows_file_words(&self, src: &SourceDef, table: &str) -> String {
        let kind = src.kind.to_ascii_lowercase();
        if kind == "duckdb" {
            return format!("{}, table {}", src.path.clone().unwrap_or_default(), table);
        }
        let folder = src.path.clone().unwrap_or_else(|| "data".into());
        let has_ext = std::path::Path::new(table).extension().is_some();
        let file = if has_ext { table.to_string() } else { format!("{}.{}", table, kind) };
        std::path::Path::new(&folder).join(file).display().to_string()
    }

    /// The rows written in the entity's own `instances:`. A field it declares that a row leaves
    /// out reads as null, as a file's missing column does (0.3.4, B2): one area adding a field to
    /// another's entity breaks none of its rows. A check whose rule reads one says so.
    fn inline_rows(t: &TypeDef) -> Vec<Record> {
        t.instances
            .iter()
            .map(|inst| {
                // a row's `decided:` is who decided it, not a field (unless the entity declares one)
                let decided_is_field = t.properties.contains_key("decided");
                let mut rec: Record = inst.iter().filter(|(k, _)| decided_is_field || k.as_str() != "decided").map(|(k, v)| (k.clone(), yaml_to_json(v))).collect();
                for p in t.properties.keys() {
                    if !rec.keys().any(|k| k.eq_ignore_ascii_case(p)) {
                        rec.insert(p.clone(), Json::Null);
                    }
                }
                rec
            })
            .collect()
    }

    /// The fields `t` declares that its inline `instances:` row keyed `key` leaves out (read as
    /// null); empty when no inline row has that key. A `where` kind answers for its parent's rows.
    pub fn inline_absent(&self, t: &TypeDef, key: &str) -> Vec<String> {
        let base = t.rows_of.as_ref().filter(|_| t.is_where_kind()).and_then(|b| self.ont.types.get(b)).unwrap_or(t);
        let kp = base.key_property();
        if base.composite_key() {
            let rows = Self::inline_rows(base);
            let Some(i) = rows.iter().position(|r| crate::rules::composite_key_of(r, base).eq_ignore_ascii_case(key.trim())) else { return Vec::new() };
            let inst = &base.instances[i];
            return t.properties.keys().filter(|p| !inst.keys().any(|k| k.eq_ignore_ascii_case(p))).cloned().collect();
        }
        let hit = base.instances.iter().find(|inst| {
            let v = kp.as_ref().and_then(|k| inst.get(k)).or_else(|| inst.get("id")).or_else(|| inst.get("name"));
            match v.map(yaml_to_json) {
                Some(Json::String(s)) => s.eq_ignore_ascii_case(key),
                Some(Json::Number(n)) => n.to_string() == key,
                _ => false,
            }
        });
        let Some(inst) = hit else { return Vec::new() };
        t.properties.keys().filter(|p| !inst.keys().any(|k| k.eq_ignore_ascii_case(p))).cloned().collect()
    }

    fn csv_rows(&self, src: &SourceDef, binding: &TypeSource, props: &IndexMap<String, Property>) -> Result<Vec<Record>> {
        let path = self.readable_file(src, &binding.table)?;
        let mut rdr = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .flexible(true)
            .from_path(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        let headers: Vec<String> = rdr.headers()?.iter().map(|h| h.to_string()).collect();
        // property → column (default: same name)
        let col_for: IndexMap<String, String> = props
            .keys()
            .map(|p| (p.clone(), binding.columns.get(p).cloned().unwrap_or_else(|| p.clone())))
            .collect();
        let mut rows = Vec::new();
        for result in rdr.records() {
            let row = result?;
            let get = |col: &str| -> Option<&str> {
                headers.iter().position(|h| h.eq_ignore_ascii_case(col)).and_then(|i| row.get(i))
            };
            // a column, or a path inside the JSON a column holds (`metadata.plan`, format 4)
            let cell = |col: &str| -> Option<Json> {
                if let Some(raw) = get(col) {
                    return Some(json!(raw));
                }
                let (head, path) = TypeSource::path_of(col)?;
                json_path(get(head)?, path)
            };
            // the rows the binding's `filter:` keeps (format 4)
            if !binding.filter.is_empty() && !filter_keeps(&binding.filter, cell) {
                continue;
            }
            let mut rec = Record::new();
            for (p, col) in &col_for {
                // a field the entity declares but the file has no column for reads as null, as an
                // empty cell does: one area adding a field to another's entity breaks no rule
                let v = match (get(col), binding.convert.get(p)) {
                    (Some(raw), None) => coerce(raw, &props[p]),
                    _ => match cell(col) {
                        Some(v) => {
                            let v = match binding.convert.get(p) {
                                Some(c) => convert_value(v, c, &props[p]),
                                None => v,
                            };
                            coerce_json(v, &props[p])
                        }
                        None => Json::Null,
                    },
                };
                rec.insert(p.clone(), v);
            }
            // keep extra columns too, as strings, so rules can use them
            for (i, h) in headers.iter().enumerate() {
                if !col_for.values().any(|c| c.eq_ignore_ascii_case(h)) {
                    if let Some(raw) = row.get(i) {
                        rec.insert(h.clone(), json!(raw));
                    }
                }
            }
            rows.push(rec);
        }
        Ok(rows)
    }

    /// All rows for a type: inline instances first, then its source if readable here.
    pub fn instances(&self, type_name: &str) -> Result<Vec<Record>> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        if let Some(rows) = self.cache.borrow().get(&t.name) {
            return Ok(rows.clone());
        }
        let props = Self::props_of(t);
        // a kind that picks its parent's rows: the parent's rows that match, never a union
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or_default();
            let rows: Vec<Record> = if self.ont.types.contains_key(&base) { self.instances(&base)? } else { vec![] };
            let rows: Vec<Record> = rows
                .into_iter()
                .filter(|r| Self::where_matches(r, &t.where_all, &props))
                .map(|mut r| {
                    type_kind_fields(&mut r, &props);
                    null_missing(&mut r, &props);
                    r
                })
                .collect();
            self.cache.borrow_mut().insert(t.name.clone(), rows.clone());
            return Ok(rows);
        }
        let mut rows = Self::inline_rows(t);
        // `rows: kinds` (format 4): the rows of each kind, each read through its own binding
        if t.rows_are_kinds() {
            for k in self.row_kinds(t) {
                rows.extend(self.instances(&k)?);
            }
            self.cache.borrow_mut().insert(t.name.clone(), rows.clone());
            return Ok(rows);
        }
        let mut bound: Vec<Record> = Vec::new();
        if let Some((src, binding)) = self.binding_of(t) {
            if src.kind.eq_ignore_ascii_case("csv") {
                bound.extend(self.csv_rows(src, binding, &props)?);
            } else if duck_kind(&src.kind) {
                #[cfg(feature = "duckdb")]
                {
                    let db = self.db()?;
                    bound.extend(db.rows(&t.name, duck::MAX_INSTANCE_ROWS)?.into_iter().map(|r| normalise(r, &props)));
                }
            }
        }
        let rows = if t.row_from.is_empty() {
            rows.extend(bound);
            rows
        } else {
            self.lay_extension(t, rows, bound)
        };
        self.cache.borrow_mut().insert(t.name.clone(), rows.clone());
        Ok(rows)
    }

    /// The rows of an entity this space extends (#71): the base's own first (inline, then through
    /// its binding), then each row an extension adds, except one whose key the base already has,
    /// which is left out and kept in `clashes` (`validate --rows` names it, E044). So a key always
    /// finds the base's row, and an extension only adds (the 0.4.4 review, engineer 1).
    fn lay_extension(&self, t: &TypeDef, inline: Vec<Record>, bound: Vec<Record>) -> Vec<Record> {
        let keys = t.key_properties();
        let key_of = |r: &Record| -> Option<String> {
            if keys.is_empty() {
                return None;
            }
            let parts: Option<Vec<String>> = keys.iter().map(|k| r.get(k.as_str()).filter(|v| !v.is_null()).map(crate::ontology::yaml_words_json)).collect();
            parts.map(|p| p.join("|").to_lowercase())
        };
        let mut base: Vec<Record> = Vec::new();
        let mut added: Vec<(Record, String)> = Vec::new();
        for (i, r) in inline.into_iter().enumerate() {
            match t.row_from.get(i).filter(|f| **f != t.file) {
                Some(f) => added.push((r, f.clone())),
                None => base.push(r),
            }
        }
        let mut origins: Vec<String> = vec![t.file.clone(); base.len() + bound.len()];
        base.extend(bound);
        let taken: std::collections::HashSet<String> = base.iter().filter_map(|r| key_of(r)).collect();
        let mut clashes = Vec::new();
        for (r, f) in added {
            match key_of(&r) {
                Some(k) if taken.contains(&k) => clashes.push((keys.iter().map(|x| r.get(x.as_str()).map(crate::ontology::yaml_words_json).unwrap_or_default()).collect::<Vec<_>>().join("|"), f)),
                _ => {
                    base.push(r);
                    origins.push(f);
                }
            }
        }
        self.origins.borrow_mut().insert(t.name.clone(), origins);
        self.clashes.borrow_mut().insert(t.name.clone(), clashes);
        base
    }

    /// The file each row `instances` lists comes from, in its order, for an entity this space
    /// extends (#71); empty for any other entity.
    pub fn row_origins(&self, type_name: &str) -> Vec<String> {
        let Some(t) = self.ont.type_(type_name) else { return Vec::new() };
        if t.row_from.is_empty() || self.instances(&t.name).is_err() {
            return Vec::new();
        }
        self.origins.borrow().get(&t.name).cloned().unwrap_or_default()
    }

    /// The extension rows `instances` leaves out because the base already has their key, as
    /// (key, file): what `validate --rows` says (E044).
    pub fn row_clashes(&self, type_name: &str) -> Vec<(String, String)> {
        let Some(t) = self.ont.type_(type_name) else { return Vec::new() };
        if t.row_from.is_empty() || self.instances(&t.name).is_err() {
            return Vec::new();
        }
        self.clashes.borrow().get(&t.name).cloned().unwrap_or_default()
    }

    /// Find one row by its key value (or by `name` / `id` as a fallback).
    pub fn find(&self, type_name: &str, key: &str) -> Result<Option<Record>> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        let key_prop = t.key_property();
        // a composite key (format 4): the row whose key fields' values, joined with `|`, are the key
        if t.composite_key() && !t.is_where_kind() {
            return Ok(self.instances(&t.name)?.into_iter().find(|r| crate::rules::composite_key_of(r, t).eq_ignore_ascii_case(key.trim())));
        }
        let matches = |v: &Json| -> bool {
            match v {
                Json::String(s) => s.eq_ignore_ascii_case(key),
                Json::Number(n) => n.to_string() == key,
                _ => false,
            }
        };
        let scan = |rows: &[Record]| -> Option<Record> {
            if let Some(kp) = &key_prop {
                if let Some(r) = rows.iter().find(|r| r.get(kp).map(matches).unwrap_or(false)) {
                    return Some(r.clone());
                }
            }
            rows.iter()
                .find(|r| r.get("name").map(matches).unwrap_or(false) || r.get("id").map(matches).unwrap_or(false))
                .cloned()
        };

        // `rows: kinds`: the key among each kind's rows, by that kind's own key
        if t.rows_are_kinds() {
            return Ok(self.find_kind(&t.name, key)?.map(|(_, r)| r));
        }
        // a `where` kind: the key among its parent's rows, then its `where`
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or_default();
            if !self.ont.types.contains_key(&base) {
                return Ok(None);
            }
            let props = Self::props_of(t);
            return Ok(self.find(&base, key)?.filter(|r| Self::where_matches(r, &t.where_all, &props)).map(|mut r| {
                type_kind_fields(&mut r, &props);
                null_missing(&mut r, &props);
                r
            }));
        }
        #[cfg(feature = "duckdb")]
        if let Some((src, binding)) = self.binding_of(t) {
            if duck_kind(&src.kind) {
                // inline rows first, then one indexed lookup instead of loading the table
                if let Some(r) = scan(&Self::inline_rows(t)) {
                    return Ok(Some(r));
                }
                let mut cols: Vec<String> = Vec::new();
                for c in [key_prop.clone().unwrap_or_default(), binding.key.clone(), "name".into(), "id".into()] {
                    if !c.is_empty() && !cols.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                        cols.push(c);
                    }
                }
                let props = Self::props_of(t);
                return Ok(self.db()?.find(&t.name, &cols, key)?.map(|r| normalise(r, &props)));
            }
        }
        Ok(scan(&self.instances(&t.name)?))
    }

    /// The kinds a `rows: kinds` parent's rows come from: the entities that extend it directly and
    /// have rows of their own (a binding, a sample or inline rows), not the ones that pick rows by
    /// `where`.
    pub fn row_kinds(&self, t: &TypeDef) -> Vec<String> {
        self.ont.types.values().filter(|k| k.parent.as_deref() == Some(t.name.as_str()) && !k.is_where_kind() && (k.rows_binding().is_some() || !k.instances.is_empty() || k.rows_are_kinds())).map(|k| k.name.clone()).collect()
    }

    /// For a `rows: kinds` parent: which kind has a row with this key, and the row. Any other
    /// entity: itself, when it has the row.
    pub fn find_kind(&self, type_name: &str, key: &str) -> Result<Option<(String, Record)>> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        if !t.rows_are_kinds() {
            return Ok(self.find(&t.name, key)?.map(|r| (t.name.clone(), r)));
        }
        for k in self.row_kinds(t) {
            if let Some((deepest, r)) = self.find_kind(&k, key)? {
                return Ok(Some((deepest, r)));
            }
        }
        Ok(None)
    }

    /// Whether a link's own table, read here (a csv, parquet or duckdb table inside the space's
    /// folder), has the pair `from` → `to` (keys compared as text, case ignored). `None` when it is
    /// not read here (no `source:`, another kind of source, a file outside the folder or missing),
    /// or when a parquet or duckdb table holds more rows than are read (`duck::MAX_INSTANCE_ROWS`)
    /// and the pair is not among them: then a check can't say whether two rows are linked. The
    /// table is read once per layer.
    pub fn link_pair(&self, rel: &Relationship, from: &str, to: &str) -> Option<bool> {
        let binding = rel.source.as_ref()?;
        let src = self.ont.sources.get(&binding.connection)?;
        if !(src.kind.eq_ignore_ascii_case("csv") || duck_kind(&src.kind)) {
            return None;
        }
        if src.kind.eq_ignore_ascii_case("csv") && !self.readable_file(src, &binding.table).map(|p| p.is_file()).unwrap_or(false) {
            return None;
        }
        let key = format!("link:{}", rel.qualified());
        if !self.cache.borrow().contains_key(&key) {
            let rows = self.edges(&rel.qualified()).ok()?;
            self.cache.borrow_mut().insert(key.clone(), rows);
        }
        let cache = self.cache.borrow();
        let rows = cache.get(&key)?;
        let text = |v: Option<&Json>| -> String {
            match v {
                Some(Json::String(s)) => s.trim().to_string(),
                Some(Json::Number(n)) => n.to_string(),
                Some(Json::Bool(b)) => b.to_string(),
                _ => String::new(),
            }
        };
        let hit = rows.iter().any(|r| text(r.get("from")).eq_ignore_ascii_case(from.trim()) && text(r.get("to")).eq_ignore_ascii_case(to.trim()));
        // a csv is read whole; a parquet or duckdb table up to the row cap
        #[cfg(feature = "duckdb")]
        let capped = duck_kind(&src.kind) && rows.len() >= duck::MAX_INSTANCE_ROWS;
        #[cfg(not(feature = "duckdb"))]
        let capped = false;
        if hit {
            Some(true)
        } else if capped {
            None
        } else {
            Some(false)
        }
    }

    /// Rows for an edge table, if the relationship has a readable source.
    pub fn edges(&self, rel_name: &str) -> Result<Vec<Record>> {
        let rels = self.ont.relationship(rel_name);
        let rel = rels.first().ok_or_else(|| anyhow!("unknown relationship {}", rel_name))?;
        let Some(binding) = &rel.source else { return Ok(vec![]) };
        let Some(src) = self.ont.sources.get(&binding.connection) else { return Ok(vec![]) };
        let rename = |h: &str| -> String {
            if h.eq_ignore_ascii_case(&binding.from_key) {
                "from".to_string()
            } else if h.eq_ignore_ascii_case(&binding.to_key) {
                "to".to_string()
            } else {
                h.to_string()
            }
        };
        if duck_kind(&src.kind) {
            #[cfg(feature = "duckdb")]
            {
                let db = self.db()?;
                let raw = db.rows(&rel.qualified(), duck::MAX_INSTANCE_ROWS)?;
                return Ok(raw
                    .into_iter()
                    .map(|r| {
                        r.into_iter()
                            .map(|(k, v)| {
                                let v = match rel.properties.iter().find(|(p, _)| p.eq_ignore_ascii_case(&k)) {
                                    Some((_, p)) => coerce_json(v, p),
                                    None => v,
                                };
                                (rename(&k), v)
                            })
                            .collect()
                    })
                    .collect());
            }
        }
        if !src.kind.eq_ignore_ascii_case("csv") {
            return Ok(vec![]);
        }
        let path = self.readable_file(src, &binding.table)?;
        let mut rdr = csv::ReaderBuilder::new().trim(csv::Trim::All).flexible(true).from_path(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        let headers: Vec<String> = rdr.headers()?.iter().map(|h| h.to_string()).collect();
        let mut rows = Vec::new();
        for result in rdr.records() {
            let row = result?;
            let mut rec = Record::new();
            for (i, h) in headers.iter().enumerate() {
                if let Some(raw) = row.get(i) {
                    let v = match rel.properties.get(h) {
                        Some(p) => coerce(raw, p),
                        None => json!(raw),
                    };
                    rec.insert(rename(h), v);
                }
            }
            rows.push(rec);
        }
        Ok(rows)
    }

    /// For an entity whose rows come from a person's file (`kind: from_user`), the sentence that
    /// says so; `None` for anything else.
    /// Where a type's rows are when they are on a website (0.3.6, #10): `instances` says so
    /// instead of "0 rows".
    pub fn website_hint(&self, type_name: &str) -> Option<String> {
        let t = self.ont.type_(type_name)?;
        let b = t.source.as_ref()?;
        let site = self.ont.sources.get(&b.connection).and_then(crate::site::read)?;
        Some(crate::site::instances_hint(&t.name, &site, b.table.trim()))
    }

    pub fn user_file_hint(&self, type_name: &str) -> Option<String> {
        let t = self.ont.type_(type_name)?;
        let (src, b) = self.binding_of(t)?;
        crate::learn::is_from_user(&src.kind).then(|| crate::learn::hint(&t.name, &b.table))
    }

    /// Where the rows live, plus a live row count when readable here; a binding on a system that
    /// doesn't exist yet (its source says `status: planned` or `proposed`) says so first.
    pub fn where_is(&self, type_name: &str) -> Result<Json> {
        let mut j = self.where_is_inner(type_name)?;
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        let base = t.rows_of.as_ref().filter(|_| t.is_where_kind()).and_then(|b| self.ont.types.get(b)).unwrap_or(t);
        // which rows the binding keeps and how columns become fields (format 4)
        if let Some(b) = base.source.as_ref() {
            if !b.filter.is_empty() {
                j["filter"] = json!(b.filter);
            }
            if !b.convert.is_empty() {
                j["convert"] = json!(b.convert.iter().map(|(f, c)| (f.clone(), json!(c.words()))).collect::<serde_json::Map<String, Json>>());
            }
        }
        // copies of the rows elsewhere (format 4): each with its recipe; the record wins
        if !base.copies.is_empty() {
            let copies: Vec<Json> = base
                .copies
                .iter()
                .map(|c| {
                    let b = c.binding();
                    let kind = self.ont.sources.get(&c.connection).map(|s| s.kind.clone()).unwrap_or_else(|| "unknown".into());
                    let mut cj = json!({ "connection": c.connection, "kind": kind, "authority": "copy", "recipe": agent_recipe(self.ont, base, &b) });
                    for (k, v) in [("table", &c.table), ("tool", &c.tool), ("key", &c.key), ("description", &c.description)] {
                        if !v.is_empty() {
                            cj[k] = json!(v);
                        }
                    }
                    if let Some(l) = &c.lag {
                        cj["lag"] = json!(l);
                    }
                    cj
                })
                .collect();
            let names: Vec<String> = base.copies.iter().map(|c| format!("{}.{}{}", c.connection, if c.table.is_empty() { c.tool.as_str() } else { c.table.as_str() }, c.lag.as_deref().map(|l| format!(" (up to {} behind)", l)).unwrap_or_default())).collect();
            let record = base.source.as_ref().map(|b| format!("`{}`", b.connection)).unwrap_or_else(|| "the record".into());
            let words = format!("Copies: {}. The record ({}) wins when they disagree.", names.join(", "), record);
            let hint = j["hint"].as_str().map(|h| format!("{} {}", h, words)).unwrap_or(words);
            j["hint"] = json!(hint);
            j["copies"] = json!(copies);
        }
        if let Some(s) = base.source.as_ref().and_then(|b| self.ont.sources.get(&b.connection)) {
            if let (Some(st), Some(words)) = (crate::sources::not_live(s), crate::sources::not_live_words(s)) {
                j["system_status"] = json!(st);
                let hint = j["hint"].as_str().map(|h| format!("{}. {}", words, h)).unwrap_or_else(|| words.clone());
                j["hint"] = json!(hint);
            }
        }
        // an entity this space extends (#71): its added rows live in the space's file, beside the base's
        if let (Some(w), Some(file)) = (self.ont.extension_words(t), t.extension.as_ref()) {
            j["extension"] = json!(file);
            j["extension_words"] = json!(format!("{}. Rows this space adds are in {}; `set_row` writes there.", w, file));
        }
        Ok(j)
    }

    fn where_is_inner(&self, type_name: &str) -> Result<Json> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        let mut j = json!({ "type": t.name, "key": t.key_property() });
        // `rows: kinds` (format 4): where each kind's rows are, each found by its own key
        if t.rows_are_kinds() {
            let mut kinds: Vec<Json> = Vec::new();
            let mut words: Vec<String> = Vec::new();
            for k in self.row_kinds(t) {
                let kj = self.where_is(&k)?;
                let at = kj["table"].as_str().filter(|s| !s.is_empty()).or_else(|| kj["tool"].as_str()).map(|tb| format!(" in {}.{}", kj["connection"].as_str().unwrap_or(""), tb)).unwrap_or_default();
                words.push(format!("{}{} (key {})", k, at, kj["key"].as_str().unwrap_or("?")));
                kinds.push(json!({ "kind": k, "connection": kj["connection"], "table": kj["table"], "tool": kj.get("tool"), "key": kj["key"], "readable_here": kj["readable_here"] }));
            }
            let here = self.is_local(t);
            j["rows_of_kinds"] = json!(kinds);
            j["readable_here"] = json!(here);
            if here {
                j["row_count"] = json!(self.instances(&t.name)?.len());
            }
            j["hint"] = json!(if words.is_empty() { format!("{} says its rows are its kinds', and no kind has rows yet.", t.name) } else { format!("{}'s rows are its kinds' rows: {}. Look a key up in each.", t.name, words.join("; ")) });
            return Ok(j);
        }
        // a kind that picks its parent's rows: where those are, and which to keep
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or_default();
            let words = crate::ontology::Ontology::where_words(&t.where_all);
            let mut parent = if self.ont.types.contains_key(&base) { self.where_is(&base)? } else { json!({}) };
            j["kind_of"] = json!(t.parent);
            j["rows_of"] = json!(base);
            j["where"] = json!(t.where_all);
            for k in ["connection", "kind", "table", "readable_here", "path", "sample", "recipe"] {
                if let Some(v) = parent.get(k) {
                    j[k] = v.clone();
                }
            }
            if parent["sample"]["readable_here"] == true {
                j["sample"]["row_count"] = json!(self.instances(&t.name)?.len());
            }
            if self.ont.graded.has_file {
                j["trust"] = self.ont.grade_of(crate::trust::Kind::Binding, &t.name).to_json(crate::trust::Kind::Binding);
            }
            if parent["readable_here"] == true || parent["sample"]["readable_here"] == true {
                j["recipe"] = read_here_recipe(&t.name, parent["readable_here"] != true);
            }
            if parent["readable_here"] == true {
                j["row_count"] = json!(self.instances(&t.name)?.len());
                j["hint"] = json!(format!("{}'s rows where {}: readable here with `instances` or `query`.", base, words));
            } else {
                let at = parent["table"].as_str().map(|tb| format!(" (in {}.{})", parent["connection"].as_str().unwrap_or(""), tb)).unwrap_or_default();
                j["hint"] = json!(format!("{}'s rows{} where {}: fetch them with your own connector and keep those.", base, at, words));
            }
            if let Some(o) = parent.as_object_mut() {
                o.clear();
            }
            return Ok(j);
        }
        // a sample beside the source (format 3): the answer is the real system; the sample is what
        // `instances` and `validate` read here, and they say so
        if let Some(sm) = &t.sample {
            if let Some(b) = &t.source {
                let src = self.ont.sources.get(&b.connection);
                j["connection"] = json!(b.connection);
                j["kind"] = json!(src.map(|s| s.kind.clone()).unwrap_or_else(|| "unknown".into()));
                j["table"] = json!(b.table);
                j["key_column"] = json!(b.key);
                j["columns"] = json!(b.columns);
                j["field_columns"] = json!(field_columns(t, b));
                j["recipe"] = agent_recipe(self.ont, t, b);
                // the real system's settings an agent's query needs, never one that could be a secret
                if let Some(s) = src.filter(|s| !s.config.is_empty() && !s.kind.eq_ignore_ascii_case("mcp")) {
                    j["config"] = json!(crate::sources::safe_config(s));
                }
                if !b.tool.is_empty() {
                    j["tool"] = json!(b.tool);
                    j["params"] = json!(b.params);
                    if let Some(server) = src.and_then(|s| crate::sources::masked(&s.server)) {
                        j["server"] = json!(server);
                    }
                }
                if self.ont.graded.has_file {
                    j["trust"] = self.ont.grade_of(crate::trust::Kind::Binding, &t.name).to_json(crate::trust::Kind::Binding);
                }
            } else {
                j["connection"] = Json::Null;
            }
            j["readable_here"] = json!(false);
            let ssrc = self.ont.sources.get(&sm.connection);
            let mut sj = json!({ "connection": sm.connection, "kind": ssrc.map(|s| s.kind.clone()).unwrap_or_else(|| "unknown".into()), "table": sm.table });
            let readable = ssrc.map(|s| s.kind.eq_ignore_ascii_case("csv") || duck_kind(&s.kind)).unwrap_or(false);
            sj["readable_here"] = json!(readable);
            if let Some(s) = ssrc.filter(|s| s.kind.eq_ignore_ascii_case("csv")) {
                sj["path"] = json!(crate::sources::mask_userinfo(&self.file_path(s, &sm.table).display().to_string()));
            }
            if readable {
                sj["row_count"] = json!(self.instances(&t.name).map(|r| r.len()).unwrap_or(0));
                sj["recipe"] = read_here_recipe(&t.name, true);
            }
            sj["field_columns"] = json!(field_columns(t, sm));
            j["sample"] = sj;
            let real = t.source.as_ref().map(|b| format!("The real rows are in {} ({}): query them with your own connector.", b.connection, if b.table.is_empty() { b.tool.as_str() } else { b.table.as_str() })).unwrap_or_else(|| "No real source is named yet.".to_string());
            j["hint"] = json!(format!("{} `instances` and `validate` read the sample rows in {}.{} instead, and say so: use them to try a rule, never as the truth.", real, sm.connection, if sm.table.is_empty() { sm.tool.as_str() } else { sm.table.as_str() }));
            return Ok(j);
        }
        match &t.source {
            Some(b) => {
                let src = self.ont.sources.get(&b.connection);
                j["connection"] = json!(b.connection);
                j["kind"] = json!(src.map(|s| s.kind.clone()).unwrap_or_else(|| "unknown".into()));
                j["table"] = json!(b.table);
                j["key_column"] = json!(b.key);
                j["columns"] = json!(b.columns);
                j["field_columns"] = json!(field_columns(t, b));
                // who stands behind this binding: an agent's guess at a table is not a fact yet
                if self.ont.graded.has_file {
                    j["trust"] = self.ont.grade_of(crate::trust::Kind::Binding, &t.name).to_json(crate::trust::Kind::Binding);
                }
                if let Some(s) = src {
                    if crate::learn::is_from_user(&s.kind) {
                        // a file a person hands the agent: never here, read with the agent's own tools
                        let headers: Vec<String> = t.properties.keys().map(|p| b.columns.get(p).cloned().unwrap_or_else(|| p.clone())).collect();
                        j["columns"] = json!(headers);
                        if !b.columns.is_empty() {
                            j["column_names"] = json!(b.columns);
                        }
                        j["readable_here"] = json!(false);
                        j["hint"] = json!(crate::learn::hint(&t.name, &b.table));
                        j["recipe"] = agent_recipe(self.ont, t, b);
                    } else if s.kind.eq_ignore_ascii_case("csv") {
                        j["path"] = json!(crate::sources::mask_userinfo(&self.file_path(s, &b.table).display().to_string()));
                        j["readable_here"] = json!(true);
                        j["recipe"] = read_here_recipe(&t.name, false);
                        // a file that is not there, or does not read, says so instead of failing the answer
                        match self.instances(&t.name) {
                            Ok(rows) => j["row_count"] = json!(rows.len()),
                            Err(e) => {
                                j["loaded"] = json!(false);
                                j["hint"] = json!(format!("Its file did not load: {:#}", e));
                            }
                        }
                        #[cfg(feature = "duckdb")]
                        {
                            j["sql"] = json!(format!("select * from {} limit 10", t.name));
                        }
                    } else if duck_kind(&s.kind) {
                        j["config"] = json!(crate::sources::safe_config(s));
                        #[cfg(feature = "duckdb")]
                        match self.db() {
                            Ok(db) => match db.view(&t.name) {
                                Some(v) => {
                                    j["path"] = json!(v.source);
                                    j["readable_here"] = json!(true);
                                    j["row_count"] = json!(db.count(&t.name)?);
                                    j["sql"] = json!(format!("select * from {} limit 10", v.view));
                                    j["hint"] = json!(format!("Readable here through DuckDB ({}): use `query` or `instances`.", s.kind));
                                    j["recipe"] = read_here_recipe(&t.name, false);
                                }
                                None => {
                                    j["readable_here"] = json!(false);
                                    j["hint"] = json!(db.view_error(&t.name).unwrap_or_else(|| "no view".into()));
                                }
                            },
                            Err(e) => {
                                j["readable_here"] = json!(false);
                                j["hint"] = json!(e.to_string());
                            }
                        }
                    } else if s.kind.eq_ignore_ascii_case("mcp") {
                        let server = crate::sources::masked(&s.server).unwrap_or_default();
                        j.as_object_mut().map(|o| o.remove("table"));
                        j["server"] = json!(server);
                        j["tool"] = json!(b.tool);
                        j["params"] = json!(b.params);
                        j["readable_here"] = json!(false);
                        let params = serde_json::to_string(&b.params).unwrap_or_else(|_| "{}".into());
                        j["hint"] = json!(format!("Call tool `{}` on the `{}` MCP server with params {}; that server returns the rows, this ontology says what they mean.", b.tool, server, params));
                        j["recipe"] = agent_recipe(self.ont, t, b);
                    } else if let Some(site) = crate::site::read(s) {
                        // a website (0.3.6, #10): which page to open, signed in as whom, and its notes;
                        // no settings block: the answer says all an agent needs, and Lorefile never opens it
                        let filter = (!b.filter.is_empty()).then(|| filter_words(&b.filter));
                        if let Some(o) = crate::site::where_is_fields(&site, &b.table, filter.as_deref()).as_object() {
                            for (k, v) in o {
                                j[k.as_str()] = v.clone();
                            }
                        }
                        j["hint"] = j["recipe"]["words"].clone();
                        // every other setting, as 0.3.5 gave it (0.3.6 review, M3): a space that said
                        // `kind: website` before keeps `base_url`, `region` and a note written as one text
                        let other = crate::site::other_settings(s);
                        if !other.is_empty() {
                            j["config"] = json!(other);
                        }
                    } else {
                        // the same words the page's "How an agent reads this" shows
                        let recipe = agent_recipe(self.ont, t, b);
                        j["readable_here"] = json!(false);
                        j["config"] = json!(crate::sources::safe_config(s));
                        j["hint"] = recipe["words"].clone();
                        j["recipe"] = recipe;
                    }
                }
            }
            None => {
                j["connection"] = Json::Null;
                j["readable_here"] = json!(!t.instances.is_empty());
                j["row_count"] = json!(t.instances.len());
                if t.instances.is_empty() {
                    j["hint"] = json!("This type has no data binding; it is a concept only.");
                } else {
                    #[cfg(feature = "duckdb")]
                    {
                        j["sql"] = json!(format!("select * from {} limit 10", t.name));
                    }
                    j["recipe"] = read_here_recipe(&t.name, false);
                }
            }
        }
        Ok(j)
    }

    /// Whether a source read here loaded: each table its bindings name (an entity's rows, a sample,
    /// a link's edge rows), its rows, and the ones that did not load and why. A csv file is opened
    /// and counted here, as `instances` reads it; a parquet or duckdb table is the view DuckDB made
    /// for it (what `tables` lists, or why it was skipped). `None` for a source not read here.
    pub fn source_loaded(&self, s: &SourceDef) -> Option<Json> {
        if !crate::sources::readable_kind(&s.kind) {
            return None;
        }
        // table → the entities and links reading it, in file order
        let mut tables: IndexMap<String, Vec<String>> = IndexMap::new();
        for t in self.ont.types.values() {
            for b in [t.source.as_ref(), t.sample.as_ref()].into_iter().flatten().filter(|b| b.connection == s.connection && !b.table.is_empty()) {
                let names = tables.entry(b.table.clone()).or_default();
                if !names.contains(&t.name) {
                    names.push(t.name.clone());
                }
            }
        }
        for r in self.ont.relationships.iter() {
            if let Some(b) = r.source.as_ref().filter(|b| b.connection == s.connection) {
                tables.entry(b.table.clone()).or_default().push(r.qualified());
            }
        }
        let csv = s.kind.eq_ignore_ascii_case("csv");
        // a file's path as the space names it: against the folder as given, or where it really is
        let real_root = std::fs::canonicalize(&self.ont.root).unwrap_or_else(|_| self.ont.root.clone());
        let rel = |p: &std::path::Path| p.strip_prefix(&self.ont.root).or_else(|_| p.strip_prefix(&real_root)).map(|r| r.display().to_string()).unwrap_or_else(|_| p.display().to_string());
        let (mut loaded, mut rows) = (0usize, 0u64);
        let mut missing: Vec<Json> = Vec::new();
        for (table, names) in &tables {
            let got: std::result::Result<u64, String> = if csv {
                match self.readable_file(s, table) {
                    Err(e) => Err(e.to_string()),
                    Ok(path) if !path.exists() => Err(format!("not found: {}", rel(&path))),
                    Ok(path) => csv::ReaderBuilder::new().flexible(true).from_path(&path).map_err(|e| e.to_string()).and_then(|mut r| r.records().try_fold(0u64, |n, x| x.map(|_| n + 1)).map_err(|e| format!("{} does not read as CSV: {}", rel(&path), e))),
                }
            } else {
                self.duck_count(names)
            };
            match got {
                Ok(n) => {
                    loaded += 1;
                    rows += n;
                }
                Err(why) => missing.push(json!({ "table": table, "used_by": names, "why": why })),
            }
        }
        let n = tables.len();
        let row_words = format!("{} {}", grouped(rows), if rows == 1 { "row" } else { "rows" });
        let words = if n == 0 {
            "no table is bound to it yet".to_string()
        } else if missing.is_empty() {
            format!("{} · {}", crate::people::plural(n, "table"), row_words)
        } else if loaded == 0 {
            format!("✗ not found: {} of {}", missing.len(), crate::people::plural(n, "table"))
        } else {
            format!("{} of {} loaded · {} · ✗ {} not found", loaded, crate::people::plural(n, "table"), row_words, missing.len())
        };
        Some(json!({ "tables": loaded, "of": n, "rows": rows, "missing": missing, "words": words }))
    }

    /// The rows of the first of these views DuckDB made, or why none was made.
    #[cfg(feature = "duckdb")]
    fn duck_count(&self, names: &[String]) -> std::result::Result<u64, String> {
        let db = self.db().map_err(|e| e.to_string())?;
        for n in names {
            if db.view(n).is_some() {
                return db.count(n).map_err(|e| e.to_string());
            }
        }
        Err(names.iter().find_map(|n| db.skipped.get(n).cloned()).unwrap_or_else(|| "no view was made for it".into()))
    }

    #[cfg(not(feature = "duckdb"))]
    fn duck_count(&self, _names: &[String]) -> std::result::Result<u64, String> {
        Err("this binary was built without DuckDB".into())
    }

    /// Everything SQL can see: ontology tables plus one view per readable type/relationship.
    #[cfg(feature = "duckdb")]
    pub fn sql_catalog(&self) -> Result<Json> {
        let db = self.db()?;
        // a view over sample rows (format 3) says so, as `instances` does
        let views: Vec<Json> = db
            .views()
            .into_iter()
            .map(|(name, view, source)| {
                let mut v = json!({ "name": name, "view": view, "source": source });
                if let Some(note) = self.sample_note(&name) {
                    v["sample"] = json!(note);
                }
                v
            })
            .collect();
        // each source read here: whether its files loaded (the Sources screen's "4 tables · 1,240 rows")
        let loaded: serde_json::Map<String, Json> = self.ont.sources.values().filter_map(|s| self.source_loaded(s).map(|l| (s.connection.clone(), l))).collect();
        Ok(json!({
            "duckdb": db.version(),
            "fenced": db.fenced,
            "tables": ["nodes", "properties", "edges", "constraints", "actions", "sources", "decisions"],
            "views": views,
            "skipped": db.skipped,
            "not_readable": db.unreadable,
            "sources_loaded": loaded,
            "max_rows": MAX_QUERY_ROWS,
        }))
    }

    #[cfg(not(feature = "duckdb"))]
    pub fn sql_catalog(&self) -> Result<Json> {
        anyhow::bail!("this binary was built without the `duckdb` feature")
    }
}
