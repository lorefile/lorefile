//! A first draft from a warehouse (0.4.22, `specs/2026-12-16-draft-from-warehouse.md`).
//!
//! The person's own AI reads a warehouse's table list with its own login (BigQuery's
//! INFORMATION_SCHEMA, Snowflake's, Postgres's) and hands it over: table and column names, types,
//! comments, keys, declared foreign keys, how often two columns were joined in queries, and its own
//! counts of a join. Never a row, never query text: there is no field for either, and an unknown key is
//! refused by name. Lorefile never connects to the warehouse and holds no login.
//!
//! This module is pure (no I/O). It turns the list into patch ops by fixed rules, the same for every AI:
//! one entity a table (or one for a family of daily tables), one field a column, the keys, one source
//! (or the one already there), and one link a join, each saying how the join is known. A join nobody
//! counted is kept and marked "not checked" with one open question on the link (`decided:` with
//! `status: open` and `source.kind: schema`): no new key in the format. What the space already has is
//! extended, never copied: an entity bound to the table gets the fields it lacks, nothing else changes.

use crate::ontology::{snake, Ontology, Relationship};
use crate::schema::TypeDef;
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};
use std::collections::{HashMap, HashSet};

/// Tables in one call: one save a person can read.
pub const MAX_TABLES: usize = 100;
/// Columns in one table (`learn::MAX_COLUMNS`).
pub const MAX_COLUMNS_TABLE: usize = crate::learn::MAX_COLUMNS;
/// Columns in one call.
pub const MAX_COLUMNS_CALL: usize = 3_000;
/// A comment or a description, in characters; longer is cut, with a note.
pub const MAX_TEXT: usize = 600;
/// A column's `values`: an enum's, never a data sample.
pub const MAX_VALUES: usize = 12;
/// One value, in characters.
pub const MAX_VALUE_LEN: usize = 60;
/// `foreign_keys`, `joins_seen` and `checked`, each.
pub const MAX_PAIRS: usize = 500;
/// How many queries make a join "seen" (`joins_seen`).
pub const SEEN_AT_LEAST: u64 = 3;
/// The decision source kind of a question a draft from a warehouse asks (`stability/decision-source-kinds.txt`).
pub const SOURCE_KIND: &str = "schema";
/// The kinds of source W186 reads as a database whose tables an agent joins.
pub const DATABASES: [&str; 6] = ["bigquery", "snowflake", "postgres", "mysql", "redshift", "databricks"];

// ---------------------------------------------------------------------------
// The input
// ---------------------------------------------------------------------------

/// Where the tables live, as the AI read it: a kind and the names that find it, never a login.
#[derive(Debug, Default, Clone)]
pub struct SourceIn {
    pub kind: String,
    /// The source's name in this space, when the AI knows it (`acme_bigquery`).
    pub connection: Option<String>,
    pub project: Option<String>,
    pub dataset: Option<String>,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub account: Option<String>,
    pub warehouse: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ColumnIn {
    pub name: String,
    pub ty: String,
    pub key: bool,
    /// The warehouse's own words, kept as written.
    pub comment: Option<String>,
    /// The AI's reading, used only where there is no comment.
    pub description: Option<String>,
    pub distinct: Option<u64>,
    /// A few values of a status-like column, an enum's at most (decision 5).
    pub values: Vec<String>,
    /// `REPEATED` (an array) in BigQuery's words.
    pub repeated: bool,
}

#[derive(Debug, Default, Clone)]
pub struct TableIn {
    pub name: String,
    pub comment: Option<String>,
    pub description: Option<String>,
    pub rows: Option<u64>,
    pub view: bool,
    pub columns: Vec<ColumnIn>,
}

/// One declared foreign key: a column (or several) of one table → the other's.
#[derive(Debug, Default, Clone)]
pub struct Pair {
    pub from: Vec<String>,
    pub to: Vec<String>,
}

/// Two columns joined in query history, and how many queries did.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    pub left: String,
    pub right: String,
    pub queries: u64,
}

/// The AI's own count of one join: how many rows, and how many match nothing.
#[derive(Debug, Default, Clone)]
pub struct Checked {
    pub from: String,
    pub to: String,
    pub rows: u64,
    pub unmatched: u64,
}

/// What the person said about one table.
#[derive(Debug, Default, Clone)]
pub struct TableAnswer {
    /// `true`: leave it out; `false`: bring in one left out by its name.
    pub skip: Option<bool>,
    /// The entity it is: an existing one (the same thing), or a new name.
    pub entity: Option<String>,
    /// The columns that name one row, when the warehouse marks none.
    pub key: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Answers {
    pub area: Option<String>,
    pub by: Option<String>,
    pub tables: IndexMap<String, TableAnswer>,
}

#[derive(Debug, Default, Clone)]
pub struct SchemaInput {
    pub source: SourceIn,
    pub tables: Vec<TableIn>,
    pub foreign_keys: Vec<Pair>,
    pub joins_seen: Vec<Seen>,
    pub checked: Vec<Checked>,
    pub answers: Option<Answers>,
    pub reason: Option<String>,
    /// What the save is about, in one line (0.4.36): it heads the save's card on the person's Publish screen.
    pub title: Option<String>,
    /// What parsing cut (a comment past `MAX_TEXT`), said in `notes`.
    pub cut: Vec<String>,
}

/// Keys a call may not hold, whatever they are called: query text and rows (decision 8).
const NEVER: [&str; 12] = ["sql", "query", "queries_text", "query_text", "text", "row", "data", "sample", "samples", "sample_rows", "examples", "records"];

fn obj<'a>(v: &'a Json, at: &str) -> Result<&'a Map<String, Json>, String> {
    v.as_object().ok_or_else(|| format!("{} is an object", at))
}

/// Every key of `o` is one of `allowed`; else the call is refused by the key's name.
fn keys_ok(o: &Map<String, Json>, allowed: &[&str], at: &str) -> Result<(), String> {
    for k in o.keys() {
        if allowed.contains(&k.as_str()) {
            continue;
        }
        let low = k.to_ascii_lowercase();
        if NEVER.contains(&low.as_str()) {
            return Err(format!("{}: `{}` is not taken. learn_schema never takes query text or rows: names, types, comments, keys and counts only", at, k));
        }
        if let Some(why) = crate::sheets::secret_column(&low).filter(|_| !matches!(low.as_str(), "key")) {
            return Err(format!("{}: `{}` {}. Lorefile never takes a login, a password, a token or a key", at, k, why));
        }
        return Err(format!("{}: `{}` is not a key learn_schema takes ({})", at, k, allowed.join(", ")));
    }
    Ok(())
}

/// A text value, trimmed; refused when it looks like a credential.
fn text(v: Option<&Json>, at: &str) -> Result<Option<String>, String> {
    let s = match v {
        None | Some(Json::Null) => return Ok(None),
        Some(Json::String(s)) => s.trim().to_string(),
        Some(Json::Number(n)) => n.to_string(),
        Some(Json::Bool(b)) => b.to_string(),
        Some(_) => return Err(format!("{} is text", at)),
    };
    if let Some(why) = crate::sheets::secret_value(&s) {
        // never said back: only where it was
        return Err(format!("{} {}. Lorefile never takes a login, a password, a token or a key", at, why));
    }
    Ok(if s.is_empty() { None } else { Some(s) })
}

/// The longest table or column name taken (0.4.22 review): names become entity and field names.
pub const MAX_NAME: usize = 200;

/// A table's or a column's name: a text value, at most `MAX_NAME` characters. A plain snake_case name
/// (`asia_pacific_orders`) is a name, never a key that starts the same way (0.4.22 review); anything else is
/// checked as any text is.
fn name_of(v: Option<&Json>, at: &str) -> Result<Option<String>, String> {
    // `ASIA_PACIFIC_ORDERS` too (Snowflake's names are upper case); never one that starts as a key with `_` in it does
    let plain = |s: &str| {
        let low = s.to_ascii_lowercase();
        s.contains('_') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !["sk_live_", "sk_test_", "rk_live_", "rk_test_", "github_pat_"].iter().any(|p| low.starts_with(p))
    };
    let s = match v {
        Some(Json::String(s)) if plain(s.trim()) => Some(s.trim().to_string()),
        _ => text(v, at)?,
    };
    if s.as_ref().is_some_and(|s| s.chars().count() > MAX_NAME) {
        return Err(format!("{} is longer than {} characters", at, MAX_NAME));
    }
    Ok(s)
}

fn count(v: Option<&Json>, at: &str) -> Result<Option<u64>, String> {
    match v {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Number(n)) => n.as_u64().map(Some).ok_or_else(|| format!("{} is a whole number", at)),
        Some(Json::String(s)) => s.trim().replace([',', '_'], "").parse::<u64>().map(Some).map_err(|_| format!("{} is a whole number", at)),
        Some(_) => Err(format!("{} is a whole number", at)),
    }
}

/// A comment or a description cut to `MAX_TEXT`, with a note when it was.
fn capped(s: Option<String>, at: &str, cut: &mut Vec<String>) -> Option<String> {
    let s = s?;
    if s.chars().count() <= MAX_TEXT {
        return Some(s);
    }
    cut.push(format!("{} was longer than {} characters and was cut", at, MAX_TEXT));
    let t: String = s.chars().take(MAX_TEXT - 1).collect();
    Some(format!("{}…", t.trim_end()))
}

/// One column name or a list of them (a join over several columns).
fn names(v: Option<&Json>, at: &str) -> Result<Vec<String>, String> {
    match v {
        Some(Json::String(_)) => Ok(text(v, at)?.into_iter().collect()),
        Some(Json::Array(a)) => {
            let mut out = Vec::new();
            for (i, x) in a.iter().enumerate() {
                if let Some(s) = text(Some(x), &format!("{}[{}]", at, i))? {
                    out.push(s);
                }
            }
            Ok(out)
        }
        _ => Err(format!("{} names a column as `table.column` (or a list of them)", at)),
    }
}

/// Read `learn_schema`'s arguments (or `lorefile import --from-schema file.json`), applying the limits.
/// Over a limit, or with a key it doesn't take, it is refused in words before anything is planned.
pub fn parse(args: &Json) -> Result<SchemaInput, String> {
    let top = obj(args, "the arguments")?;
    keys_ok(top, &["source", "tables", "foreign_keys", "joins_seen", "checked", "answers", "reason", "title"], "the arguments")?;
    let mut input = SchemaInput { cut: Vec::new(), ..Default::default() };
    // the source
    let s = obj(top.get("source").ok_or("send `source`: {kind (bigquery, snowflake, postgres …), project, dataset} — where the tables live, never a login")?, "`source`")?;
    keys_ok(s, &["kind", "connection", "project", "dataset", "database", "schema", "account", "warehouse"], "`source`")?;
    input.source = SourceIn {
        kind: text(s.get("kind"), "`source.kind`")?.map(|k| k.to_ascii_lowercase()).ok_or("`source.kind` says what the warehouse is: bigquery, snowflake, postgres …")?,
        connection: text(s.get("connection"), "`source.connection`")?,
        project: text(s.get("project"), "`source.project`")?,
        dataset: text(s.get("dataset"), "`source.dataset`")?,
        database: text(s.get("database"), "`source.database`")?,
        schema: text(s.get("schema"), "`source.schema`")?,
        account: text(s.get("account"), "`source.account`")?,
        warehouse: text(s.get("warehouse"), "`source.warehouse`")?,
    };
    if let Some(c) = &input.source.connection {
        if !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return Err("`source.connection` is the source's name in this space: letters, digits and underscores".into());
        }
    }
    // the tables
    let tables = top.get("tables").and_then(|t| t.as_array()).ok_or("send `tables`: each {name, comment, rows, columns: [{name, type, key, comment}]}")?;
    if tables.is_empty() {
        return Err("`tables` is empty".into());
    }
    if tables.len() > MAX_TABLES {
        let mut prefixes: IndexMap<String, usize> = IndexMap::new();
        for t in tables {
            if let Some(n) = t.get("name").and_then(|n| n.as_str()) {
                let p = n.split('_').next().unwrap_or(n).to_string();
                *prefixes.entry(p).or_default() += 1;
            }
        }
        let mut ps: Vec<(String, usize)> = prefixes.into_iter().collect();
        ps.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let found = ps.iter().take(8).map(|(p, n)| format!("{}_ ({})", p, n)).collect::<Vec<_>>().join(", ");
        return Err(format!("{} tables in one call; at most {}. Send one dataset, or one name prefix, at a time{}", tables.len(), MAX_TABLES, if found.is_empty() { String::new() } else { format!(": {}", found) }));
    }
    let mut all_columns = 0usize;
    let mut seen_tables: HashSet<String> = HashSet::new();
    for (i, t) in tables.iter().enumerate() {
        let at = format!("table {}", i + 1);
        let o = obj(t, &at)?;
        keys_ok(o, &["name", "comment", "description", "rows", "type", "view", "columns"], &at)?;
        let name = name_of(o.get("name"), &format!("{}'s `name`", at))?.ok_or_else(|| format!("{} has no `name`", at))?;
        let at = format!("table {}", name);
        if !seen_tables.insert(name.to_ascii_lowercase()) {
            return Err(format!("{} is sent twice", at));
        }
        let ty = text(o.get("type"), &format!("{}'s `type`", at))?.unwrap_or_default().to_ascii_uppercase();
        let view = o.get("view").and_then(|v| v.as_bool()).unwrap_or(false) || ty.contains("VIEW");
        let cols = o.get("columns").and_then(|c| c.as_array()).ok_or_else(|| format!("{} needs `columns`: [{{name, type, key, comment}}]", at))?;
        if cols.is_empty() {
            return Err(format!("{} has no columns", at));
        }
        if cols.len() > MAX_COLUMNS_TABLE {
            return Err(format!("{} has {} columns; at most {} in one table", at, cols.len(), MAX_COLUMNS_TABLE));
        }
        all_columns += cols.len();
        if all_columns > MAX_COLUMNS_CALL {
            return Err(format!("more than {} columns in one call; send one dataset, or one name prefix, at a time", MAX_COLUMNS_CALL));
        }
        let mut columns = Vec::new();
        let mut col_names: HashSet<String> = HashSet::new();
        for (j, c) in cols.iter().enumerate() {
            let cat = format!("{}, column {}", at, j + 1);
            let co = obj(c, &cat)?;
            keys_ok(co, &["name", "type", "key", "comment", "description", "distinct", "empty", "values", "mode", "nullable"], &cat)?;
            let cname = name_of(co.get("name"), &format!("{}'s `name`", cat))?.ok_or_else(|| format!("{} has no `name`", cat))?;
            let cat = format!("{}.{}", name, cname);
            if !col_names.insert(cname.to_ascii_lowercase()) {
                return Err(format!("{} is sent twice", cat));
            }
            let mut values = Vec::new();
            match co.get("values") {
                None | Some(Json::Null) => {}
                Some(Json::Array(a)) => {
                    if a.len() > MAX_VALUES {
                        return Err(format!("{}: {} values; at most {}, the values of an enum and never a sample of rows", cat, a.len(), MAX_VALUES));
                    }
                    for v in a {
                        let v = text(Some(v), &format!("{}'s values", cat))?.unwrap_or_default();
                        if v.chars().count() > MAX_VALUE_LEN {
                            return Err(format!("{}: a value is longer than {} characters; values are an enum's, never a sample of rows", cat, MAX_VALUE_LEN));
                        }
                        values.push(v);
                    }
                }
                Some(_) => return Err(format!("{}: `values` is a list", cat)),
            }
            let mode = text(co.get("mode"), &format!("{}'s `mode`", cat))?.unwrap_or_default();
            columns.push(ColumnIn {
                name: cname,
                ty: text(co.get("type"), &format!("{}'s `type`", cat))?.unwrap_or_default(),
                key: co.get("key").and_then(|k| k.as_bool().or_else(|| k.as_str().map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "pri" | "primary")))).unwrap_or(false),
                comment: capped(text(co.get("comment"), &format!("{}'s `comment`", cat))?, &format!("{}'s comment", cat), &mut input.cut),
                description: capped(text(co.get("description"), &format!("{}'s `description`", cat))?, &format!("{}'s description", cat), &mut input.cut),
                distinct: count(co.get("distinct"), &format!("{}'s `distinct`", cat))?,
                values,
                repeated: mode.eq_ignore_ascii_case("repeated"),
            });
        }
        input.tables.push(TableIn {
            comment: capped(text(o.get("comment"), &format!("{}'s `comment`", at))?, &format!("{}'s comment", at), &mut input.cut),
            description: capped(text(o.get("description"), &format!("{}'s `description`", at))?, &format!("{}'s description", at), &mut input.cut),
            rows: count(o.get("rows"), &format!("{}'s `rows`", at))?,
            view,
            columns,
            name,
        });
    }
    // the joins
    let list = |k: &str| -> Result<Vec<Json>, String> {
        match top.get(k) {
            None | Some(Json::Null) => Ok(Vec::new()),
            Some(Json::Array(a)) if a.len() > MAX_PAIRS => Err(format!("`{}`: {} entries; at most {}", k, a.len(), MAX_PAIRS)),
            Some(Json::Array(a)) => Ok(a.clone()),
            Some(_) => Err(format!("`{}` is a list", k)),
        }
    };
    for (i, f) in list("foreign_keys")?.iter().enumerate() {
        let at = format!("foreign_keys[{}]", i);
        let o = obj(f, &at)?;
        keys_ok(o, &["from", "to", "name"], &at)?;
        let (from, to) = (names(o.get("from"), &format!("{}.from", at))?, names(o.get("to"), &format!("{}.to", at))?);
        if from.is_empty() || from.len() != to.len() {
            return Err(format!("{}: `from` and `to` name as many columns each, as `table.column`", at));
        }
        input.foreign_keys.push(Pair { from, to });
    }
    for (i, f) in list("joins_seen")?.iter().enumerate() {
        let at = format!("joins_seen[{}]", i);
        let o = obj(f, &at)?;
        keys_ok(o, &["left", "right", "queries"], &at)?;
        input.joins_seen.push(Seen {
            left: text(o.get("left"), &format!("{}.left", at))?.ok_or_else(|| format!("{} needs `left`: `table.column`", at))?,
            right: text(o.get("right"), &format!("{}.right", at))?.ok_or_else(|| format!("{} needs `right`: `table.column`", at))?,
            queries: count(o.get("queries"), &format!("{}.queries", at))?.unwrap_or(0),
        });
    }
    for (i, f) in list("checked")?.iter().enumerate() {
        let at = format!("checked[{}]", i);
        let o = obj(f, &at)?;
        keys_ok(o, &["from", "to", "rows", "unmatched"], &at)?;
        let rows = count(o.get("rows"), &format!("{}.rows", at))?.ok_or_else(|| format!("{} needs `rows`: how many rows you counted", at))?;
        let unmatched = count(o.get("unmatched"), &format!("{}.unmatched", at))?.ok_or_else(|| format!("{} needs `unmatched`: how many of them match nothing", at))?;
        if unmatched > rows {
            return Err(format!("{}: more rows match nothing ({}) than were counted ({})", at, unmatched, rows));
        }
        input.checked.push(Checked {
            from: text(o.get("from"), &format!("{}.from", at))?.ok_or_else(|| format!("{} needs `from`: `table.column`", at))?,
            to: text(o.get("to"), &format!("{}.to", at))?.ok_or_else(|| format!("{} needs `to`: `table.column`", at))?,
            rows,
            unmatched,
        });
    }
    // the answers
    if let Some(a) = top.get("answers").filter(|a| !a.is_null()) {
        let o = obj(a, "`answers`")?;
        keys_ok(o, &["area", "by", "tables"], "`answers`")?;
        let mut ans = Answers { area: text(o.get("area"), "`answers.area`")?, by: text(o.get("by"), "`answers.by`")?, ..Default::default() };
        if let Some(t) = o.get("tables").filter(|t| !t.is_null()) {
            for (name, v) in obj(t, "`answers.tables`")? {
                let at = format!("answers.tables.{}", name);
                let to = obj(v, &at)?;
                keys_ok(to, &["skip", "entity", "key"], &at)?;
                let key = match to.get("key") {
                    None | Some(Json::Null) => Vec::new(),
                    v => names(v, &format!("{}.key", at))?,
                };
                ans.tables.insert(name.trim().to_string(), TableAnswer { skip: to.get("skip").and_then(|s| s.as_bool()), entity: text(to.get("entity"), &format!("{}.entity", at))?, key });
            }
        }
        input.answers = Some(ans);
    }
    input.reason = text(top.get("reason"), "`reason`")?;
    input.title = text(top.get("title"), "`title`")?;
    Ok(input)
}

// ---------------------------------------------------------------------------
// Names and words
// ---------------------------------------------------------------------------

/// The kind as a person says it: `bigquery` → BigQuery.
pub fn kind_words(kind: &str) -> String {
    match kind.to_ascii_lowercase().as_str() {
        "bigquery" => "BigQuery".into(),
        "snowflake" => "Snowflake".into(),
        "postgres" | "postgresql" => "Postgres".into(),
        "mysql" => "MySQL".into(),
        "redshift" => "Redshift".into(),
        "databricks" => "Databricks".into(),
        "duckdb" => "DuckDB".into(),
        "sqlserver" | "mssql" => "SQL Server".into(),
        other => {
            let mut c = other.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "the warehouse".into())
        }
    }
}

/// `acme-data.acme_ads`: where the tables live, in the warehouse's own names.
pub fn where_words(s: &SourceIn) -> String {
    let parts: Vec<&str> = [&s.project, &s.database, &s.dataset, &s.schema].iter().filter_map(|p| p.as_deref()).collect();
    if parts.is_empty() {
        s.connection.clone().unwrap_or_else(|| kind_words(&s.kind))
    } else {
        parts.join(".")
    }
}

/// `acme_ads.ads` and `ads` are the same table here: the last part of a dotted name.
fn last(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name).trim().trim_matches('`').trim_matches('"')
}

/// `ads.campaign_id` → (`ads`, `campaign_id`): the column is after the last dot.
fn split_col(q: &str) -> Option<(String, String)> {
    let (t, c) = q.trim().rsplit_once('.')?;
    Some((last(t).to_ascii_lowercase(), c.trim().trim_matches('`').to_string()))
}

/// Names left out of a draft unless the person brings them in: copies, backups, scratch tables.
fn looks_left_out(table: &str) -> Option<&'static str> {
    let low = last(table).to_ascii_lowercase();
    if low.starts_with("tmp_") || low.starts_with("temp_") || low.starts_with("_") {
        Some("looks like a scratch table")
    } else if low.ends_with("_bak") || low.ends_with("_backup") || low.contains("_backup_") || low.contains("_bak_") {
        Some("looks like a backup")
    } else if low.ends_with("_old") {
        Some("looks like an old copy")
    } else if low.ends_with("_test") || low.starts_with("test_") {
        Some("looks like a test table")
    } else if low.ends_with("_staging") || low.starts_with("stg_") {
        Some("looks like a staging table")
    } else {
        None
    }
}

/// A table's entity name, as `sheets::entity_name` makes it (`ad_groups` → `AdGroup`), and a short plural too
/// (`ads` → `Ad`), which the sheets importer keeps as it is.
fn entity_of(stem: &str) -> String {
    let n = crate::sheets::entity_name(stem).0;
    let low = last(stem).to_ascii_lowercase();
    if low.len() == 3 && low.ends_with('s') && !low.ends_with("ss") && !low.ends_with("us") && !low.ends_with("is") && n.ends_with('s') && n.len() > 1 {
        n[..n.len() - 1].to_string()
    } else {
        n
    }
}

/// `events_20261201` → `events`: a daily table's family name.
fn daily_base(table: &str) -> Option<String> {
    let t = last(table);
    let (base, date) = t.rsplit_once('_')?;
    (date.len() == 8 && date.chars().all(|c| c.is_ascii_digit()) && !base.is_empty() && (date.starts_with("19") || date.starts_with("20"))).then(|| base.to_string())
}

/// A column's type as a field type, and whether it was a guess.
fn field_type(c: &ColumnIn) -> (&'static str, bool) {
    let up = c.ty.trim().to_ascii_uppercase();
    if c.repeated || up.starts_with("STRUCT") || up.starts_with("ARRAY") || up.starts_with("RECORD") || up.starts_with("MAP") {
        return ("json", false);
    }
    if up.is_empty() {
        return ("string", true);
    }
    let (t, guessed) = crate::sheets::sql_type(&c.ty);
    if up == "TIME" || up == "BYTES" || up == "GEOGRAPHY" || up == "INTERVAL" {
        return ("string", false);
    }
    (t, guessed)
}

static EMAIL_LIKE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"[^\s@]+@[^\s@]+\.[^\s@]+").unwrap());
static NUMBER_LIKE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[+-]?[0-9][0-9.,_ ]*$").unwrap());
static DATE_LIKE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\d{1,4}[-/.]\d{1,2}[-/.]\d{1,4}").unwrap());

/// Decision 5: a column's few values are kept as an enum's only when there are at most 12, each 60
/// characters at most, the column's `distinct` is the number sent, and none looks like an email, a
/// number, a date or a secret. Otherwise `None`, and the values are dropped.
fn enum_values(c: &ColumnIn) -> Option<Vec<String>> {
    // a column named like personal data keeps no values, whatever they look like (0.4.22 review)
    if c.values.is_empty() || c.values.len() > MAX_VALUES || c.distinct != Some(c.values.len() as u64) || personal_by_name(&c.name) {
        return None;
    }
    let ok = c.values.iter().all(|v| {
        !v.is_empty() && v.chars().count() <= MAX_VALUE_LEN && !EMAIL_LIKE.is_match(v) && !NUMBER_LIKE.is_match(v) && !DATE_LIKE.is_match(v) && crate::sheets::secret_value(v).is_none()
    });
    let mut seen = HashSet::new();
    (ok && c.values.iter().all(|v| seen.insert(v.clone()))).then(|| c.values.clone())
}

/// Decision 6: a column named like personal data (`email`, `phone`, `birth`, `ssn`, `address`, `ip`),
/// marked `sensitivity: personal` and said as a guess.
fn personal_by_name(field: &str) -> bool {
    snake(field).split(['_', ' ', '-']).any(|w| {
        let w = w.to_ascii_lowercase();
        w.starts_with("email") || w.starts_with("phone") || w.starts_with("birth") || w == "dob" || w == "ssn" || w.starts_with("address") || w == "ip"
    })
}

// ---------------------------------------------------------------------------
// The draft
// ---------------------------------------------------------------------------

/// How a table meets what the space has.
#[derive(Debug, Clone, PartialEq)]
enum Meets {
    /// No entity here: a new one.
    New,
    /// An entity bound to this table: it is that entity.
    Bound(String),
    /// An entity of the same name with no binding: the same thing unless the person says not.
    SameName(String),
    /// An entity of that name reads its rows from somewhere else: no binding is added.
    Elsewhere(String),
}

#[derive(Debug, Clone)]
struct FieldDraft {
    column: String,
    name: String,
    kind: &'static str,
    values: Option<Vec<String>>,
    description: Option<String>,
    /// The words are the AI's, not the warehouse's.
    ai_words: bool,
    personal: bool,
    /// Already on the entity (an extended one): not added.
    there: bool,
}

#[derive(Debug, Clone)]
struct TableDraft {
    /// The binding's table: the name, or `events_*` for a family of daily tables.
    table: String,
    /// Every table it stands for, as sent.
    tables: Vec<String>,
    entity: String,
    meets: Meets,
    fields: Vec<FieldDraft>,
    /// The fields that name one row.
    key: Vec<String>,
    description: Option<String>,
    ai_description: bool,
    /// How many rows the warehouse said it has, when it said.
    rows: Option<u64>,
}

impl TableDraft {
    fn is_new(&self) -> bool {
        self.meets == Meets::New
    }
    fn field_for(&self, column: &str) -> Option<&FieldDraft> {
        self.fields.iter().find(|f| f.column.eq_ignore_ascii_case(column))
    }
    /// The table's single key column, when it has one.
    fn single_key_column(&self) -> Option<&FieldDraft> {
        match self.key.as_slice() {
            [k] => self.fields.iter().find(|f| &f.name == k),
            _ => None,
        }
    }
}

/// How a join is known (Part 3).
#[derive(Debug, Clone, PartialEq)]
pub enum How {
    Declared,
    Counted { rows: u64, unmatched: u64 },
    Seen { queries: u64 },
    Guessed { why: String },
}

impl How {
    fn rank(&self) -> u8 {
        match self {
            How::Declared => 0,
            How::Counted { .. } => 1,
            How::Seen { .. } => 2,
            How::Guessed { .. } => 3,
        }
    }
    /// The join still needs a person: counted with rows that match nothing, seen, or guessed.
    pub fn not_checked(&self) -> bool {
        match self {
            How::Declared => false,
            How::Counted { unmatched, .. } => *unmatched > 0,
            _ => true,
        }
    }
    /// The answer's word for it.
    pub fn word(&self) -> &'static str {
        match self {
            How::Declared => "declared",
            How::Counted { unmatched: 0, .. } => "counted",
            How::Counted { .. } => "counted, some rows match nothing",
            How::Seen { .. } => "seen in queries",
            How::Guessed { .. } => "guessed",
        }
    }
}

#[derive(Debug, Clone)]
struct Join {
    from: usize,
    from_cols: Vec<String>,
    to: usize,
    to_cols: Vec<String>,
    how: How,
    /// Counts for a declared join, said beside it.
    counted: Option<(u64, u64)>,
}

/// Who the draft is for and who drafts it: the person the AI acts for (My branch), the AI's name, today.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    pub person: Option<String>,
    /// The AI's name, as History tells agents apart: "ChatGPT".
    pub agent: Option<String>,
    pub today: String,
}

/// One join in the answer.
#[derive(Debug, Clone)]
pub struct JoinOut {
    pub link: String,
    pub from: String,
    pub to: String,
    pub via: Option<String>,
    pub how: How,
    pub words: String,
    /// The columns, `ads.campaign_id → campaigns.campaign_id`.
    pub columns: String,
    /// A link already joins these two: nothing added.
    pub there: bool,
}

/// What `learn_schema` would make, or saves.
#[derive(Debug, Clone, Default)]
pub struct Drafted {
    pub ops: Vec<Json>,
    pub would_make: Json,
    pub joins: Vec<JoinOut>,
    pub left_out: Vec<String>,
    pub questions: Vec<Json>,
    pub count_first: Vec<Json>,
    pub notes: Vec<String>,
    /// "Look at these first" on the review.
    pub look_first: Vec<String>,
    /// One line for the save: "draft from BigQuery acme-data.acme_ads: …".
    pub line: String,
    /// Things the space already had, left alone.
    pub left_alone: usize,
    /// Open questions it adds (the joins not checked).
    pub open: usize,
    pub new_entities: usize,
    pub extended: usize,
    pub fields_added: usize,
}

/// The source in this space for these tables: one of the same kind and place (or name), else `None`.
fn matching_source<'o>(ont: &'o Ontology, s: &SourceIn) -> Option<&'o crate::schema::SourceDef> {
    if let Some(c) = &s.connection {
        if let Some(src) = ont.sources.get(c) {
            return Some(src);
        }
    }
    let same = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        (None, None) => true,
        _ => false,
    };
    // a value written as an environment variable (`${GCP_PROJECT}`) says nothing about which one it is
    let place = |src: &crate::schema::SourceDef, k: &str| src.config.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty() && !v.starts_with("${")).map(str::to_string);
    ont.sources.values().find(|src| {
        src.kind.eq_ignore_ascii_case(&s.kind)
            && (s.dataset.is_some() || s.database.is_some() || s.schema.is_some())
            && same(&place(src, "dataset"), &s.dataset)
            && same(&place(src, "database"), &s.database)
            && (s.project.is_none() || place(src, "project").is_none() || same(&place(src, "project"), &s.project))
            && (s.schema.is_none() || same(&place(src, "schema"), &s.schema))
    })
}

/// A new source's name: the one sent, else the dataset's (or schema's, database's), with the kind
/// added when that name is taken.
fn new_connection(ont: &Ontology, s: &SourceIn) -> String {
    if let Some(c) = &s.connection {
        return c.clone();
    }
    let stem = s.dataset.as_deref().or(s.schema.as_deref()).or(s.database.as_deref()).or(s.project.as_deref()).unwrap_or(&s.kind);
    let mut name: String = snake(stem).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    name = name.trim_matches('_').to_string();
    if name.is_empty() || name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        name = format!("{}_{}", s.kind, name).trim_matches('_').to_string();
    }
    if ont.sources.contains_key(&name) {
        name = format!("{}_{}", name, s.kind);
    }
    let base = name.clone();
    let mut n = 2;
    while ont.sources.contains_key(&name) {
        name = format!("{}_{}", base, n);
        n += 1;
    }
    name
}

/// The entity bound to `table` of `connection`, if any.
fn bound_to<'o>(ont: &'o Ontology, connection: &str, table: &str) -> Option<&'o TypeDef> {
    ont.types.values().find(|t| t.retired.is_none() && t.source.as_ref().is_some_and(|b| b.connection == connection && last(&b.table).eq_ignore_ascii_case(last(table))))
}

/// The field an existing entity has for a column: by its binding's `columns`, else by name.
fn existing_field(t: &TypeDef, column: &str) -> Option<String> {
    if let Some(b) = &t.source {
        if let Some((f, _)) = b.columns.iter().find(|(_, c)| c.eq_ignore_ascii_case(column)) {
            return Some(f.clone());
        }
    }
    let norm = crate::learn::normalize_header(column);
    t.properties.keys().find(|k| k.eq_ignore_ascii_case(column) || crate::learn::normalize_header(k) == norm).cloned()
}

/// The link name a new link gets on `from`: the entity it points at (`campaign`), else the column's
/// stem, never one the entity has.
fn link_name(ont: &Ontology, taken: &HashSet<String>, from: &str, to: &str, column: Option<&str>) -> String {
    let has = |n: &str| taken.contains(&format!("{}.{}", from, n)) || ont.relationships.iter().any(|r| r.from == from && r.name == n);
    let first = snake(to);
    if !has(&first) {
        return first;
    }
    if let Some(c) = column {
        let stem = c.strip_suffix("_id").or_else(|| c.strip_suffix("_key")).unwrap_or(c);
        let s = snake(stem).to_ascii_lowercase();
        if !s.is_empty() && s != first && !has(&s) && crate::learn::field_names(std::slice::from_ref(&s), &mut Vec::new())[0] == s {
            return s;
        }
    }
    let mut n = 2;
    while has(&format!("{}_{}", first, n)) {
        n += 1;
    }
    format!("{}_{}", first, n)
}

/// The space's own link between `a` and `b` (either way) that the new one would say twice (W180's
/// rule, applied before the save): the same field, or either without one.
fn link_there<'o>(ont: &'o Ontology, a: &str, b: &str, via: Option<&str>) -> Option<&'o Relationship> {
    ont.relationships.iter().find(|r| {
        r.retired.is_none() && r.source.is_none() && ((r.from == a && r.to == b) || (r.from == b && r.to == a)) && (via.is_none() || r.via.is_none() || r.via.as_deref() == via)
    })
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// 48210 → 48,210.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A table's rows, said as a person says them: "ad_stats_daily rows".
fn a_or_an(word: &str) -> &'static str {
    if word.chars().next().is_some_and(|c| "aeiouAEIOU".contains(c)) { "an" } else { "a" }
}

/// Plan the draft. `saving`: the person has answered (`answers` sent), so who is asked must be known.
pub fn plan(ont: &Ontology, input: &SchemaInput, ctx: &Ctx) -> Result<Drafted, String> {
    let empty = Answers::default();
    let answers = input.answers.as_ref().unwrap_or(&empty);
    let saving = input.answers.is_some();
    let kind = kind_words(&input.source.kind);
    let place = where_words(&input.source);
    let mut notes: Vec<String> = input.cut.clone();
    let mut questions: Vec<Json> = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    let mut look_first: Vec<String> = Vec::new();
    let mut left_alone = 0usize;
    let answer_for = |t: &str| answers.tables.iter().find(|(k, _)| last(k).eq_ignore_ascii_case(last(t))).map(|(_, a)| a);

    // --- the source (Part 4)
    let existing_source = matching_source(ont, &input.source);
    let connection = match existing_source {
        Some(src) => {
            left_alone += 1;
            if src.status.as_deref().is_some_and(|s| s.trim().eq_ignore_ascii_case("proposed")) {
                notes.push(format!("{} is marked proposed, and your AI has just read it. Ask {} whether it is live (propose_patch `set_source_info {{connection: {}, status: live}}`); its status is not changed here.", src.connection, ctx.person.as_deref().or(answers.by.as_deref()).unwrap_or("the user"), src.connection));
            }
            if !src.kind.eq_ignore_ascii_case(&input.source.kind) {
                return Err(format!("the source {} is `kind: {}`, not {}: name another `source.connection`, or leave it out", src.connection, src.kind, input.source.kind));
            }
            src.connection.clone()
        }
        None => new_connection(ont, &input.source),
    };

    // --- which tables are in, and the families of daily tables
    let mut kept: Vec<&TableIn> = Vec::new();
    for t in &input.tables {
        let a = answer_for(&t.name);
        match (a.and_then(|a| a.skip), looks_left_out(&t.name)) {
            (Some(true), _) => left_out.push(format!("{} (you said to leave it out)", t.name)),
            (None, Some(why)) => {
                left_out.push(format!("{} ({}: say if you want it, with `answers.tables.{}.skip: false`)", t.name, why, last(&t.name)));
                questions.push(json!({ "id": format!("tables.{}.skip", last(&t.name)), "ask": format!("{} is left out: it {}. Right?", t.name, why), "default": "yes, leave it out" }));
            }
            _ => kept.push(t),
        }
    }
    let shape = |t: &TableIn| -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = t.columns.iter().map(|c| (c.name.to_ascii_lowercase(), c.ty.to_ascii_uppercase())).collect();
        v.sort();
        v
    };
    // name → (base, members), in the order the first member came
    let mut families: IndexMap<String, Vec<usize>> = IndexMap::new();
    for (i, t) in kept.iter().enumerate() {
        if let Some(base) = daily_base(&t.name) {
            families.entry(base.to_ascii_lowercase()).or_default().push(i);
        }
    }
    let mut family_of: HashMap<usize, String> = HashMap::new();
    for (base, members) in &families {
        if members.len() < 2 {
            continue;
        }
        let first = shape(kept[members[0]]);
        if members.iter().all(|m| shape(kept[*m]) == first) {
            for m in members {
                family_of.insert(*m, base.clone());
            }
        } else {
            notes.push(format!("the daily tables {}_* don't all have the same columns, so each is its own entity: left for a person", base));
        }
    }

    // --- one draft per table (or family)
    let mut drafts: Vec<TableDraft> = Vec::new();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    let mut names_taken: HashSet<String> = HashSet::new();
    let mut done_families: HashMap<String, usize> = HashMap::new();
    for (i, t) in kept.iter().enumerate() {
        if let Some(base) = family_of.get(&i) {
            if let Some(&d) = done_families.get(base) {
                drafts[d].tables.push(t.name.clone());
                index_of.insert(last(&t.name).to_ascii_lowercase(), d);
                continue;
            }
        }
        let (table, stem) = match family_of.get(&i) {
            Some(_) => {
                let orig = &t.name[..t.name.len() - 9];
                (format!("{}_*", last(orig)), last(orig).to_string())
            }
            None => (last(&t.name).to_string(), last(&t.name).to_string()),
        };
        let a = answer_for(&t.name).or_else(|| family_of.get(&i).and_then(|_| answer_for(&table)));
        // the entity's name: the person's, else the table's in the singular
        let drafted = entity_of(&stem);
        let wanted = a.and_then(|a| a.entity.clone()).unwrap_or_else(|| drafted.clone());
        let named_by_person = a.and_then(|a| a.entity.as_ref()).is_some();
        let meets = if let Some(b) = bound_to(ont, &connection, &table) {
            Meets::Bound(b.name.clone())
        } else {
            match ont.type_(&wanted).filter(|e| e.retired.is_none()) {
                Some(e) if e.source.is_none() => Meets::SameName(e.name.clone()),
                Some(e) => Meets::Elsewhere(e.name.clone()),
                None => Meets::New,
            }
        };
        let mut entity = match &meets {
            Meets::New => wanted.clone(),
            Meets::Bound(n) | Meets::SameName(n) | Meets::Elsewhere(n) => n.clone(),
        };
        if meets == Meets::New {
            if !crate::patch::plain_entity_name(&entity) {
                return Err(format!("`{}` can't be an entity's name: say another with answers.tables.{}.entity", entity, last(&t.name)));
            }
            // two tables of this call that read as one name: the second keeps its plural
            if names_taken.contains(&entity.to_ascii_lowercase()) {
                let alt = crate::sheets::entity_name(&format!("{}_table", stem)).0.trim_end_matches("Table").to_string();
                let mut alt = if alt.is_empty() || names_taken.contains(&alt.to_ascii_lowercase()) || ont.type_(&alt).is_some() { format!("{}{}", entity, drafts.len() + 1) } else { alt };
                if alt == entity {
                    alt = format!("{}{}", entity, drafts.len() + 1);
                }
                notes.push(format!("two tables read as {}; {} is {}: say another name with answers.tables.{}.entity", entity, t.name, alt, last(&t.name)));
                entity = alt;
            }
        }
        names_taken.insert(entity.to_ascii_lowercase());
        let existing = match &meets {
            Meets::New => None,
            Meets::Bound(n) | Meets::SameName(n) | Meets::Elsewhere(n) => ont.type_(n),
        };
        match &meets {
            Meets::SameName(n) if !named_by_person => {
                questions.push(json!({ "id": format!("tables.{}.entity", last(&t.name)), "ask": format!("{} looks like {}, already here. The same thing?", table, n), "default": format!("yes: {}'s fields are added and it is bound to {}", n, table), "if_not": format!("answers.tables.{}.entity: another name for a new entity", last(&t.name)) }));
            }
            Meets::Elsewhere(n) => {
                let b = existing.and_then(|e| e.source.as_ref()).map(|b| format!("{}.{}", b.connection, b.table)).unwrap_or_default();
                notes.push(format!("{} reads {}. If {}.{} is a copy, say so (`copies:`); no binding was added and its fields are left as they are", n, b, place, table));
            }
            _ => {}
        }
        // the fields
        let headers: Vec<String> = t.columns.iter().map(|c| c.name.clone()).collect();
        let fnames = crate::learn::field_names(&headers, &mut notes);
        let mut fields = Vec::new();
        for (c, name) in t.columns.iter().zip(fnames) {
            let (mut kind, guessed) = field_type(c);
            if guessed && !c.ty.trim().is_empty() {
                notes.push(format!("{}.{} is `{}` in {}: read as text", t.name, c.name, c.ty, kind));
            }
            if kind == "json" {
                notes.push(format!("{}.{} holds nested values: one json field; its inner fields are not drafted", t.name, c.name));
            }
            let values = if kind == "string" { enum_values(c) } else { None };
            if values.is_some() {
                kind = "enum";
            }
            let (description, ai_words) = match (&c.comment, &c.description) {
                (Some(cm), _) => (Some(cm.clone()), false),
                (None, Some(d)) => (Some(d.clone()), true),
                _ => (None, false),
            };
            let personal = personal_by_name(&c.name);
            let (name, there) = match existing.filter(|_| !matches!(meets, Meets::Elsewhere(_))).and_then(|e| existing_field(e, &c.name)) {
                Some(f) => (f, true),
                None => (name, false),
            };
            fields.push(FieldDraft { column: c.name.clone(), name, kind, values, description, ai_words, personal, there });
        }
        // the key: the warehouse's, else the person's
        let mut key: Vec<String> = t.columns.iter().zip(fields.iter()).filter(|(c, _)| c.key).map(|(_, f)| f.name.clone()).collect();
        if let Some(a) = a.filter(|a| !a.key.is_empty()) {
            key = Vec::new();
            for k in &a.key {
                let f = fields.iter().find(|f| f.column.eq_ignore_ascii_case(k) || f.name.eq_ignore_ascii_case(k)).ok_or_else(|| format!("answers.tables.{}.key: {} has no column `{}`", last(&t.name), t.name, k))?;
                key.push(f.name.clone());
            }
        }
        if key.is_empty() && matches!(meets, Meets::New) {
            questions.push(json!({ "id": format!("tables.{}.key", last(&t.name)), "ask": format!("Which column names one row of {}?", table), "if_known": format!("answers.tables.{}.key: [the column, or the columns together]", last(&t.name)) }));
        }
        let (description, ai_description) = match (&t.comment, &t.description) {
            (Some(c), _) => (Some(c.clone()), false),
            (None, Some(d)) => (Some(d.clone()), true),
            _ => (None, false),
        };
        if t.view {
            notes.push(format!("{} is a view", t.name));
        }
        if let Some(base) = family_of.get(&i) {
            let n = family_of.values().filter(|b| *b == base).count();
            notes.push(format!("{} daily tables read as one: {} is bound to {}", n, entity, table));
            done_families.insert(base.clone(), drafts.len());
        }
        index_of.insert(last(&t.name).to_ascii_lowercase(), drafts.len());
        if table.ends_with("_*") {
            index_of.insert(table.to_ascii_lowercase(), drafts.len());
        }
        drafts.push(TableDraft { table, tables: vec![t.name.clone()], entity, meets, fields, key, description, ai_description, rows: t.rows });
    }

    // twins: two tables with the same columns
    for i in 0..drafts.len() {
        for j in i + 1..drafts.len() {
            let (a, b) = (&drafts[i], &drafts[j]);
            if a.fields.len() >= 3 && a.fields.len() == b.fields.len() {
                let mut x: Vec<String> = a.fields.iter().map(|f| f.column.to_ascii_lowercase()).collect();
                let mut y: Vec<String> = b.fields.iter().map(|f| f.column.to_ascii_lowercase()).collect();
                x.sort();
                y.sort();
                if x == y {
                    questions.push(json!({ "id": format!("twins.{}.{}", a.table, b.table), "ask": format!("{} and {} have the same columns: one thing or two?", a.table, b.table), "default": "two entities, as drafted" }));
                }
            }
        }
    }

    // --- the joins (Part 3)
    let col_of = |q: &str| -> Option<(usize, String)> {
        let (t, c) = split_col(q)?;
        let i = *index_of.get(&t).or_else(|| daily_base(&t).and_then(|b| index_of.get(&format!("{}_*", b))))?;
        let f = drafts[i].field_for(&c)?;
        Some((i, f.column.clone()))
    };
    let mut joins: Vec<Join> = Vec::new();
    let mut ignored: Vec<String> = Vec::new();
    for fk in &input.foreign_keys {
        let from: Option<Vec<(usize, String)>> = fk.from.iter().map(|q| col_of(q)).collect();
        let to: Option<Vec<(usize, String)>> = fk.to.iter().map(|q| col_of(q)).collect();
        match (from, to) {
            (Some(f), Some(t)) if f.iter().all(|x| x.0 == f[0].0) && t.iter().all(|x| x.0 == t[0].0) => {
                joins.push(Join { from: f[0].0, from_cols: f.into_iter().map(|x| x.1).collect(), to: t[0].0, to_cols: t.into_iter().map(|x| x.1).collect(), how: How::Declared, counted: None });
            }
            _ => ignored.push(format!("{} → {}", fk.from.join(", "), fk.to.join(", "))),
        }
    }
    for c in &input.checked {
        let (Some((fi, fc)), Some((ti, tc))) = (col_of(&c.from), col_of(&c.to)) else {
            ignored.push(format!("{} → {}", c.from, c.to));
            continue;
        };
        if let Some(j) = joins.iter_mut().find(|j| j.from == fi && j.from_cols == [fc.clone()] && j.to == ti) {
            j.counted = Some((c.rows, c.unmatched));
            continue;
        }
        if c.rows == 0 {
            notes.push(format!("{} → {} was counted with no rows, which says nothing: count it again on a table with rows", c.from, c.to));
            continue;
        }
        joins.push(Join { from: fi, from_cols: vec![fc], to: ti, to_cols: vec![tc], how: How::Counted { rows: c.rows, unmatched: c.unmatched }, counted: None });
    }
    for s in &input.joins_seen {
        let (Some(l), Some(r)) = (col_of(&s.left), col_of(&s.right)) else {
            ignored.push(format!("{} ↔ {}", s.left, s.right));
            continue;
        };
        if s.queries < SEEN_AT_LEAST || l.0 == r.0 {
            continue;
        }
        // the side that is its table's key is the end the link points at
        let is_key = |(i, c): &(usize, String)| drafts[*i].single_key_column().is_some_and(|k| k.column.eq_ignore_ascii_case(c));
        let (from, to) = match (is_key(&l), is_key(&r)) {
            (false, true) => (l, r),
            (true, false) => (r, l),
            _ => continue,
        };
        if joins.iter().any(|j| j.from == from.0 && j.from_cols == [from.1.clone()]) {
            continue;
        }
        joins.push(Join { from: from.0, from_cols: vec![from.1], to: to.0, to_cols: vec![to.1], how: How::Seen { queries: s.queries }, counted: None });
    }
    // guessed from names: a column that is not its table's own key, with the name and type of exactly one
    // other table's single key; or `<thing>_id` where exactly one table is that thing and its key is `id`
    for (i, d) in drafts.iter().enumerate() {
        for f in &d.fields {
            if d.key.len() == 1 && d.key[0] == f.name {
                continue;
            }
            if joins.iter().any(|j| j.from == i && j.from_cols.iter().any(|c| c.eq_ignore_ascii_case(&f.column))) {
                continue;
            }
            let mut cands: Vec<(usize, String, String)> = Vec::new();
            for (k, o) in drafts.iter().enumerate() {
                if k == i {
                    continue;
                }
                let Some(key) = o.single_key_column() else { continue };
                if key.column.eq_ignore_ascii_case(&f.column) && key.kind == f.kind {
                    cands.push((k, key.column.clone(), format!("the column has the same name and type as {}'s key", o.entity)));
                } else if key.column.eq_ignore_ascii_case("id") && key.kind == f.kind {
                    let low = f.column.to_ascii_lowercase();
                    if let Some(thing) = low.strip_suffix("_id") {
                        let thing_entity = entity_of(thing);
                        if thing_entity.eq_ignore_ascii_case(&o.entity) || thing.eq_ignore_ascii_case(last(&o.table)) {
                            cands.push((k, key.column.clone(), format!("{} names {} and {}'s key is `id`", f.column, o.entity, o.entity)));
                        }
                    }
                }
            }
            match cands.len() {
                0 => {}
                1 => {
                    let (k, c, why) = cands.remove(0);
                    joins.push(Join { from: i, from_cols: vec![f.column.clone()], to: k, to_cols: vec![c], how: How::Guessed { why }, counted: None });
                }
                _ => notes.push(format!("{}.{} could join {}: left for a person", d.table, f.column, cands.iter().map(|(k, _, _)| drafts[*k].entity.clone()).collect::<Vec<_>>().join(" or "))),
            }
        }
    }
    if !ignored.is_empty() {
        notes.push(format!("{} name{} a table or a column not in this call (or left out), so {} not drafted: {}", plural(ignored.len(), "join", "joins"), if ignored.len() == 1 { "s" } else { "" }, if ignored.len() == 1 { "it was" } else { "they were" }, ignored.iter().take(5).cloned().collect::<Vec<_>>().join("; ")));
    }
    joins.sort_by_key(|j| (j.how.rank(), j.from, j.to));

    // --- who is asked about the joins nobody checked
    // the area the person named: the space's own spelling when it has it, else a new area
    let (area, new_area) = match answers.area.as_deref() {
        Some(a) => match ont.resolve_area(a) {
            Ok(n) => (Some(n), false),
            Err(_) => (Some(a.to_string()), true),
        },
        None => (None, false),
    };
    let asked = ctx
        .person
        .clone()
        .or_else(|| area.as_deref().and_then(|a| crate::areas::stewards(ont, a).owner.map(|s| s.name)))
        .or_else(|| answers.by.clone());
    let counted_by = {
        let who = ctx.person.clone().or_else(|| answers.by.clone());
        match (&ctx.agent, who) {
            (Some(a), Some(p)) => format!("{} for {}", a, p),
            (Some(a), None) => a.clone(),
            (None, Some(p)) => p,
            (None, None) => "your AI".to_string(),
        }
    };
    if saving && asked.is_none() && joins.iter().any(|j| j.how.not_checked()) {
        return Err("answers.by: who is asked about the joins nobody counted (the user's name). The area has no owner to ask".into());
    }

    // --- the ops
    let mut ops: Vec<Json> = Vec::new();
    if let (Some(a), true) = (area.as_deref(), new_area) {
        ops.push(json!({ "op": "add_area", "name": a }));
    } else if area.is_none() && drafts.iter().any(|d| d.is_new()) {
        let areas: Vec<String> = ont.manifest.domains.iter().map(|d| d.name.clone()).collect();
        let mut q = json!({ "id": "area", "ask": "Which area do these go in?", "answer_with": "answers.area" });
        if !areas.is_empty() {
            q["areas_here"] = json!(areas);
        }
        questions.insert(0, q);
    }
    let source_new = existing_source.is_none();
    if source_new {
        let mut op = json!({ "op": "add_source", "connection": connection, "kind": input.source.kind, "description": format!("The {} {} {}. Lorefile never connects to it; agents query it with their own access.", kind, if input.source.dataset.is_some() { "dataset" } else if input.source.schema.is_some() { "schema" } else { "database" }, place) });
        for (k, v) in [("project", &input.source.project), ("dataset", &input.source.dataset), ("database", &input.source.database), ("schema", &input.source.schema), ("account", &input.source.account), ("warehouse", &input.source.warehouse)] {
            if let Some(v) = v {
                op[k] = json!(v);
            }
        }
        ops.push(op);
    }
    let prop_json = |f: &FieldDraft, key: bool| -> Json {
        let mut p = Map::new();
        p.insert("type".into(), json!(f.kind));
        if key {
            p.insert("key".into(), json!(true));
        }
        if let Some(v) = &f.values {
            p.insert("values".into(), json!(v));
        }
        if let Some(d) = &f.description {
            p.insert("description".into(), json!(d));
        }
        if f.personal {
            p.insert("sensitivity".into(), json!("personal"));
        }
        Json::Object(p)
    };
    let mut new_entities = 0;
    let mut extended = 0;
    let mut fields_added = 0;
    let mut ai_words = 0;
    let mut personal: Vec<String> = Vec::new();
    let mut entity_rows: Vec<Json> = Vec::new();
    // new entities first: the links after them name them
    for d in drafts.iter().filter(|d| d.is_new()) {
        let single = d.key.len() == 1;
        let props: Map<String, Json> = d.fields.iter().map(|f| (f.name.clone(), prop_json(f, single && d.key[0] == f.name))).collect();
        let mut op = json!({ "op": "add_type", "name": d.entity, "description": d.description.clone().unwrap_or_default(), "properties": props });
        if let Some(a) = &area {
            op["domain"] = json!(a);
        }
        ops.push(op);
        if d.key.len() > 1 {
            ops.push(json!({ "op": "set_key", "type": d.entity, "key": d.key }));
        }
        new_entities += 1;
        fields_added += d.fields.len();
        ai_words += d.fields.iter().filter(|f| f.ai_words).count() + usize::from(d.ai_description);
        personal.extend(d.fields.iter().filter(|f| f.personal).map(|f| format!("{}.{}", d.entity, f.name)));
        let mut row = json!({ "entity": d.entity, "table": d.table, "new": true, "fields": d.fields.len(), "key": d.key, "said": format!("new: {} from {}", plural(d.fields.len(), "field", "fields"), d.table) });
        if let Some(n) = d.rows {
            row["rows"] = json!(n);
        }
        entity_rows.push(row);
    }
    for d in drafts.iter().filter(|d| d.is_new()) {
        let columns: Map<String, Json> = d.fields.iter().filter(|f| f.name != f.column).map(|f| (f.name.clone(), json!(f.column))).collect();
        let mut op = json!({ "op": "set_source", "type": d.entity, "connection": connection, "table": d.table });
        if !columns.is_empty() {
            op["columns"] = Json::Object(columns);
        }
        ops.push(op);
    }
    // what is there already: extended, never copied
    for d in drafts.iter().filter(|d| !d.is_new()) {
        let e = ont.type_(&d.entity).ok_or("an entity matched is gone")?;
        let adds_binding = matches!(d.meets, Meets::SameName(_));
        if matches!(d.meets, Meets::Elsewhere(_)) {
            left_alone += 1;
            entity_rows.push(json!({ "entity": d.entity, "table": d.table, "new": false, "fields_added": 0, "said": "already here, reading its rows elsewhere: left as it is" }));
            continue;
        }
        if adds_binding {
            // the binding first, so the fields after it can name their columns
            let mapped: Map<String, Json> = d.fields.iter().filter(|f| f.there && f.name != f.column).map(|f| (f.name.clone(), json!(f.column))).collect();
            let mut op = json!({ "op": "set_source", "type": d.entity, "connection": connection, "table": d.table });
            if !mapped.is_empty() {
                op["columns"] = Json::Object(mapped);
            }
            if e.key_properties().is_empty() && d.key.len() == 1 && d.fields.iter().any(|f| f.there && f.name == d.key[0]) {
                // its key, when the entity has none yet and the field is there: said by set_key after
            }
            ops.push(op);
        }
        let mut added: Vec<String> = Vec::new();
        for f in d.fields.iter().filter(|f| !f.there) {
            let mut op = json!({ "op": "add_property", "type": d.entity, "property": f.name, "datatype": f.kind });
            if let Some(desc) = &f.description {
                op["description"] = json!(desc);
            }
            if let Some(v) = &f.values {
                op["values"] = json!(v);
            }
            if f.personal {
                op["sensitivity"] = json!("personal");
                personal.push(format!("{}.{}", d.entity, f.name));
            }
            if f.name != f.column {
                op["column"] = json!(f.column);
            }
            ai_words += usize::from(f.ai_words);
            ops.push(op);
            added.push(f.name.clone());
        }
        // what differs is left for a person, and said
        for f in d.fields.iter().filter(|f| f.there) {
            if let Some(p) = e.properties.get(&f.name) {
                let have = p.normalize().kind;
                let compatible = have == f.kind || (have == "enum" && f.kind == "string") || (have == "string" && f.kind == "enum") || (have == "number" && f.kind == "integer");
                if !compatible {
                    notes.push(format!("{}.{} is {} here and {} in {}: left for a person", d.entity, f.name, if have == "string" { "text".to_string() } else { have.clone() }, f.kind, kind));
                }
            }
        }
        let there_key = e.key_properties();
        if !there_key.is_empty() && !d.key.is_empty() && there_key != d.key {
            notes.push(format!("{}'s key is {} here and {} in {}: left as it is", d.entity, there_key.join(", "), d.key.join(", "), kind));
        } else if there_key.is_empty() && !d.key.is_empty() {
            ops.push(json!({ "op": "set_key", "type": d.entity, "key": d.key }));
        }
        if matches!(d.meets, Meets::Bound(_)) {
            let gone: Vec<String> = e.own_properties().map(|(n, _)| n.clone()).filter(|n| !d.fields.iter().any(|f| &f.name == n)).filter(|n| e.source.as_ref().is_none_or(|b| !b.columns.contains_key(n) || b.columns.get(n).is_some_and(|c| !d.fields.iter().any(|f| f.column.eq_ignore_ascii_case(c))))).collect();
            for g in gone.iter().take(10) {
                notes.push(format!("{}.{} is not in {} any more: left as it is", d.entity, g, d.table));
            }
        }
        if added.is_empty() && !adds_binding {
            left_alone += 1;
        } else {
            extended += 1;
            fields_added += added.len();
        }
        let said = match (added.len(), adds_binding) {
            (0, false) => "already here: nothing to add".to_string(),
            (n, false) => format!("already here: {} added, nothing changed", plural(n, "field", "fields")),
            (0, true) => format!("already here: bound to {}, nothing else changed", d.table),
            (n, true) => format!("already here: bound to {} and {} added, nothing changed", d.table, plural(n, "field", "fields")),
        };
        entity_rows.push(json!({ "entity": d.entity, "table": d.table, "new": false, "fields_added": added, "said": said }));
    }
    // the links
    let mut out_joins: Vec<JoinOut> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut count_first: Vec<Json> = Vec::new();
    let mut open = 0usize;
    let mut decided_ops: Vec<Json> = Vec::new();
    for j in &joins {
        let (f, t) = (&drafts[j.from], &drafts[j.to]);
        let from_fields: Vec<&FieldDraft> = j.from_cols.iter().filter_map(|c| f.field_for(c)).collect();
        let via = (from_fields.len() == 1).then(|| from_fields[0].name.clone());
        let cols = format!(
            "{} → {}",
            j.from_cols.iter().map(|c| format!("{}.{}", last(&f.tables[0]), c)).collect::<Vec<_>>().join(", "),
            j.to_cols.iter().map(|c| format!("{}.{}", last(&t.tables[0]), c)).collect::<Vec<_>>().join(", ")
        );
        if f.entity == t.entity {
            continue;
        }
        if matches!(f.meets, Meets::Elsewhere(_)) {
            notes.push(format!("{} → {} ({}) is not drafted: {} reads its rows elsewhere", f.entity, t.entity, cols, f.entity));
            continue;
        }
        if let Some(r) = link_there(ont, &f.entity, &t.entity, via.as_deref()) {
            left_alone += 1;
            out_joins.push(JoinOut { link: r.qualified(), from: f.entity.clone(), to: t.entity.clone(), via: r.via.clone(), how: j.how.clone(), words: format!("already here as {}: nothing added", r.qualified()), columns: cols, there: true });
            continue;
        }
        // one link a pair in this draft: the strongest way it is known
        if out_joins.iter().any(|o| !o.there && ((o.from == f.entity && o.to == t.entity) || (o.from == t.entity && o.to == f.entity)) && (o.via.is_none() || via.is_none() || o.via == via)) {
            continue;
        }
        let name = link_name(ont, &taken, &f.entity, &t.entity, via.as_deref());
        taken.insert(format!("{}.{}", f.entity, name));
        let a_thing = format!("{} {}", a_or_an(&t.entity), t.entity);
        let holds = match &via {
            Some(v) => format!("Each {} names {}: `{}` holds its key.", f.entity, a_thing, v),
            None => format!("Each {} names {} through {}.", f.entity, a_thing, cols),
        };
        let today = &ctx.today;
        let (how_words, review_words) = match &j.how {
            How::Declared => {
                let mut w = format!("Declared in {} as a foreign key{}.", kind, if input.source.kind == "bigquery" { format!("; {} does not enforce it", kind) } else { String::new() });
                if let Some((rows, un)) = j.counted {
                    w = format!("{} Counted by {} on {}: {}.", w, counted_by, today, if un == 0 { format!("all {} rows match", thousands(rows)) } else { format!("{} of {} rows match nothing", thousands(un), thousands(rows)) });
                }
                (w, format!("declared in {}{}", kind, if input.source.kind == "bigquery" { " (not enforced there)" } else { "" }))
            }
            How::Counted { rows, unmatched: 0 } => (format!("Counted by {} on {}: all {} rows match.", counted_by, today, thousands(*rows)), format!("counted: all {} rows match", thousands(*rows))),
            How::Counted { rows, unmatched } => (format!("Counted by {} on {}: {} of {} rows match nothing.", counted_by, today, thousands(*unmatched), thousands(*rows)), format!("not checked · {} of {} rows match nothing", thousands(*unmatched), thousands(*rows))),
            How::Seen { queries } => (format!("Joined this way in {} queries; no row was counted.", thousands(*queries)), format!("not checked · joined this way in {} queries", thousands(*queries))),
            How::Guessed { why } => (format!("Guessed: {}; no row was counted.", why), "not checked · guessed from column names".to_string()),
        };
        let mut op = json!({ "op": "add_relationship", "type": f.entity, "name": name, "to": t.entity, "cardinality": "many-to-one", "description": format!("{} {}", holds, how_words) });
        if let Some(v) = &via {
            op["via"] = json!(v);
        }
        ops.push(op);
        if j.how.not_checked() {
            let from_table = last(&f.tables[0]).to_string();
            let to_table = last(&t.tables[0]).to_string();
            let thing = snake(&t.entity).replace('_', " ");
            let statement = match &j.how {
                How::Counted { rows, unmatched } => format!("{} of {} {} rows name {} {} that is not in {}. Is that expected?", thousands(*unmatched), thousands(*rows), from_table, a_or_an(&thing), thing, to_table),
                How::Seen { queries } => format!("Joined this way in {} queries, and no row was counted. Does every {} row name {} {} in {}?", thousands(*queries), from_table, a_or_an(&thing), thing, to_table),
                _ => format!("Guessed from column names, and no row was counted. Does every {} row name {} {} in {}?", from_table, a_or_an(&thing), thing, to_table),
            };
            let statement: String = if statement.chars().count() > 280 { format!("Does every {} name {} {}?", f.entity, a_or_an(&t.entity), t.entity) } else { statement };
            decided_ops.push(json!({ "op": "add_decision", "kind": "entity", "name": f.entity, "link": name, "decided": { "by": asked.clone().unwrap_or_else(|| "the user".into()), "at": today, "status": "open", "source": { "kind": SOURCE_KIND, "ref": place }, "statement": statement } }));
            open += 1;
            if !matches!(j.how, How::Counted { .. }) {
                count_first.push(json!({ "from": j.from_cols.iter().map(|c| format!("{}.{}", from_table, c)).collect::<Vec<_>>().join(", "), "to": j.to_cols.iter().map(|c| format!("{}.{}", to_table, c)).collect::<Vec<_>>().join(", "), "count": "rows, and rows with no match" }));
            }
        }
        out_joins.push(JoinOut { link: format!("{}.{}", f.entity, name), from: f.entity.clone(), to: t.entity.clone(), via, how: j.how.clone(), words: review_words, columns: cols, there: false });
    }
    ops.extend(decided_ops);

    // --- the answer
    if ai_words > 0 {
        let who = ctx.agent.clone().unwrap_or_else(|| "your AI".into());
        look_first.push(format!("{} written by {}, not taken from {}", plural(ai_words, "description was", "descriptions were"), who, kind));
    }
    if !personal.is_empty() {
        look_first.push(format!("{} marked personal (a guess from {} name{})", if personal.len() <= 3 { personal.join(", ") } else { format!("{} fields", personal.len()) }, if personal.len() == 1 { "its" } else { "their" }, if personal.len() == 1 { "" } else { "s" }));
    }
    let added_joins: Vec<&JoinOut> = out_joins.iter().filter(|j| !j.there).collect();
    let count_how = |w: &dyn Fn(&How) -> bool| added_joins.iter().filter(|j| w(&j.how)).count();
    let declared = count_how(&|h| matches!(h, How::Declared));
    let clean = count_how(&|h| matches!(h, How::Counted { unmatched: 0, .. }));
    let orphans = count_how(&|h| matches!(h, How::Counted { unmatched, .. } if *unmatched > 0));
    let seen = count_how(&|h| matches!(h, How::Seen { .. }));
    let guessed = count_how(&|h| matches!(h, How::Guessed { .. }));
    let mut how_parts = Vec::new();
    for (n, w) in [(declared, "declared"), (clean, "counted, all rows match"), (orphans, "counted, some rows match nothing"), (seen, "seen in queries"), (guessed, "guessed from column names")] {
        if n > 0 {
            how_parts.push(format!("{} {}", n, w));
        }
    }
    let joins_words = if added_joins.is_empty() { "no joins".to_string() } else { format!("{} ({})", plural(added_joins.len(), "join", "joins"), how_parts.join(" · ")) };
    let mut ents = Vec::new();
    if new_entities > 0 {
        ents.push(plural(new_entities, "new entity", "new entities"));
    }
    for r in entity_rows.iter().filter(|r| r["new"] == false && r["fields_added"].as_array().is_some_and(|a| !a.is_empty())) {
        ents.push(format!("{} +{}", r["entity"].as_str().unwrap_or(""), r["fields_added"].as_array().map(|a| a.len()).unwrap_or(0)));
    }
    let line = format!("draft from {} {}: {}; {}", kind, place, if ents.is_empty() { "no new entities".to_string() } else { ents.join(", ") }, joins_words);
    let would_make = json!({
        "entities": entity_rows,
        "source": { "connection": connection, "new": source_new, "said": if source_new { format!("new: {} {}", kind, place) } else { "already here: used, not copied".to_string() } },
        "joins": out_joins.iter().map(|j| {
            let mut o = json!({ "link": j.link, "from": j.from, "to": j.to, "known": j.how.word(), "said": j.words, "columns": j.columns });
            if let Some(v) = &j.via { o["via"] = json!(v); }
            if j.there { o["there"] = json!(true); }
            o
        }).collect::<Vec<_>>(),
        "in_short": format!("{} entities ({} new, {} extended), {} fields added, {} source ({}), {}", new_entities + extended, new_entities, extended, fields_added, 1, if source_new { "new" } else { "already here" }, joins_words),
    });
    Ok(Drafted { ops, would_make, joins: out_joins, left_out, questions, count_first, notes, look_first, line, left_alone, open, new_entities, extended, fields_added })
}

// ---------------------------------------------------------------------------
// The tool's words
// ---------------------------------------------------------------------------

/// `learn_schema`'s description in the tool list.
pub const TOOL_WORDS: &str = "[experimental] Draft the space from a database or a warehouse. Read its table list with your own login (BigQuery: INFORMATION_SCHEMA.TABLES, COLUMNS, TABLE_CONSTRAINTS and KEY_COLUMN_USAGE; Snowflake, Postgres and others: their information_schema) and send it here: table and column names, types, comments, keys, declared foreign keys, how often two columns were joined in query history (`joins_seen`, counts only) and your own counts of a join (`checked`). Never rows and never query text: there is no field for either, and an unknown key is refused. Don't send `values` of a column about people. Lorefile drafts by fixed rules, the same for every AI: one entity per table bound to it (daily tables read as one), one field per column, the keys, one source (or the one already there), and one link per join saying whether it is declared, counted or guessed. It adds to what the space has and never makes a second copy. Without `answers` nothing is saved: you get what it would make, the questions to ask the user, and `count_first`, the joins to count with your own login. Then call again with the same source and tables, your counts in `checked`, and `answers`: it is saved as one change a person reviews. A join nobody counted is kept, marked not checked, with one open question for the user. At most 100 tables and 3,000 columns in one call: send one dataset, or one name prefix, at a time.";

/// What the first answer tells the AI to do next.
pub const NEXT_WORDS: &str = "Nothing was saved. Count the joins in `count_first` with your own login (how many rows, and how many match nothing) and send the counts in `checked`, never rows. Ask the user the questions in your own words. Then call learn_schema again with the same source and tables, `checked`, and `answers` (area, by, and for a table: skip, entity, key).";

/// `learn_schema`'s arguments, as the tool list gives them.
pub fn input_schema() -> Json {
    let col = json!({ "type": "object", "additionalProperties": false, "required": ["name"], "properties": {
        "name": { "type": "string" },
        "type": { "type": "string", "description": "The warehouse's type: STRING, INT64, NUMERIC, TIMESTAMP, STRUCT<…> …" },
        "key": { "type": "boolean", "description": "Part of the table's primary key (several make a composite key)" },
        "comment": { "type": "string", "description": "The warehouse's own description of the column, as written" },
        "description": { "type": "string", "description": "Your reading of the column, when it has no comment: what it is and its unit" },
        "distinct": { "type": "integer", "description": "How many different values it has" },
        "empty": { "type": "integer" },
        "values": { "type": "array", "maxItems": MAX_VALUES, "items": { "type": "string", "maxLength": MAX_VALUE_LEN }, "description": "Every value of a status-like column, when it has at most 12 (`distinct` equal to how many you send). Never for a column about people" },
        "mode": { "type": "string", "description": "REPEATED for an array" },
        "nullable": { "type": "boolean" }
    } });
    let qcol = json!({ "type": "string", "description": "`table.column`" });
    json!({ "type": "object", "additionalProperties": false, "required": ["source", "tables"], "properties": {
        "source": { "type": "object", "additionalProperties": false, "required": ["kind"], "description": "Where the tables live: never a login", "properties": {
            "kind": { "type": "string", "description": "bigquery, snowflake, postgres, mysql, redshift, databricks …" },
            "connection": { "type": "string", "description": "The source's name in this space, when you know it" },
            "project": { "type": "string" }, "dataset": { "type": "string" }, "database": { "type": "string" }, "schema": { "type": "string" }, "account": { "type": "string" }, "warehouse": { "type": "string" }
        } },
        "tables": { "type": "array", "minItems": 1, "maxItems": MAX_TABLES, "items": { "type": "object", "additionalProperties": false, "required": ["name", "columns"], "properties": {
            "name": { "type": "string" },
            "comment": { "type": "string", "description": "The warehouse's own description, as written" },
            "description": { "type": "string", "description": "Your reading of the table, when it has no comment" },
            "rows": { "type": "integer", "description": "How many rows it has" },
            "type": { "type": "string", "description": "BASE TABLE or VIEW" },
            "columns": { "type": "array", "minItems": 1, "maxItems": MAX_COLUMNS_TABLE, "items": col }
        } } },
        "foreign_keys": { "type": "array", "maxItems": MAX_PAIRS, "description": "What the warehouse declares (BigQuery: TABLE_CONSTRAINTS, KEY_COLUMN_USAGE, CONSTRAINT_COLUMN_USAGE)", "items": { "type": "object", "additionalProperties": false, "required": ["from", "to"], "properties": { "from": { "description": "`table.column`, or a list for several columns" }, "to": { "description": "`table.column`, or a list" }, "name": { "type": "string" } } } },
        "joins_seen": { "type": "array", "maxItems": MAX_PAIRS, "description": "From query history (BigQuery: INFORMATION_SCHEMA.JOBS): two columns and how many queries joined them. Counts only, never query text", "items": { "type": "object", "additionalProperties": false, "required": ["left", "right", "queries"], "properties": { "left": qcol, "right": qcol, "queries": { "type": "integer" } } } },
        "checked": { "type": "array", "maxItems": MAX_PAIRS, "description": "Your own count of a join, with your login: how many rows of `from`, and how many match no row of `to`", "items": { "type": "object", "additionalProperties": false, "required": ["from", "to", "rows", "unmatched"], "properties": { "from": qcol, "to": qcol, "rows": { "type": "integer" }, "unmatched": { "type": "integer" } } } },
        "answers": { "type": "object", "additionalProperties": false, "description": "The user's answers, after you asked: saves the draft", "properties": {
            "area": { "type": "string", "description": "The area the new entities go in" },
            "by": { "type": "string", "description": "The user's name: who is asked about the joins nobody counted" },
            "tables": { "type": "object", "description": "Per table: {skip: true (leave it out) or false (bring in one left out), entity (the entity it is, already here or a new name), key: [columns]}", "additionalProperties": { "type": "object", "additionalProperties": false, "properties": { "skip": { "type": "boolean" }, "entity": { "type": "string" }, "key": { "type": "array", "items": { "type": "string" } } } } }
        } },
        "title": { "type": "string", "maxLength": 100, "description": "[experimental] One line, at most 100 characters: what this save is about, in words the user would use. On a person's branch it heads the save's card on their Publish screen, like a pull request's title" },
        "reason": { "type": "string", "description": "One sentence for the person who reviews it. On a person's branch it is the save's description under its `title`, for the person who publishes it, in plain words (not YAML, file names or op names): what changes for people, and what to check; lines and `- ` bullets are kept, 1,500 characters at most. With `replaces` it takes the place of the save's description: say again what the whole save does, not only what you fixed, or leave `reason` out to keep the earlier one" },
        "replaces": { "type": "string", "description": "The id of your own earlier suggestion still waiting for review (its `queued`): this corrected one takes its place" }
    } })
}

/// "1 thing", "9 things".
pub fn things(n: usize) -> String {
    plural(n, "thing", "things")
}

/// The draft as the answer says it: what it would make, what it left out, the questions, the joins to count.
pub fn answer(d: &Drafted) -> Json {
    let mut j = json!({ "would_make": d.would_make, "drafted": d.line, "counts": { "new_entities": d.new_entities, "extended": d.extended, "fields_added": d.fields_added, "joins": d.joins.iter().filter(|j| !j.there).count() } });
    for (k, v) in [("left_out", &d.left_out), ("notes", &d.notes), ("look_at_first", &d.look_first)] {
        if !v.is_empty() {
            j[k] = json!(v);
        }
    }
    if !d.questions.is_empty() {
        j["questions"] = json!(d.questions);
    }
    if !d.count_first.is_empty() {
        j["count_first"] = json!(d.count_first);
    }
    if d.left_alone > 0 {
        j["left_alone"] = json!(format!("{} the space already has {} left as {} {}", things(d.left_alone), if d.left_alone == 1 { "is" } else { "are" }, if d.left_alone == 1 { "it" } else { "they" }, if d.left_alone == 1 { "is" } else { "are" }));
    }
    if d.open > 0 {
        // a count: `open_questions` is the save's own list of the questions it asks
        j["questions_opened"] = json!(d.open);
    }
    j
}

/// The draft's words added to a save's answer, where the save's own are not there already.
pub fn merge_answer(out: &mut Json, j: &Json) {
    if let (Some(o), Some(add)) = (out.as_object_mut(), j.as_object()) {
        for (k, v) in add {
            if k != "questions" && !o.contains_key(k) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
}

/// What a save says: where it went, what it made, and who has a question to answer.
pub fn saved_words(d: &Drafted, at: &str, person: &str) -> String {
    let made = d.line.split_once(": ").map(|(_, m)| m).unwrap_or(&d.line);
    let asks = match d.open {
        0 => String::new(),
        1 => format!(" 1 open question for {}: a join nobody has checked (it shows as not checked until {} answers).", person, person),
        n => format!(" {} open questions for {}: {} joins nobody has checked (they show as not checked until {} answers).", n, person, n, person),
    };
    if at.ends_with("branch") {
        format!("Saved to {}: {}.{} It is in their branch, not yet published, so say so; {} publishes it on the page.", at, made, asks, person)
    } else {
        format!("Saved for review as {}: {}.{} A person accepts it in Lorefile (Agents › To review); until then, say it has not been accepted yet.", at, made, asks)
    }
}

/// Every name the answer says (entities, fields, links, the source): a caller's own words or what it is shown.
pub fn names_in(j: &Json) -> Vec<String> {
    let w = &j["would_make"];
    let mut out: Vec<String> = Vec::new();
    for e in w["entities"].as_array().into_iter().flatten() {
        out.extend(e["entity"].as_str().map(str::to_string));
        out.extend(e["fields_added"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)));
    }
    for l in w["joins"].as_array().into_iter().flatten() {
        for k in ["link", "from", "to", "via"] {
            out.extend(l[k].as_str().map(str::to_string));
        }
    }
    out.extend(w["source"]["connection"].as_str().map(str::to_string));
    out
}

// ---------------------------------------------------------------------------
// Reading the mark
// ---------------------------------------------------------------------------

/// Whether a decision is a draft's question about a join nobody checked: open, from a table list.
#[cfg(test)]
fn is_unchecked_question(d: &crate::schema::Decision) -> bool {
    d.status_word() == "open" && d.sources().iter().any(|s| s.kind.trim().eq_ignore_ascii_case(SOURCE_KIND))
}

/// How a link a draft made is known, in words, from its open question's statement (never stored).
fn words_of(statement: &str) -> String {
    let s = statement.trim();
    if s.starts_with("Guessed from column names") {
        "guessed from column names; no row was counted".to_string()
    } else if let Some(rest) = s.strip_prefix("Joined this way in ") {
        format!("seen in {}; no row was counted", rest.split(',').next().unwrap_or(rest).trim())
    } else if s.split_whitespace().next().is_some_and(|w| w.replace(',', "").parse::<u64>().is_ok()) && s.contains(" of ") {
        // "312 of 48,210 ad_stats_daily rows name an ad that is not in ads": a count somebody made
        format!("counted: {}", s.split(". ").next().unwrap_or(s).trim_end_matches('.'))
    } else {
        // a question asked by hand (W186's fix): nobody counted it (0.4.22 review)
        format!("nobody has counted it: {}", s.trim_end_matches('.'))
    }
}

/// Every link a draft from a warehouse made that nobody checked yet, by its qualified name (`Ad.campaign`),
/// with how it is known in words: worked out from its open question (`status: open`, `source.kind: schema`),
/// never stored. A question settled (answered with `supersedes`, or made a decision) takes the link off.
pub fn unverified(ont: &Ontology) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    for q in crate::decisions::to_settle(ont).into_iter().filter(|q| q.on == "link" && q.status == "open" && q.sources.iter().any(|s| s.kind.trim().eq_ignore_ascii_case(SOURCE_KIND))) {
        if ont.relationships.iter().any(|r| r.qualified() == q.name && r.retired.is_none()) {
            out.entry(q.name.clone()).or_insert_with(|| words_of(&q.statement));
        }
    }
    out
}

/// The links of `entity` (from it or to it) a draft made and nobody checked, as `describe` and `where_is` say them.
pub fn unverified_of(ont: &Ontology, entity: &str) -> Vec<Json> {
    let all = unverified(ont);
    ont.relationships
        .iter()
        .filter(|r| (r.from == entity || r.to == entity) && r.retired.is_none())
        .filter_map(|r| all.get(&r.qualified()).map(|w| json!({ "link": r.qualified(), "from": r.from, "to": r.to, "unverified": w })))
        .collect()
}

/// `unverified` in `describe` (an entity or a link) and `where_is` (an entity): the links a draft made that nobody
/// checked, each with how it is known. Nothing when there are none.
pub fn put_unverified(ont: &Ontology, j: &mut Json, where_is: bool) {
    let all = unverified(ont);
    if all.is_empty() {
        return;
    }
    if !where_is && j["kind"] == "relationship" {
        if let Some(w) = j["qualified"].as_str().and_then(|q| all.get(q)) {
            j["unverified"] = json!(w);
        }
        return;
    }
    let name = if where_is { j["type"].as_str() } else { j["name"].as_str().filter(|_| j["kind"] == "type") };
    if let Some(n) = name {
        let links = unverified_of(ont, n);
        if !links.is_empty() {
            j["unverified"] = json!(links);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_words() {
        assert_eq!(daily_base("events_20261201").as_deref(), Some("events"));
        assert_eq!(daily_base("events_2026120"), None);
        assert_eq!(looks_left_out("tmp_ads_bak"), Some("looks like a scratch table"));
        assert_eq!(looks_left_out("ads_backup"), Some("looks like a backup"));
        assert_eq!(looks_left_out("ad_groups"), None);
        assert_eq!(thousands(48210), "48,210");
        assert_eq!(thousands(312), "312");
        assert!(personal_by_name("customer_email"));
        assert!(personal_by_name("ip"));
        assert!(!personal_by_name("shipping_method"));
        assert!(!personal_by_name("zip_code"));
        assert_eq!(kind_words("bigquery"), "BigQuery");
    }

    fn col(name: &str, values: &[&str], distinct: u64) -> ColumnIn {
        ColumnIn { name: name.into(), ty: "STRING".into(), values: values.iter().map(|s| s.to_string()).collect(), distinct: Some(distinct), ..Default::default() }
    }

    #[test]
    fn enum_rule() {
        assert_eq!(enum_values(&col("status", &["ACTIVE", "PAUSED", "REMOVED"], 3)).map(|v| v.len()), Some(3));
        assert_eq!(enum_values(&col("contact", &["a@acme.example", "b@acme.example", "c@acme.example"], 3)), None);
        let many: Vec<String> = (0..12).map(|i| format!("V{}", i)).collect();
        let refs: Vec<&str> = many.iter().map(|s| s.as_str()).collect();
        assert_eq!(enum_values(&col("kind", &refs, 40)), None);
        assert_eq!(enum_values(&col("day", &["2026-12-01", "2026-12-02"], 2)), None);
        assert_eq!(enum_values(&col("n", &["1", "2"], 2)), None);
    }

    #[test]
    fn refuses_query_text_and_secrets() {
        let base = json!({ "source": { "kind": "bigquery", "dataset": "acme_ads" }, "tables": [{ "name": "ads", "columns": [{ "name": "ad_id", "key": true }] }] });
        assert!(parse(&base).is_ok());
        let mut q = base.clone();
        q["joins_seen"] = json!([{ "left": "ads.ad_id", "right": "x.ad_id", "queries": 3, "sql": "select" }]);
        assert!(parse(&q).unwrap_err().contains("never takes query text"));
        let mut q = base.clone();
        q["query"] = json!("select 1");
        assert!(parse(&q).unwrap_err().contains("`query` is not taken"));
        let mut s = base.clone();
        s["source"]["password"] = json!("x");
        assert!(parse(&s).unwrap_err().contains("names a password"));
        let mut v = base.clone();
        v["tables"][0]["comment"] = json!("Read it with token=made-up-value");
        let e = parse(&v).unwrap_err();
        assert!(e.contains("carries a password, token or key") && !e.contains("made-up-value"), "{}", e);
    }

    use std::path::{Path, PathBuf};

    /// Acme's space (one entity typed by hand, `Campaign`, and the source `acme_bigquery`) in a folder of its own.
    fn acme(tag: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/warehouse/acme");
        let to = std::env::temp_dir().join(format!("lorefile-warehouse-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&to);
        for sub in ["", "types", "sources"] {
            std::fs::create_dir_all(to.join(sub)).unwrap();
            for e in std::fs::read_dir(from.join(sub)).unwrap().flatten().filter(|e| e.path().is_file()) {
                std::fs::copy(e.path(), to.join(sub).join(e.file_name())).unwrap();
            }
        }
        to
    }

    fn acme_ads() -> Json {
        serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/warehouse/acme_ads.json")).unwrap()).unwrap()
    }

    fn priya() -> Ctx {
        Ctx { person: Some("Priya Shah".into()), agent: Some("ChatGPT".into()), today: "2026-12-16".into() }
    }

    fn load(dir: &Path) -> Ontology {
        crate::load_ontology(dir).unwrap().0
    }

    /// The draft's files written into the folder, as Publish would.
    fn write(dir: &Path, ont: &Ontology, d: &Drafted) -> Ontology {
        let plan = crate::patch::plan_many_unbounded(ont, &[], &d.ops).unwrap();
        for (f, t) in &plan.files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        load(dir)
    }

    #[test]
    fn acme_first_answer_asks_and_says_what_it_would_make() {
        let dir = acme("first");
        let ont = load(&dir);
        let input = parse(&acme_ads()).unwrap();
        let d = plan(&ont, &input, &priya()).unwrap();
        // 4 new entities, Campaign extended by 3 fields, the source used, 5 joins: 1 declared and 4 guessed
        assert_eq!((d.new_entities, d.extended, d.fields_added), (4, 1, 5 + 4 + 5 + 5 + 3), "{}", d.line);
        let w = &d.would_make;
        assert_eq!(w["source"]["connection"], "acme_bigquery");
        assert_eq!(w["source"]["new"], false);
        let campaign = w["entities"].as_array().unwrap().iter().find(|e| e["entity"] == "Campaign").unwrap();
        assert_eq!(campaign["fields_added"], json!(["account_id", "start_date", "objective"]), "{}", campaign);
        let joins: Vec<(String, String)> = d.joins.iter().map(|j| (j.link.clone(), j.how.word().to_string())).collect();
        assert_eq!(joins.len(), 5, "{:?}", joins);
        assert_eq!(joins[0], ("Ad.ad_group".to_string(), "declared".to_string()));
        assert!(joins[1..].iter().all(|(_, h)| h == "guessed"), "{:?}", joins);
        for l in ["Ad.campaign", "AdGroup.campaign", "Campaign.account", "AdStatsDaily.ad"] {
            assert!(joins.iter().any(|(n, _)| n == l), "{} in {:?}", l, joins);
        }
        // left out: the backup, and asked about; the area and "the same Campaign?" asked; 4 joins to count
        assert!(d.left_out[0].starts_with("tmp_ads_bak (looks like a scratch table"), "{:?}", d.left_out);
        let asks: Vec<&str> = d.questions.iter().filter_map(|q| q["ask"].as_str()).collect();
        assert_eq!(asks[0], "Which area do these go in?");
        assert!(asks.contains(&"campaigns looks like Campaign, already here. The same thing?"), "{:?}", asks);
        assert!(asks.iter().any(|a| a.starts_with("tmp_ads_bak is left out")), "{:?}", asks);
        assert_eq!(d.count_first.len(), 4, "{:?}", d.count_first);
        assert!(d.count_first.iter().any(|c| c["from"] == "ads.campaign_id" && c["to"] == "campaigns.campaign_id"));
        // the source is proposed: a note, its status unchanged; Campaign's budget left as text, said
        assert!(d.notes.iter().any(|n| n.starts_with("acme_bigquery is marked proposed")), "{:?}", d.notes);
        assert!(d.notes.iter().any(|n| n == "Campaign.budget is text here and number in BigQuery: left for a person"), "{:?}", d.notes);
        assert!(!d.ops.iter().any(|o| o["op"] == "set_source_info" || o["op"] == "add_source"));
        // what to look at first: the AI's words, and the personal guess
        assert!(d.look_first.iter().any(|l| l.contains("written by ChatGPT, not taken from BigQuery")), "{:?}", d.look_first);
        assert!(d.look_first.iter().any(|l| l.contains("Account.customer_email marked personal")), "{:?}", d.look_first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acme_saved_extends_campaign_marks_one_join_and_twice_saves_nothing() {
        let dir = acme("saved");
        let ont = load(&dir);
        let campaign_before = std::fs::read_to_string(dir.join("types/campaign.yaml")).unwrap();
        let mut args = acme_ads();
        args["checked"] = json!([
            { "from": "ads.campaign_id", "to": "campaigns.campaign_id", "rows": 48210, "unmatched": 0 },
            { "from": "ad_groups.campaign_id", "to": "campaigns.campaign_id", "rows": 6104, "unmatched": 0 },
            { "from": "campaigns.account_id", "to": "accounts.account_id", "rows": 1840, "unmatched": 0 },
            { "from": "ad_stats_daily.ad_id", "to": "ads.ad_id", "rows": 48210, "unmatched": 312 }
        ]);
        args["answers"] = json!({ "area": "Ads", "by": "Priya Shah" });
        let input = parse(&args).unwrap();
        let d = plan(&ont, &input, &priya()).unwrap();
        assert_eq!(d.open, 1);
        assert!(d.count_first.is_empty(), "{:?}", d.count_first);
        assert_eq!(d.line, "draft from BigQuery acme-data.acme_ads: 4 new entities, Campaign +3; 5 joins (1 declared · 3 counted, all rows match · 1 counted, some rows match nothing)");
        let after = write(&dir, &ont, &d);
        let report = crate::validate::validate(&after);
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        // Campaign: its own words, owner, decision and head comment kept (an inline comment inside `properties` is
        // not: the planner writes the item again, as for learn_file); 3 fields and the binding added
        let campaign = std::fs::read_to_string(dir.join("types/campaign.yaml")).unwrap();
        for kept in ["# Typed by hand by Priya", "owner: Priya Shah", "A campaign is what the ads platform calls one.", "description: The planned spend, as written in the plan.", "description: One ad campaign, as the marketing team plans it."] {
            assert!(campaign.contains(kept), "{} kept in\n{}", kept, campaign);
        }
        assert!(campaign.len() > campaign_before.len());
        let c = after.type_("Campaign").unwrap();
        assert_eq!(c.properties["budget"].normalize().kind, "string");
        assert_eq!(c.source.as_ref().unwrap().table, "campaigns");
        assert!(["account_id", "start_date", "objective"].iter().all(|f| c.properties.contains_key(*f)));
        assert_eq!(after.sources.len(), 1);
        assert_eq!(after.sources["acme_bigquery"].status.as_deref(), Some("proposed"));
        // the new entities, in the area, bound, with the warehouse's words
        let a = after.type_("Account").unwrap();
        assert_eq!(a.domain.as_deref(), Some("Ads"));
        assert_eq!(a.description, "One row per advertiser account.");
        assert_eq!(a.properties["customer_email"].normalize().sensitivity.as_deref(), Some("personal"));
        assert_eq!(a.properties["currency"].normalize().kind, "enum");
        let s = after.type_("AdStatsDaily").unwrap();
        assert_eq!(s.key_properties(), vec!["date".to_string(), "ad_id".to_string()]);
        // 5 links: counted ones say so; the one with orphans carries Priya's open question
        let link = |q: &str| after.relationships.iter().find(|r| r.qualified() == q).unwrap_or_else(|| panic!("no link {}", q)).clone();
        assert!(link("Ad.ad_group").description.contains("Declared in BigQuery as a foreign key; BigQuery does not enforce it."));
        assert!(link("Ad.campaign").description.contains("Counted by ChatGPT for Priya Shah on 2026-12-16: all 48,210 rows match."));
        let orphan = link("AdStatsDaily.ad");
        assert_eq!(orphan.via.as_deref(), Some("ad_id"));
        assert_eq!(orphan.decided.len(), 1);
        let q = &orphan.decided[0];
        assert_eq!((q.by.as_str(), q.status.as_deref()), ("Priya Shah", Some("open")));
        assert_eq!(q.statement, "312 of 48,210 ad_stats_daily rows name an ad that is not in ads. Is that expected?");
        assert!(is_unchecked_question(q));
        assert!(link("Ad.campaign").decided.is_empty());
        // read back: unverified on the link, said by describe and where_is
        let un = unverified(&after);
        assert_eq!(un.len(), 1);
        assert_eq!(un["AdStatsDaily.ad"], "counted: 312 of 48,210 ad_stats_daily rows name an ad that is not in ads");
        // W180 says nothing about it, and neither does W186
        let asked = crate::self_check::of_change(&ont, &after);
        assert!(asked.iter().all(|w| w.code != "W180" && w.code != "W186"), "{:?}", asked);
        // the same call twice: nothing to save
        let again = plan(&after, &input, &priya()).unwrap();
        assert!(again.ops.is_empty(), "{:?}", again.ops);
        assert!(again.left_alone >= 9, "{}", again.left_alone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_join_kind_and_two_candidates() {
        let dir = acme("joins");
        let ont = load(&dir);
        let t = |name: &str, cols: Json| json!({ "name": name, "columns": cols });
        let args = json!({
            "source": { "kind": "postgres", "database": "shop", "schema": "public" },
            "tables": [
                t("customers", json!([{ "name": "id", "type": "integer", "key": true }, { "name": "name", "type": "text" }])),
                t("stores", json!([{ "name": "store_id", "type": "integer", "key": true }])),
                t("outlets", json!([{ "name": "store_id", "type": "integer", "key": true }])),
                t("orders", json!([{ "name": "order_id", "type": "integer", "key": true }, { "name": "customer_id", "type": "integer" }, { "name": "store_id", "type": "integer" }, { "name": "region_id", "type": "integer" }])),
                t("regions", json!([{ "name": "region_id", "type": "integer", "key": true }])),
                t("events_20261201", json!([{ "name": "event_id", "type": "integer", "key": true }, { "name": "order_id", "type": "integer" }])),
                t("events_20261202", json!([{ "name": "event_id", "type": "integer", "key": true }, { "name": "order_id", "type": "integer" }]))
            ],
            "joins_seen": [ { "left": "orders.region_id", "right": "regions.region_id", "queries": 212 } ],
            "answers": { "by": "Priya Shah" }
        });
        let d = plan(&ont, &parse(&args).unwrap(), &Ctx { today: "2026-12-16".into(), ..Default::default() }).unwrap();
        let how = |l: &str| d.joins.iter().find(|j| j.link == l).map(|j| j.how.clone());
        // `<thing>_id` and a table whose key is `id`: guessed
        assert!(matches!(how("Order.customer"), Some(How::Guessed { .. })), "{:?}", d.joins);
        // seen in 212 queries
        assert_eq!(how("Order.region"), Some(How::Seen { queries: 212 }));
        // two tables could be it: no link, a note
        assert!(how("Order.store").is_none() && how("Order.outlet").is_none());
        assert!(d.notes.iter().any(|n| n.contains("orders.store_id could join Store or Outlet: left for a person")), "{:?}", d.notes);
        // daily tables are one entity bound to events_*
        assert!(d.notes.iter().any(|n| n == "2 daily tables read as one: Event is bound to events_*"), "{:?}", d.notes);
        assert!(d.ops.iter().any(|o| o["op"] == "set_source" && o["table"] == "events_*"));
        assert!(matches!(how("Event.order"), Some(How::Guessed { .. })), "{:?}", d.joins);
        // every question that isn't checked: one open decision each, by the user, ending in "?"
        let qs: Vec<&Json> = d.ops.iter().filter(|o| o["op"] == "add_decision").collect();
        assert_eq!(qs.len(), 3);
        assert!(qs.iter().all(|q| q["decided"]["by"] == "Priya Shah" && q["decided"]["status"] == "open" && q["decided"]["source"]["kind"] == "schema" && q["decided"]["statement"].as_str().unwrap().ends_with('?')));
        // a new source of its own, Postgres's words
        assert!(d.ops.iter().any(|o| o["op"] == "add_source" && o["connection"] == "public" && o["kind"] == "postgres"));
        // saving needs who is asked
        let mut no_by = args.clone();
        no_by["answers"] = json!({});
        assert!(plan(&ont, &parse(&no_by).unwrap(), &Ctx::default()).unwrap_err().starts_with("answers.by"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn limits() {
        let t = |i: usize| json!({ "name": format!("ads_{}", i), "columns": [{ "name": "id", "key": true }] });
        let many: Vec<Json> = (0..101).map(t).collect();
        let e = parse(&json!({ "source": { "kind": "bigquery" }, "tables": many })).unwrap_err();
        assert!(e.contains("101 tables") && e.contains("ads_ (101)"), "{}", e);
        let cols: Vec<Json> = (0..201).map(|i| json!({ "name": format!("c{}", i) })).collect();
        let e = parse(&json!({ "source": { "kind": "bigquery" }, "tables": [{ "name": "wide", "columns": cols }] })).unwrap_err();
        assert!(e.contains("201 columns"), "{}", e);
        let long = "x".repeat(700);
        let ok = parse(&json!({ "source": { "kind": "bigquery" }, "tables": [{ "name": "ads", "comment": long, "columns": [{ "name": "id" }] }] })).unwrap();
        assert_eq!(ok.tables[0].comment.as_ref().unwrap().chars().count(), MAX_TEXT);
        assert_eq!(ok.cut.len(), 1);
        // a name that starts like a key is a name (0.4.22 review); a name past MAX_NAME is refused
        let ok = parse(&json!({ "source": { "kind": "bigquery" }, "tables": [{ "name": "asia_pacific_orders", "columns": [{ "name": "asian_market_share" }, { "name": "id" }] }] })).unwrap();
        assert_eq!(ok.tables[0].name, "asia_pacific_orders");
        let ok = parse(&json!({ "source": { "kind": "snowflake" }, "tables": [{ "name": "ASIA_PACIFIC_ORDERS", "columns": [{ "name": "ID" }] }] })).unwrap();
        assert_eq!(ok.tables[0].name, "ASIA_PACIFIC_ORDERS");
        assert!(parse(&json!({ "source": { "kind": "snowflake" }, "tables": [{ "name": "sk_live_abcdefghijklmnop", "columns": [{ "name": "id" }] }] })).is_err());
        // a join a person asked about by hand is not one somebody counted
        assert_eq!(words_of("Does every Ad name a Campaign?"), "nobody has counted it: Does every Ad name a Campaign?");
        assert_eq!(words_of("312 of 48,210 ad_stats_daily rows name an ad that is not in ads. Is that expected?"), "counted: 312 of 48,210 ad_stats_daily rows name an ad that is not in ads");
        let e = parse(&json!({ "source": { "kind": "bigquery" }, "tables": [{ "name": "a".repeat(MAX_NAME + 1), "columns": [{ "name": "id" }] }] })).unwrap_err();
        assert!(e.contains("longer than"), "{}", e);
        // a column named like personal data keeps no values, whatever they look like
        assert_eq!(enum_values(&col("address_line", &["North", "South"], 2)), None);
    }
}
