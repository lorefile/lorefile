//! DuckDB inside the binary: the Phase 2 data door.
//!
//! One in-memory DuckDB per space holds the ontology as tables (`nodes`,
//! `properties`, `edges`, `constraints`, `actions`, `sources`) plus one view per
//! data-bound type or relationship, named after it, that reads the rows where
//! they live: a CSV or Parquet file, or a `.duckdb` file, next to the ontology.
//! One SQL statement can then join "rules about Supplier" to "actual suppliers".
//!
//! Local files only, on purpose. Postgres, S3 and HTTP are declared sources
//! that agents read with their own connectors: reading them here would need
//! DuckDB's external access, and that is the switch the fence turns off.
//!
//! Everything here is read-only: sources are attached `READ_ONLY`, `query`
//! accepts exactly one SELECT/WITH statement, and once the views exist the
//! database may touch only the files they read (the fence). A space
//! whose fence cannot be set does not get a database at all.

use crate::data::{Column, QueryResult, Record};
use crate::ontology::{Ontology, Relationship};
use crate::schema::*;
use anyhow::{anyhow, bail, Context, Result};
use duckdb::types::ValueRef;
use duckdb::Connection;
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

/// Hard cap on rows a `query` returns.
pub const MAX_ROWS: usize = 500;
/// Cap on rows `instances()` loads from a DuckDB-backed source.
pub const MAX_INSTANCE_ROWS: usize = 10_000;
/// Source kinds DuckDB reads directly: local files next to the ontology.
pub const KINDS: &[&str] = &["csv", "parquet", "duckdb"];
/// Names of the ontology tables; a type or relationship with one of these names gets no view.
const RESERVED: &[&str] = &["nodes", "properties", "edges", "constraints", "actions", "sources", "decisions"];
/// The schema that holds every view unmasked, for Lorefile's own reads (`query_raw`): a guardrail's
/// `sql:` about a personal field compares the value itself. `check_read_only` refuses a statement
/// that names it, so the public door never reaches it.
pub const RAW_SCHEMA: &str = "lorefile_raw";

pub fn is_duck_kind(kind: &str) -> bool {
    let k = kind.to_ascii_lowercase();
    KINDS.contains(&k.as_str())
}

/// A view DuckDB created for a type or relationship.
#[derive(Debug, Clone)]
pub struct ViewInfo {
    /// Name of the view inside DuckDB (usually the type name).
    pub view: String,
    /// Where it reads from, for `where_is`: a file path, a `read_parquet(...)` call, or `alias.schema.table`.
    pub source: String,
    pub columns: Vec<String>,
    /// The select the view masks (format 4): a personal or restricted field shows masked through
    /// the SQL door, and Lorefile's own reads (a check, `instances`, which masks what it lists)
    /// read this instead. `None` when nothing is masked.
    pub raw: Option<String>,
    /// What its source's pattern matches and no row comes from, in words (`Found::passed_words`).
    passed: Vec<String>,
    /// For a view that masks or leaves out a field: the select before it does, and its columns. A kind that picks these
    /// rows reads them from here, since its own fields decide what it shows.
    whole: Option<(String, Vec<String>)>,
}

pub struct Db {
    conn: Mutex<Connection>,
    /// A second connection to the same database whose search path puts `RAW_SCHEMA` first, so the
    /// same statement reads the unmasked views. Only Lorefile's own SQL runs here (`query_raw`).
    raw_conn: Mutex<Connection>,
    /// Always true for an open database: DuckDB was fenced to the files the
    /// views read (no other file, no extension, no network) before any
    /// query ran. A database that cannot be fenced is not opened.
    pub fenced: bool,
    /// Type name, or `From.relationship` for relationships → view.
    views: IndexMap<String, ViewInfo>,
    /// Type/relationship name → why its view could not be created (a real failure: missing file, bad credentials…).
    pub skipped: IndexMap<String, String>,
    /// Type/relationship name → source kind DuckDB does not read (snowflake, bigquery…). Expected, not an error.
    pub unreadable: IndexMap<String, String>,
    /// The patterns its views read, with the files each stood for when it was opened.
    patterns: Vec<Pattern>,
    /// The files of the views that could not be made, as they were then.
    unread: Vec<Seen>,
    /// The views that name their columns (`Builder::guarded`).
    watched: Vec<Watched>,
    told: Told,
    /// A kind here picks its rows by a field its reader may not see: no view's own text is handed back (`check_no_view_text`).
    picks_by_hidden: bool,
    /// A statement failed: a file that only seemed to have its columns may be why.
    failed: AtomicBool,
    has_json: bool,
}

// ---------------- SQL text helpers ----------------

fn lit(s: &str) -> String {
    let said = format!("'{}'", s.replace('\'', "''"));
    // (a statement ends at a NUL)
    if s.contains('\0') { format!("({})", said.replace('\0', "' || chr(0) || '")) } else { said }
}

fn lit_opt(s: &str) -> String {
    if s.is_empty() { "NULL".into() } else { lit(s) }
}

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn lit_list(v: &[String]) -> String {
    format!("[{}]::VARCHAR[]", v.iter().map(|s| lit(s)).collect::<Vec<_>>().join(", "))
}

fn yaml_lit(v: &serde_yaml::Value) -> String {
    match v {
        serde_yaml::Value::Null => "NULL".into(),
        serde_yaml::Value::Bool(b) => if *b { "TRUE".into() } else { "FALSE".into() },
        serde_yaml::Value::Number(n) => n.to_string(),
        serde_yaml::Value::String(s) => lit(s),
        other => lit(&serde_json::to_value(other).map(|j| j.to_string()).unwrap_or_default()),
    }
}




/// The same as text, whatever it is: in a column that holds words too.
fn text_lit(v: &serde_yaml::Value) -> String {
    match v {
        serde_yaml::Value::Bool(b) => lit(&b.to_string()),
        serde_yaml::Value::Number(n) => lit(&n.to_string()),
        v => yaml_lit(v),
    }
}

/// What a cell written in a file is to DuckDB: nothing, a yes or no, a number, text, or a number it has no word for (`.inf`).
fn cell_sort(v: &serde_yaml::Value) -> u8 {
    match v {
        serde_yaml::Value::Null => 0,
        serde_yaml::Value::Bool(_) => 1,
        serde_yaml::Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => 2,
        serde_yaml::Value::Number(_) => NO_NUMBER,
        _ => 3,
    }
}
const NO_NUMBER: u8 = 4;

/// `my-conn.prod` → `src_my_conn_prod`: a safe ATTACH alias.
fn alias_for(connection: &str) -> String {
    let safe: String = connection.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("src_{}", safe)
}


fn has_ext(s: &str) -> bool {
    Path::new(s).extension().is_some() || s.contains('*') || s.contains('?')
}

/// `root/<folder>/<table>.<ext>` unless the table already names a file or glob.
fn file_in(root: &Path, folder: Option<&String>, table: &str, ext: &str) -> PathBuf {
    let mut p = root.join(folder.cloned().unwrap_or_else(|| "data".into()));
    if has_ext(table) { p.push(table) } else { p.push(format!("{}.{}", table, ext)) }
    p
}


/// `a.b.c` → `"a"."b"."c"`.
fn dotted(parts: &[&str]) -> String {
    parts.iter().map(|p| ident(p)).collect::<Vec<_>>().join(".")
}

// ---------------- read-only guard ----------------

/// Strip `--` and `/* */` comments outside string literals and report whether a
/// `;` remains outside strings.
fn strip_comments(sql: &str) -> (String, bool) {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let (mut i, mut semicolon) = (0, false);
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                if i + 1 < chars.len() && chars[i + 1] == q {
                    out.push(q);
                    i += 1;
                } else {
                    quote = None;
                }
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => { quote = Some(c); out.push(c); i += 1; }
            '-' if i + 1 < chars.len() && chars[i + 1] == '-' => {
                while i < chars.len() && chars[i] != '\n' { i += 1; }
                out.push(' ');
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') { i += 1; }
                i += 2;
                out.push(' ');
            }
            ';' => { semicolon = true; out.push(c); i += 1; }
            _ => { out.push(c); i += 1; }
        }
    }
    (out, semicolon)
}

/// Accept exactly one SELECT or WITH statement that reads the views only; return it trimmed,
/// without the trailing `;`. The fence keeps the data folders readable (the views need them), so
/// a statement that names a file by path, a file-reading table function, an attached source or
/// the raw schema is refused here: the door answers from the views `tables` lists, masked.
pub fn check_read_only(sql: &str) -> Result<String> {
    let (stripped, _) = strip_comments(sql);
    let mut s = stripped.trim().to_string();
    while s.ends_with(';') {
        s.pop();
        s = s.trim_end().to_string();
    }
    if s.is_empty() {
        bail!("empty SQL");
    }
    let (_, semicolon) = strip_comments(&s);
    if semicolon {
        bail!("only one statement is allowed (found a `;` in the middle)");
    }
    let first = s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("").to_ascii_lowercase();
    if first != "select" && first != "with" {
        bail!("only a single SELECT or WITH statement is allowed, not `{}`; the data door is read-only", first);
    }
    check_views_only(&s)?;
    Ok(s)
}

/// The sentence a statement that reaches past the views gets.
const VIEWS_ONLY: &str = "the data door answers from the views `tables` lists; it does not read files by path or attached sources directly";

/// Table functions that read a file (or run SQL text of their own): never through the door.
const FILE_FUNCTIONS: &[&str] = &[
    "read_csv", "read_csv_auto", "read_parquet", "parquet_scan", "scan_parquet", "parquet_metadata", "parquet_schema", "parquet_file_metadata", "parquet_kv_metadata",
    "read_json", "read_json_auto", "read_json_objects", "read_json_objects_auto", "read_ndjson", "read_ndjson_auto", "read_ndjson_objects",
    "read_text", "read_blob", "glob", "sniff_csv", "read_xlsx", "parquet_bloom_probe", "query", "query_table", "json_execute_serialized_sql",
];

/// File endings a quoted path is recognised by.
const FILE_EXTS: &[&str] = &[".csv", ".tsv", ".txt", ".parquet", ".json", ".ndjson", ".jsonl", ".gz", ".zst", ".duckdb", ".db", ".xlsx", ".xls"];

/// Statement words that never belong inside one SELECT.
const STATEMENT_WORDS: &[&str] = &["attach", "detach", "install", "pragma"];

/// The quoted pieces of a statement (string literals, quoted identifiers, `$$…$$`) and the rest:
/// a string literal replaced by a space, a quoted identifier by its content set apart by spaces,
/// so a word check sees `"read_csv"(` as `read_csv (` and `"raw"."x"` as `raw . x`. Two string
/// literals that only a line break separates are one literal, as SQL reads them.
fn quoted_pieces(sql: &str) -> (Vec<String>, String) {
    let chars: Vec<char> = sql.chars().collect();
    let mut pieces: Vec<String> = Vec::new();
    let mut rest = String::with_capacity(sql.len());
    let mut i = 0;
    // a string literal just read, and a line break since: the next literal continues it
    let (mut after_literal, mut line_break) = (false, false);
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' {
            let (piece, end) = quoted_from(&chars, i, c);
            if c == '\'' {
                match pieces.last_mut() {
                    Some(last) if after_literal && line_break => last.push_str(&piece),
                    _ => pieces.push(piece),
                }
                rest.push(' ');
            } else {
                rest.push(' ');
                rest.push_str(&piece);
                rest.push(' ');
                pieces.push(piece);
            }
            i = end;
            after_literal = c == '\'';
            line_break = false;
            continue;
        }
        if c == '$' {
            // $tag$ … $tag$
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j < chars.len() && chars[j] == '$' && (j == i + 1 || !chars[i + 1].is_ascii_digit()) {
                let tag: String = chars[i..=j].iter().collect();
                let body_start = j + 1;
                let hay: String = chars[body_start..].iter().collect();
                if let Some(off) = hay.find(&tag) {
                    let piece: String = hay[..off].to_string();
                    i = body_start + piece.chars().count() + tag.chars().count();
                    pieces.push(piece);
                    rest.push(' ');
                    after_literal = false;
                    continue;
                }
            }
        }
        if c.is_whitespace() {
            line_break |= c == '\n' || c == '\r';
        } else {
            after_literal = false;
            line_break = false;
        }
        rest.push(c);
        i += 1;
    }
    (pieces, rest)
}

/// The content of the quoted piece starting at `start` (its quote doubled inside), and the index after it.
fn quoted_from(chars: &[char], start: usize, q: char) -> (String, usize) {
    let mut out = String::new();
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == q {
            if i + 1 < chars.len() && chars[i + 1] == q {
                out.push(q);
                i += 2;
                continue;
            }
            return (out, i + 1);
        }
        out.push(chars[i]);
        i += 1;
    }
    (out, i)
}

/// Does a quoted piece look like a file path: starts where a path starts, or has a folder
/// separator and ends in a data file's extension.
fn path_like(piece: &str) -> bool {
    let t = piece.trim();
    if t.is_empty() {
        return false;
    }
    if t.starts_with('/') || t.starts_with('~') || t.starts_with("./") || t.starts_with("../") || t.starts_with(".\\") || t.starts_with("..\\") {
        return true;
    }
    let b = t.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return true;
    }
    if t.contains('/') || t.contains('\\') {
        let l = t.to_ascii_lowercase();
        return FILE_EXTS.iter().any(|e| l.ends_with(e));
    }
    false
}

/// A string literal as an `E'…'` literal reads it: `\xHH`, octal `\NNN` and `\c` escapes decoded,
/// so a path spelled `\x2fetc\x2fpasswd` is seen as the path it is.
fn unescaped(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            let c = chars[i + 1];
            if c == 'x' || c == 'X' {
                let hex: String = chars[i + 2..].iter().take(2).take_while(|h| h.is_ascii_hexdigit()).collect();
                if let Ok(v) = u8::from_str_radix(&hex, 16) {
                    out.push(v as char);
                    i += 2 + hex.len();
                    continue;
                }
            }
            if c.is_digit(8) {
                let oct: String = chars[i + 1..].iter().take(3).take_while(|h| h.is_digit(8)).collect();
                if let Some(ch) = u32::from_str_radix(&oct, 8).ok().and_then(char::from_u32) {
                    out.push(ch);
                    i += 1 + oct.len();
                    continue;
                }
            }
            // `\\`, `\'`, `\/` and the rest: the character itself
            out.push(c);
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The words of a statement with where each ends, so what follows a word can be looked at.
fn words_with_ends(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            end = i + c.len_utf8();
        } else if !word.is_empty() {
            out.push((std::mem::take(&mut word), end));
        }
    }
    if !word.is_empty() {
        out.push((word, end));
    }
    out
}

/// A statement that would read past the views: a file by path, a file-reading table function, an
/// attached source (`src_<connection>.`) or the raw schema. Comments are already stripped.
fn check_views_only(sql: &str) -> Result<()> {
    let (pieces, rest) = quoted_pieces(sql);
    if pieces.iter().any(|p| path_like(p) || path_like(&unescaped(p))) {
        bail!("{}", VIEWS_ONLY);
    }
    for (word, end) in words_with_ends(&rest) {
        let w = word.to_ascii_lowercase();
        let next = rest[end..].trim_start().chars().next();
        if FILE_FUNCTIONS.contains(&w.as_str()) && next == Some('(') {
            bail!("{}", VIEWS_ONLY);
        }
        if (w.starts_with("src_") || w == RAW_SCHEMA) && next == Some('.') {
            bail!("{}", VIEWS_ONLY);
        }
        if STATEMENT_WORDS.contains(&w.as_str()) {
            bail!("only a single SELECT or WITH statement is allowed; the data door is read-only");
        }
        // `copy (…) to`, `export database`: statement forms, never a column named so (a column
        // called copy, load or export stays selectable)
        if matches!(w.as_str(), "copy" | "export" | "import" | "load") {
            let after = rest[end..].trim_start().to_ascii_lowercase();
            if after.starts_with('(') || after.starts_with("database") {
                bail!("only a single SELECT or WITH statement is allowed; the data door is read-only");
            }
        }
    }
    Ok(())
}

/// Where DuckDB hands back a view's own text, or how it would read one: a kind's view says there which rows it picks.
const VIEW_TEXT: &[&str] = &["duckdb_views", "sqlite_master", "sqlite_schema", "sqlite_temp_master", "sqlite_temp_schema", "pg_views", "pg_get_viewdef", "json_serialize_plan"];

/// Refuses a statement that asks for a view's own text, by any of its names (`VIEW_TEXT`, `information_schema.views`).
fn check_no_view_text(sql: &str) -> Result<()> {
    let (_, rest) = quoted_pieces(sql);
    let words: Vec<String> = words_with_ends(&rest).into_iter().map(|(w, _)| w.to_ascii_lowercase()).collect();
    let has = |w: &str| words.iter().any(|x| x == w);
    let asked = VIEW_TEXT.iter().copied().find(|w| has(w)).or((has("information_schema") && has("views")).then_some("information_schema.views"));
    match asked {
        Some(w) => bail!("`{}` isn't open in this space: a view's own text would say what a private field holds. `tables` lists the views, and `information_schema.columns` their columns", w),
        None => Ok(()),
    }
}

/// How what DuckDB says is told again: without the row or the value it was reading, which its own words repeat
/// ("Original Line: 7,pro,priya@acme.example"), masked and private fields with them, and without a full path.
struct Told {
    /// The space's folder, as DuckDB was given it and as it was asked for: a file is said from there on.
    roots: Vec<String>,
    /// The columns it may name, in small letters: those the space's own files name, and no private one. Any other may
    /// be private, or a value: a csv file without a header gives its first row for one.
    columns: HashSet<String>,
    /// The columns of private fields, as a statement and DuckDB write them (`"worth"`), in small letters.
    private: Vec<String>,
}

impl Told {
    fn of(ont: &Ontology, root: &Path) -> Told {
        let mut roots: Vec<String> = [root, ont.rows_root()].iter().map(|r| format!("{}/", r.display())).filter(|r| r.len() > 2).collect();
        roots.dedup();
        let small = |c: &String| c.to_lowercase();
        let read = |b: &TypeSource| b.columns.values().flat_map(|c| [Some(c.as_str()), c.split_once('.').map(|(first, _)| first)]).flatten().map(str::to_lowercase).collect::<Vec<_>>();
        let mut columns: HashSet<String> = HashSet::new();
        for t in ont.types.values() {
            columns.extend(t.properties.keys().map(small));
            columns.extend(crate::data::read_by(t).flat_map(read));
        }
        for r in &ont.relationships {
            columns.extend(r.properties.keys().chain(r.source.iter().flat_map(|s| s.columns.values())).map(small));
        }
        // (the whole space's database too: a guardrail runs there for who may not see what is private)
        let private = crate::private::PrivateSet::of(ont);
        let names = ont.types.keys().cloned().chain(ont.relationships.iter().map(|r| r.qualified()));
        let hidden = names.filter(|_| !private.is_empty()).flat_map(|n| crate::private::hidden_keys(ont, &private, &n));
        let hidden: HashSet<String> = hidden.collect::<Vec<_>>().iter().chain(ont.hidden_columns.values().flatten()).map(small).collect();
        columns.retain(|c| !hidden.contains(c));
        Told { roots, columns, private: hidden.iter().map(|h| ident(h)).collect() }
    }

    fn names_private(&self, words: &str) -> bool {
        let small = words.to_lowercase();
        self.private.iter().any(|p| small.contains(p))
    }

    /// The same while the views are made, which read the rows as they are: of what is about a statement the first line
    /// only, since the columns there are come after it, and nothing that names a private one. Never the piece of the
    /// statement DuckDB shows: it is Lorefile's own, and the rows written in a file, a private field's values too, or
    /// what a kind picks its rows by are in it. It is cut off before anything is looked for in the rest: a value in it
    /// may read as DuckDB's own words do (`to "Sam" to agree`).
    fn said_making(&self, e: duckdb::Error) -> anyhow::Error {
        let all = self.words(e.to_string().split("\nLINE ").next().unwrap_or(""));
        let (kind, _) = all.split_once(':').unwrap_or((&all, ""));
        let words = if about_the_statement(kind) { all.lines().next().unwrap_or("") } else { &all };
        if self.names_private(words) {
            return anyhow!("{}. What it is about isn't repeated here, since it may be for some people only", kind);
        }
        anyhow!("{}", words.trim_end())
    }

    fn making(&self, sql: &str) -> String {
        if self.names_private(sql) {
            return "making its view".to_string();
        }
        format!("running `{}`", truncate_sql(&self.short(sql)))
    }

    fn said(&self, e: duckdb::Error) -> anyhow::Error {
        anyhow!("{}", self.words(&e.to_string()))
    }

    fn words(&self, words: &str) -> String {
        // (an internal error comes with a list of where in the program it was)
        let words = words.split("\n\nStack Trace:").next().unwrap_or(words);
        self.short(&without_the_row(words, &|c| self.columns.contains(&c.to_lowercase())).unwrap_or_else(|| words.to_string()))
    }

    /// Each file as the space says it (`data/people.csv`); one outside the space's folder by its name alone.
    fn short(&self, words: &str) -> String {
        static OUTSIDE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(["'`]|not found: )(?:[A-Za-z]:)?[\\/](?:[^"'`\n]*[\\/])?([^"'`\\/\n]+)"#).unwrap());
        let inside = self.roots.iter().fold(words.to_string(), |w, r| w.replace(r, ""));
        OUTSIDE.replace_all(&inside, "$1$2").into_owned()
    }
}

/// DuckDB's words about a row, said again without it; `None` where they are about something else. What is kept is
/// looked for from the end: the row comes before it, and may hold anything. A column is named where `known` says so.
fn without_the_row(words: &str, known: &dyn Fn(&str) -> bool) -> Option<String> {
    let after = |mark: &str| words.rfind(mark).map(|i| words[i + mark.len()..].lines().next().unwrap_or("").trim());
    let number = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
    if words.contains("Original Line:") || words.contains("CSV Error on Line:") {
        // (the line's number is said before the row)
        let line = words.split_once("CSV Error on Line:").map(|(_, r)| number(r.trim_start())).filter(|n| !n.is_empty());
        let file = after("\n  file = ").and_then(|f| Path::new(f).file_name()).map(|f| f.to_string_lossy().into_owned());
        let kind = after(" is being converted as type ").filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "_(), ".contains(c)));
        let column = after("Error when converting column \"").and_then(|c| c.split_once("\". ")).map(|(c, _)| c).filter(|c| known(c));
        let counts = after("Expected Number of Columns: ").and_then(|c| c.split_once(" Found: ")).map(|(want, got)| (number(want), number(got))).filter(|(a, b)| !a.is_empty() && !b.is_empty());
        let why = match (kind, counts) {
            (Some(t), _) => match column {
                Some(c) => format!("`{}` there isn't {}, as it is above", c, kind_words(t)),
                None => format!("a value there isn't {}, as the ones above it in its column are", kind_words(t)),
            },
            (_, Some((want, got))) => format!("it has {} column{}, and the file has {}", got, if got == "1" { "" } else { "s" }, want),
            _ if words.contains("Invalid unicode") => "the file isn't UTF-8 text".to_string(),
            _ => "it isn't written as the rest of the file is".to_string(),
        };
        let at = line.map_or("a line".to_string(), |n| format!("line {}", n));
        return Some(format!("{} of {} can't be read: {}. What it says isn't repeated here, since it may be for some people only", at, file.as_deref().unwrap_or("the csv file"), why));
    }
    // files of one pattern whose columns aren't the same: DuckDB names each that is missing (csv), or there is (parquet)
    let (first, other, names) = if words.contains("Schema mismatch between globbed files") {
        let line = |mark: &str| words.split_once(mark).and_then(|(_, r)| r.lines().next()).unwrap_or("").trim();
        let names = words.lines().filter_map(|l| l.strip_prefix("Column with name: \"")).map(|l| l.rfind("\" is ").map_or(("", ""), |i| (&l[..i], &l[i + 5..]))).collect();
        (line("Main file schema: "), line("Current file: "), names)
    } else if let Some((other, rest)) = words.split_once("Failed to read file \"").and_then(|(_, r)| r.split_once("\": schema mismatch in glob: column \"")) {
        let (name, rest) = rest.split_once("\" was read from the original file \"").unwrap_or(("", ""));
        (rest.split_once("\", but could not ").map_or("", |(f, _)| f), other, vec![(name, "missing")])
    } else {
        ("", "", Vec::new())
    };
    if !names.is_empty() {
        let mut said: Vec<String> = names.iter().filter(|(n, _)| known(n)).map(|(n, how)| format!("`{}` {}", n, if how.starts_with("missing") { "isn't there" } else { "is of another type" })).collect();
        if said.len() < names.len() {
            said.push("one that isn't named here differs, since it may be for some people only".to_string());
        }
        return Some(format!("`{}` doesn't have the columns of `{}`: {}", other, first, said.join(", ")));
    }
    // a parquet file whose column is of another type than in the first one of its pattern
    const CAST: &str = "failed to cast column ";
    if let Some(i) = words.find(CAST) {
        let end = words[i..].find(": ").map_or(words.len(), |j| i + j);
        let rest = &words[i + CAST.len()..end];
        let (column, types) = rest.rfind("\" from type ").map_or((rest, ""), |j| (&rest[..j], &rest[j + 1..]));
        let column = column.trim_matches('"');
        let column = if known(column) { format!("column \"{}\"", column) } else { "a column".to_string() };
        return Some(format!("{}failed to cast {}{}. The value isn't repeated here, since it may be for some people only", &words[..i], column, types));
    }
    for (start, ends) in [("Could not convert string ", ["' to ", "\" to "]), ("Could not parse string ", ["' according to ", "\" according to "])] {
        if let Some(i) = words.find(start) {
            let end = ends.iter().filter_map(|e| words.rfind(e).filter(|j| *j > i).map(|j| j + 1)).max();
            let rest = end.map_or("", |j| &words[j..]);
            // (after `according to …` the value comes a second time)
            let rest = if start.contains("parse") { rest.lines().next().unwrap_or("") } else { rest };
            const FROM: &str = " when casting from source column ";
            let rest = match rest.split_once(FROM) {
                Some((to, more)) if !known(more.lines().next().unwrap_or("").trim()) => format!("{}{}", to, more.find('\n').map_or("", |j| &more[j..])),
                _ => rest.to_string(),
            };
            return Some(format!("{}{}a value{}", &words[..i], start.trim_end_matches("string "), rest));
        }
    }
    // text in a JSON column that isn't JSON: it comes last
    if let Some(i) = words.find("Malformed JSON") {
        let what = words[i..].split(" Input: ").next().unwrap_or("").lines().next().unwrap_or("").trim_end();
        return Some(format!("{}{}", &words[..i], what));
    }
    // any other value that isn't what it was to be read as, a sum too large for its type, a row that breaks a rule of
    // its table. Of those only what DuckDB says after the value is kept, and the statement, which it repeats last
    let (kind, _) = words.split_once(": ").filter(|(k, _)| ["Conversion Error", "Out of Range Error", "Constraint Error"].contains(k))?;
    let (about, statement) = words.rfind("\n\nLINE ").map_or((words, ""), |i| (&words[..i], &words[i..]));
    let tail = |mark: &str| about.rfind(mark).map(|i| about[i + mark.len()..].split(" when casting from ").next().unwrap_or("").lines().next().unwrap_or("").trim());
    let what = match (kind, tail(", expected format is "), tail("destination type ")) {
        ("Conversion Error", Some(format), _) => format!("a value isn't written as it has to be, {}", format),
        ("Conversion Error", _, Some(t)) => format!("a value can't be read as {}", t),
        ("Conversion Error", ..) if about.contains("extract specifier ") => "the part of a date that was asked for isn't one it knows".to_string(),
        ("Conversion Error", ..) => "a value can't be read as what it was to be".to_string(),
        ("Constraint Error", ..) => "a row breaks a rule of its table".to_string(),
        _ => "a number is too large for its type".to_string(),
    };
    let from = about.rfind(" when casting from source column ").map(|i| about[i..].trim_end()).filter(|f| known(f.rsplit(' ').next().unwrap_or(""))).unwrap_or("");
    Some(format!("{}: {}{}{}", kind, what, from, statement))
}

/// A DuckDB type as a person says it.
fn kind_words(t: &str) -> String {
    match t {
        "BIGINT" | "INTEGER" | "HUGEINT" | "SMALLINT" | "TINYINT" => "a whole number".into(),
        "DOUBLE" | "FLOAT" => "a number".into(),
        "BOOLEAN" => "true or false".into(),
        "DATE" => "a date".into(),
        "TIME" => "a time".into(),
        t if t.starts_with("TIMESTAMP") => "a date and time".into(),
        t => format!("of the type {}", t),
    }
}

/// Whether DuckDB's words are about the statement (a name it doesn't know, a word out of place) and not what it read.
fn about_the_statement(kind: &str) -> bool {
    ["Binder Error", "Catalog Error", "Parser Error"].contains(&kind)
}

/// What a statement over the unmasked rows failed with (`Told::said` already): DuckDB's own words only where they are
/// about the statement (a name it doesn't know, a word out of place), and of those the first line, since the columns
/// there are come after it, private ones too; never where they are about what it read, which the statement may have
/// changed first (`upper(email)`) or asked to be told (`error(email)`).
fn said_unmasked(e: anyhow::Error) -> anyhow::Error {
    let words = e.to_string();
    let kind = words.split_once(':').map(|(k, _)| k).filter(|k| k.ends_with(" Error") && k.len() < 40);
    match kind {
        Some(k) if about_the_statement(k) => anyhow!("{}", words.lines().next().unwrap_or("")),
        // (said without the row already: `without_the_row`)
        None => e,
        Some(k) => anyhow!("{}. What it is about isn't repeated here, since this reads values that may be for some people only", k),
    }
}

/// The columns a query gives, by DuckDB's `DESCRIBE`.
fn columns_of_query(conn: &Connection, told: &Told, sql: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("DESCRIBE {}", sql)).map_err(|e| told.said_making(e))?;
    let mut rows = stmt.query([]).map_err(|e| told.said_making(e))?;
    let mut cols = Vec::new();
    while let Some(row) = rows.next().map_err(|e| told.said(e))? {
        let name: String = row.get(0)?;
        cols.push(name);
    }
    Ok(cols)
}

// ---------------- builder (runs once at open) ----------------

struct Builder<'c> {
    conn: &'c Connection,
    has_json: bool,
    /// The `.duckdb` files attached, by alias, each as it was just before.
    attached: HashMap<String, Seen>,
    views: IndexMap<String, ViewInfo>,
    skipped: IndexMap<String, String>,
    unreadable: IndexMap<String, String>,
    /// The ontology folder as an absolute path, so view paths and the fence agree.
    root: PathBuf,
    told: Told,
    /// The files the local views read, one by one; the only ones queries may touch afterwards.
    files: std::collections::BTreeSet<String>,
    /// The patterns among them, each with the files it found.
    patterns: Vec<Pattern>,
    /// What the view being made now reads.
    reading: Reading,
    /// The files of the views that could not be made.
    unread: Vec<Seen>,
    /// The views that name their columns.
    watched: Vec<Watched>,
    /// Per entity whose rows are written in its file and hold a private value (`Ontology::written`), a table of them
    /// whole: its kinds' own are made from it, and it is dropped before the first question.
    passing: IndexMap<String, String>,
    /// The entity and the column of rows written in its file that are text here, numbers in them too (`inline_table`).
    texts: std::cell::RefCell<HashSet<(String, String)>>,
}

/// What one view reads: its files as they were before they were opened, and what its pattern passes over.
#[derive(Default)]
struct Reading {
    files: Vec<Seen>,
    passed: Vec<String>,
}

/// A file with its length and when it was last changed, or `None` for one that is not there.
#[derive(Clone, PartialEq)]
struct Seen(PathBuf, Option<(u64, Option<std::time::SystemTime>)>);

impl Seen {
    fn now(p: &Path) -> Seen {
        Seen(p.to_path_buf(), std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok())))
    }
}

/// A view that names its columns, so that one which comes to its file later is not in it. Only other columns are a
/// reason to open the database again: a file that gained rows is read through the same view.
struct Watched {
    /// `None` for a table of an attached `.duckdb` file: that file stays as it was attached, so a changed one is attached again.
    select: Option<String>,
    /// The columns the select gave.
    columns: Vec<String>,
    csv: bool,
    files: Mutex<Looked>,
}

/// The files of a `Watched` view as last looked at.
struct Looked {
    files: Vec<Seen>,
    /// How each csv file starts. One that starts as before has its columns as before, and DuckDB is not asked for
    /// them, which takes as long as half a question.
    starts: Vec<Option<Start>>,
    /// Went by that alone since DuckDB was last asked.
    unasked: bool,
}

/// The whole lines in a file's first 64 KB: how many bytes they are, and their hash.
#[derive(PartialEq)]
struct Start(u64, u64);

impl Start {
    /// `None` for a file that hasn't two whole lines there: its first line of names may be half written.
    fn of(p: &Path) -> Option<Start> {
        let bytes = Start::read(p, 64 * 1024)?;
        let end = bytes.iter().rposition(|b| *b == b'\n')? + 1;
        (bytes[..end].iter().filter(|b| **b == b'\n').count() > 1).then(|| Start::hashed(&bytes[..end]))
    }

    fn still(&self, p: &Path) -> bool {
        Start::read(p, self.0).is_some_and(|b| Start::hashed(&b) == *self)
    }

    fn read(p: &Path, upto: u64) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(p).ok()?.take(upto).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn hashed(bytes: &[u8]) -> Start {
        let mut h = std::hash::DefaultHasher::new();
        h.write(bytes);
        Start(bytes.len() as u64, h.finish())
    }
}

impl Looked {
    fn at(files: Vec<Seen>, csv: bool) -> Looked {
        let starts = files.iter().map(|f| csv.then(|| Start::of(&f.0)).flatten()).collect();
        Looked { files, starts, unasked: false }
    }
}

/// A path a source reads that may stand for other files later, with those it stood for when its view was made: a
/// pattern, a folder, and any path that could not be read then (none), which may be there at the next question.
struct Pattern {
    root: PathBuf,
    path: PathBuf,
    ext: &'static str,
    files: Vec<PathBuf>,
}

/// A file's path for DuckDB, which takes `*`, `?` and `[` in a path for a pattern: here they are letters of its name.
/// The `\\?\` Windows puts in front of a whole path is none: DuckDB goes down from there, so it stays as it is.
fn as_a_name(p: &str) -> String {
    let (front, rest) = match p.strip_prefix(r"\\?\") {
        Some(rest) => (r"\\?\", rest),
        None => ("", p),
    };
    format!("{}{}", front, rest.replace('[', "[[]").replace('*', "[*]").replace('?', "[?]"))
}

/// Does a statement name this view, as a word of its own?
fn names(sql: &str, view: &str) -> bool {
    let (sql, view) = (sql.to_lowercase(), view.to_lowercase());
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    sql.match_indices(&view).any(|(i, m)| !word(sql[..i].chars().next_back()) && !word(sql[i + m.len()..].chars().next()))
}

impl<'c> Builder<'c> {
    /// Where a path really is, when it may be read and is there. One that isn't is looked for again at every question
    /// (`Db::current`): a file that was away for a moment, as while a nightly job writes it anew, has its view again once it is back.
    fn fence(&mut self, src: &SourceDef, p: &Path, ext: &'static str) -> Result<crate::sources::Fenced> {
        crate::sources::fence(&self.root, p).map_err(|why| {
            self.patterns.push(Pattern { root: self.root.clone(), path: p.to_path_buf(), ext, files: Vec::new() });
            anyhow!("{}", crate::sources::unfenced_words(&src.connection, &why).unwrap_or_else(|| format!("not found: {}", p.display())))
        })
    }

    /// The files a view may read: each where it really is, when that is inside the space's folder or a
    /// `--data-dir`, under no name that starts with a dot, and the file is there; only then is it let
    /// through the fence, and nothing beside it. A path that leaves the folder (`..`, a link, an absolute
    /// path), a hidden one or a file that is not there lets nothing in, and the view is skipped with why.
    /// A pattern is given to DuckDB as the files it finds, never as it stands.
    /// Back come the files as a function that reads them takes them, and the path as it was written, to show.
    fn fenced(&mut self, src: &SourceDef, p: &Path, ext: &'static str) -> Result<(String, String)> {
        let f = self.fence(src, p, ext)?;
        let found = crate::sources::found(&self.root, &f, ext).map_err(|e| anyhow!("{}: {}", p.display(), e))?;
        let passed = found.passed_words(&src.connection, &p.strip_prefix(&self.root).unwrap_or(p).display().to_string());
        let files = found.files;
        if f.pattern.is_some() || f.path.is_dir() {
            self.patterns.push(Pattern { root: self.root.clone(), path: p.to_path_buf(), ext, files: files.clone() });
        }
        if files.is_empty() {
            bail!("not found: {} ({})", p.display(), passed.unwrap_or_else(|| "a file or a folder whose name starts with a dot is passed over".into()));
        }
        self.reading.passed.extend(passed);
        self.reading.files.extend(files.iter().map(|f| Seen::now(f)));
        // (let in by both spellings: DuckDB asks for the one it is given, then for the one it found)
        let named: Vec<String> = files.iter().map(|f| as_a_name(&f.display().to_string())).collect();
        self.files.extend(files.iter().map(|f| f.display().to_string()).chain(named.iter().cloned()));
        let listed = match &named[..] {
            [one] => lit(one),
            many => format!("[{}]", many.iter().map(|f| lit(f)).collect::<Vec<_>>().join(", ")),
        };
        Ok((listed, lit(&f.path.display().to_string())))
    }

    fn exec(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql).map_err(|e| self.told.said_making(e)).with_context(|| self.told.making(sql))
    }

    /// `RAW_SCHEMA.name`: the same view, unmasked, in the raw schema.
    fn raw_name(view: &str) -> String {
        format!("{}.{}", ident(RAW_SCHEMA), ident(view))
    }

    /// The raw schema's copy of a view: every view has one, so a statement run with the raw
    /// schema first in the search path reads every entity unmasked and the ontology tables as they are.
    fn raw_view(&self, view: &str, select: &str) -> Result<()> {
        self.exec(&format!("CREATE VIEW {} AS {}", Self::raw_name(view), select))
    }


    fn attach(&mut self, alias: &str, target: &str, options: &str) -> Result<()> {
        if let Some(seen) = self.attached.get(alias) {
            self.reading.files.push(seen.clone());
            return Ok(());
        }
        let seen = Seen::now(Path::new(target));
        self.reading.files.push(seen.clone());
        let opts = if options.is_empty() { "READ_ONLY".to_string() } else { format!("{}, READ_ONLY", options) };
        self.conn
            .execute_batch(&format!("ATTACH {} AS {} ({});", lit(target), ident(alias), opts))
            .map_err(|e| anyhow!("could not attach {}: {}", alias, e))?;
        self.attached.insert(alias.to_string(), seen);
        Ok(())
    }


    /// A FROM-able expression for one table of one source, attaching or loading what it needs; and the same to
    /// show, with a pattern as it was written instead of the files it stands for.
    fn table_ref(&mut self, root: &Path, src: &SourceDef, table: &str) -> Result<(String, String)> {
        let kind = src.kind.to_ascii_lowercase();
        match kind.as_str() {
            "csv" => {
                let (files, shown) = self.fenced(src, &file_in(root, src.path.as_ref(), table, "csv"), "csv")?;
                Ok((format!("read_csv({}, header = true)", files), format!("read_csv({}, header = true)", shown)))
            }
            "parquet" => {
                let (files, shown) = self.fenced(src, &file_in(root, src.path.as_ref(), table, "parquet"), "parquet")?;
                Ok((format!("read_parquet({})", files), format!("read_parquet({})", shown)))
            }
            "duckdb" => {
                let Some(file) = src.path.as_ref() else { bail!("source `{}` (duckdb) needs `path: <file>.duckdb`", src.connection) };
                let path = root.join(file);
                let f = self.fence(src, &path, "duckdb")?;
                if f.pattern.is_some() || !f.path.is_file() {
                    self.reading.files.push(Seen::now(&f.path));
                    bail!("source `{}` (duckdb) needs `path:` to name one file, and {} isn't one", src.connection, path.display());
                }
                self.files.insert(f.path.display().to_string());
                let alias = alias_for(&src.connection);
                self.attach(&alias, &f.path.display().to_string(), "")?;
                let mut parts: Vec<&str> = vec![alias.as_str()];
                parts.extend(table.split('.'));
                Ok((dotted(&parts), dotted(&parts)))
            }
            "postgres" | "s3" | "httpfs" => bail!(
                "source `{}` ({}) is remote: the SQL door reads only local csv, parquet and duckdb files so the fence always holds; agents query it with their own connector",
                src.connection, kind
            ),
            other => bail!("kind `{}` is not readable here; agents query it with their own connector", other),
        }
    }

    fn columns_of(&self, view: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(&format!("DESCRIBE {}", ident(view)))?;
        let mut rows = stmt.query([])?;
        let mut cols = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            cols.push(name);
        }
        Ok(cols)
    }

    fn free_view_name(&self, wanted: &str) -> Result<String> {
        if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(wanted)) {
            bail!("`{}` is the name of an ontology table, so it gets no view", wanted);
        }
        if self.views.values().any(|v| v.view.eq_ignore_ascii_case(wanted)) {
            bail!("a view named `{}` already exists", wanted);
        }
        Ok(wanted.to_string())
    }

    fn select_for(&mut self, root: &Path, src: &SourceDef, table: &str, columns: &IndexMap<String, String>) -> Result<(String, String)> {
        let (from, shown) = self.table_ref(root, src, table)?;
        let renames: Vec<String> = columns
            .iter()
            .filter(|(prop, col)| !prop.eq_ignore_ascii_case(col))
            .map(|(prop, col)| format!("{} AS {}", ident(col), ident(prop)))
            .collect();
        if renames.is_empty() {
            return Ok((format!("SELECT * FROM {}", from), shown));
        }
        // a column of the table's own by the name of a field that is read from another gives way to it, as in
        // `binding_select`: beside it DuckDB would call it `email_1`
        let there = self.query_columns(&format!("SELECT * FROM {}", from))?;
        let has = |c: &str| there.iter().any(|x| x.eq_ignore_ascii_case(c));
        let out: Vec<String> = columns
            .iter()
            .filter(|(prop, col)| has(prop) && has(col) && !columns.values().any(|c| c.eq_ignore_ascii_case(prop)))
            .map(|(prop, _)| ident(prop))
            .collect();
        let star = if out.is_empty() { "*".to_string() } else { format!("* EXCLUDE ({})", out.join(", ")) };
        Ok((format!("SELECT {} RENAME ({}) FROM {}", star, renames.join(", "), from), shown))
    }

    /// Is a field of this entity or link masked, or left out for who reads this space?
    fn is_guarded(&self, ont: &Ontology, name: &str) -> bool {
        ont.hidden_columns.get(name).is_some_and(|h| !h.is_empty()) || !crate::data::masked_in(ont, name).is_empty()
    }

    /// A view's select as the SQL door shows it, and as Lorefile's own reads have it: each personal or restricted
    /// field's values masked in the first (null kept null), the columns that hold a private field (format 5 spec,
    /// B5; `Ontology::hidden_columns`, set by the public view) in neither. Where there is such a field, both name
    /// the columns there are and never say `*`: one that comes to the file later, which may be that field's, is in
    /// neither until the database is opened again with it (`Watched`). And the view's text, which DuckDB's catalogue
    /// hands back, never names a hidden column, as `EXCLUDE (<field>)` would (S2). Else both are the select itself.
    /// `columns` are the select's, where they are known already.
    fn guarded(&self, ont: &Ontology, name: &str, select: &str, columns: Option<&[String]>) -> Result<(String, String)> {
        if !self.is_guarded(ont, name) {
            return Ok((select.to_string(), select.to_string()));
        }
        let declared: Vec<&String> = match ont.types.get(name) {
            Some(t) => t.properties.keys().collect(),
            None => ont.relationship(name).iter().flat_map(|r| r.properties.keys()).collect(),
        };
        // (`email_1`, unless it is a field too, is what DuckDB calls a file's second column `email`)
        let holds = |fields: &[String], c: &str| {
            let first = c.rsplit_once('_').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|(f, _)| f).filter(|_| !declared.iter().any(|d| d.eq_ignore_ascii_case(c)));
            fields.iter().any(|f| f.eq_ignore_ascii_case(c) || first.is_some_and(|x| f.eq_ignore_ascii_case(x)))
        };
        let masked = crate::data::masked_in(ont, name);
        let hidden = ont.hidden_columns.get(name).map_or(&[][..], |h| h);
        let cols = columns.map_or_else(|| self.query_columns(select), |c| Ok(c.to_vec()))?;
        let kept: Vec<&String> = cols.iter().filter(|c| !holds(hidden, c)).collect();
        if kept.is_empty() {
            let nothing = format!("SELECT NULL AS {} FROM ({}) WHERE false", ident("_"), select);
            return Ok((nothing.clone(), nothing));
        }
        let plain: Vec<String> = kept.iter().map(|c| ident(c)).collect();
        let shown: Vec<String> = kept
            .iter()
            .map(|c| if holds(&masked, c) { format!("CASE WHEN {} IS NULL THEN NULL ELSE {} END AS {}", ident(c), lit(crate::data::MASKED), ident(c)) } else { ident(c) })
            .collect();
        Ok((format!("SELECT {} FROM ({})", shown.join(", "), select), format!("SELECT {} FROM ({})", plain.join(", "), select)))
    }

    /// The file a view reads is looked at again on every question: for a view that names its columns, and for one
    /// whose rows are in such a view of a parent. Back come its columns, which the view is made with: one that comes
    /// in between is in neither, and the database is opened again for it.
    fn watch(&mut self, src: &SourceDef, select: &str) -> Result<Vec<String>> {
        let (attached, csv) = (src.kind.eq_ignore_ascii_case("duckdb"), src.kind.eq_ignore_ascii_case("csv"));
        let files = Mutex::new(Looked::at(self.reading.files.clone(), csv));
        let columns = self.query_columns(select)?;
        self.watched.push(Watched { select: (!attached).then(|| select.to_string()), columns: columns.clone(), csv, files });
        Ok(columns)
    }

    /// The columns a query gives, by DuckDB's `DESCRIBE`.
    fn query_columns(&self, sql: &str) -> Result<Vec<String>> {
        columns_of_query(self.conn, &self.told, sql)
    }

    /// A binding that keeps only some rows (`filter:`), converts a column (`convert:`) or reads a
    /// path inside a JSON column (`metadata.plan`), format 4: the select that does it over the
    /// table's own columns. Any other binding: `select_for`'s renames.
    fn binding_select(&mut self, root: &Path, src: &SourceDef, b: &crate::schema::TypeSource, dates: &[String]) -> Result<(String, String)> {
        use crate::schema::{Convert, TypeSource};
        let plain = b.filter.is_empty() && b.convert.is_empty() && !b.columns.values().any(|c| TypeSource::path_of(c).is_some());
        if plain {
            return self.select_for(root, src, &b.table, &b.columns);
        }
        let (from, shown) = self.table_ref(root, src, &b.table)?;
        let raw = self.query_columns(&format!("SELECT * FROM {}", from))?;
        let actual = |c: &str| raw.iter().find(|r| r.eq_ignore_ascii_case(c)).cloned();
        let read = |c: &str| -> Option<String> {
            if let Some(a) = actual(c) {
                return Some(ident(&a));
            }
            let (head, path) = TypeSource::path_of(c)?;
            let h = actual(head)?;
            Some(format!("json_extract_string(TRY_CAST({} AS JSON), {})", ident(&h), lit(&format!("$.{}", path))))
        };
        let mut fields: Vec<String> = b.columns.keys().cloned().collect();
        for f in b.convert.keys() {
            if !fields.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                fields.push(f.clone());
            }
        }
        let (mut exclude, mut exprs): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for f in &fields {
            let col = b.columns.get(f).cloned().unwrap_or_else(|| f.clone());
            let Some(mut e) = read(&col) else { continue };
            if let Some(c) = b.convert.get(f) {
                e = match c {
                    Convert::Word(w) if w == "cents" => format!("(TRY_CAST({} AS DOUBLE) / 100)", e),
                    Convert::Word(w) if w == "unix_seconds" => format!("to_timestamp(TRY_CAST({} AS DOUBLE))", e),
                    Convert::Word(w) if w == "unix_millis" => format!("to_timestamp(TRY_CAST({} AS DOUBLE) / 1000)", e),
                    _ => e,
                };
                // a time read into a `date` field is that date (in UTC)
                if matches!(c, Convert::Word(w) if w.starts_with("unix_")) && dates.iter().any(|d| d.eq_ignore_ascii_case(f)) {
                    e = format!("CAST(timezone('UTC', {}) AS DATE)", e);
                }
                e = match c {
                    Convert::Divide { divide_by } if Convert::divisor_ok(*divide_by) => format!("(TRY_CAST({} AS DOUBLE) / {})", e, divide_by),
                    // a divisor that is no finite number above 0 (E035): null, as `check` reads it
                    Convert::Divide { .. } => "CAST(NULL AS DOUBLE)".to_string(),
                    _ => e,
                };
            }
            // the column it replaces, and one already named as the field, give way to it
            for a in [actual(&col), actual(f)].into_iter().flatten() {
                if !exclude.contains(&a) {
                    exclude.push(a);
                }
            }
            exprs.push(format!("{} AS {}", e, ident(f)));
        }
        let star = if exclude.is_empty() { "*".to_string() } else { format!("* EXCLUDE ({})", exclude.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")) };
        let mut select = format!("SELECT {}{} FROM {}", star, exprs.iter().map(|e| format!(", {}", e)).collect::<String>(), from);
        let conds: Vec<String> = b
            .filter
            .iter()
            .filter_map(|(c, vs)| {
                let vals: Vec<String> = vs.all().iter().map(|v| lit(&crate::data::yaml_text(v).to_lowercase())).collect();
                read(c).map(|e| format!("lower(CAST({} AS VARCHAR)) IN ({})", e, vals.join(", ")))
            })
            .collect();
        // a filter on a column the table hasn't keeps no row, never every row
        if conds.len() < b.filter.len() {
            select.push_str(" WHERE false");
        } else if !conds.is_empty() {
            select.push_str(&format!(" WHERE {}", conds.join(" AND ")));
        }
        Ok((select, shown))
    }

    fn type_view(&mut self, ont: &Ontology, t: &TypeDef) -> Result<()> {
        // `rows: kinds` (format 4): its kinds' views, one after the other, by column name
        if t.rows_are_kinds() {
            let kinds: Vec<&TypeDef> = ont.types.values().filter(|k| k.parent.as_deref() == Some(t.name.as_str()) && !k.is_where_kind()).collect();
            let mut parts: Vec<String> = Vec::new();
            let mut raw_parts: Vec<String> = Vec::new();
            let mut passed: Vec<String> = Vec::new();
            for k in kinds {
                match self.views.get(&k.name) {
                    Some(v) => {
                        passed.extend(v.passed.iter().cloned());
                        parts.push(format!("SELECT * FROM {}", ident(&v.view)));
                        raw_parts.push(format!("SELECT * FROM {}", Self::raw_name(&v.view)));
                    }
                    None => {
                        if let Some(kind) = self.unreadable.get(&k.name).cloned() {
                            self.unreadable.insert(t.name.clone(), kind);
                            return Ok(());
                        }
                    }
                }
            }
            if parts.is_empty() {
                return Ok(());
            }
            let view = self.free_view_name(&t.name)?;
            let (parts, raw_parts) = (parts.join(" UNION ALL BY NAME "), raw_parts.join(" UNION ALL BY NAME "));
            let known = if self.is_guarded(ont, &t.name) { Some(self.query_columns(&raw_parts)?) } else { None };
            let (shown, _) = self.guarded(ont, &t.name, &parts, known.as_deref())?;
            let (_, raw) = self.guarded(ont, &t.name, &raw_parts, known.as_deref())?;
            self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
            self.raw_view(&view, &raw)?;
            let columns = self.columns_of(&view)?;
            self.views.insert(t.name.clone(), ViewInfo { view, source: "its kinds' rows".into(), columns, raw: None, passed, whole: known.map(|c| (raw_parts, c)) });
            return Ok(());
        }
        // a kind that picks its parent's rows: a view over the parent's view, structured `where`
        // only (identifiers and literals quoted), built before the fence like every view
        if t.is_where_kind() {
            let Some(base) = t.rows_of.as_ref() else { return Ok(()) };
            let Some(parent_view) = self.views.get(base).map(|v| (v.view.clone(), v.source.clone(), v.passed.clone(), v.whole.clone())) else {
                if let Some(k) = self.unreadable.get(base).cloned() {
                    self.unreadable.insert(t.name.clone(), k);
                }
                return Ok(());
            };
            let conds: Vec<String> = t
                .where_all
                .iter()
                .map(|(f, vs)| {
                    let text = self.texts.borrow().contains(&(base.clone(), f.to_lowercase()));
                    let vals: Vec<String> = vs.iter().map(|v| match v {
                        serde_yaml::Value::String(x) => lit(x),
                        v if text => text_lit(v),
                        serde_yaml::Value::Bool(b) => b.to_string(),
                        serde_yaml::Value::Number(n) => n.to_string(),
                        other => lit(serde_yaml::to_string(other).unwrap_or_default().trim()),
                    }).collect();
                    if vals.len() == 1 { format!("{} = {}", ident(f), vals[0]) } else { format!("{} IN ({})", ident(f), vals.join(", ")) }
                })
                .collect();
            let view = self.free_view_name(&t.name)?;
            // (picked by the values themselves, then masked by what this kind shows: its parent's view masks what any
            // of its kinds marks)
            let (from, known) = parent_view.3.map_or_else(|| (Self::raw_name(&parent_view.0), None), |(s, c)| (format!("({})", s), Some(c)));
            let (mut shown, mut raw) = self.guarded(ont, &t.name, &format!("SELECT * FROM {} WHERE {}", from, conds.join(" AND ")), known.as_deref())?;
            if self.passing.contains_key(base) {
                // (a table of its own rows and, of those, what it shows: the one they come from is gone before a question)
                self.exec(&format!("CREATE TABLE {} AS {}", Self::raw_name(&view), raw))?;
                let select = format!("SELECT * FROM {}", Self::raw_name(&view));
                let cols = self.query_columns(&select)?;
                (shown, raw) = self.guarded(ont, &t.name, &select, Some(&cols))?;
            } else {
                self.raw_view(&view, &raw)?;
            }
            self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
            let columns = self.columns_of(&view)?;
            self.views.insert(t.name.clone(), ViewInfo { view, source: parent_view.1, columns, raw: (shown != raw).then_some(raw), passed: parent_view.2, whole: None });
            return Ok(());
        }
        // rows are read through the sample when there is one (format 3), else the source
        // never through a place for files (0.4.17, W174): its files are not rows
        if let Some(b) = crate::references::rows_binding(ont, t) {
            let src = ont.sources.get(&b.connection).ok_or_else(|| anyhow!("unknown connection `{}`", b.connection))?;
            if !is_duck_kind(&src.kind) {
                self.unreadable.insert(t.name.clone(), src.kind.clone());
                return Ok(());
            }
            let view = self.free_view_name(&t.name)?;
            let root = self.root.clone();
            let b = b.clone();
            let dates: Vec<String> = t.properties.iter().filter(|(_, p)| p.normalize().kind == "date").map(|(n, _)| n.clone()).collect();
            let (select, from) = self.binding_select(&root, src, &b, &dates)?;
            let mut known = None;
            if self.is_guarded(ont, &t.name) || ont.ancestors(&t.name).iter().any(|a| ont.types.get(a).is_some_and(|p| p.rows_are_kinds()) && self.is_guarded(ont, a)) {
                known = Some(self.watch(src, &select)?);
            }
            let (shown, raw) = self.guarded(ont, &t.name, &select, known.as_deref())?;
            self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
            self.raw_view(&view, &raw)?;
            let columns = self.columns_of(&view)?;
            let passed = std::mem::take(&mut self.reading.passed);
            self.views.insert(t.name.clone(), ViewInfo { view, source: from, columns, raw: (shown != raw).then_some(raw), passed, whole: known.map(|c| (select, c)) });
            return Ok(());
        }
        if t.instances.is_empty() {
            return Ok(()); // a concept with no rows
        }
        // inline rows: the table lives in the raw schema and the view the door shows masks it
        let view = self.free_view_name(&t.name)?;
        let cols = self.inline_table(&Self::raw_name(&view), t, &t.instances)?;
        let select = format!("SELECT * FROM {}", Self::raw_name(&view));
        let (shown, raw) = self.guarded(ont, &t.name, &select, Some(&cols))?;
        self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
        let columns = self.columns_of(&view)?;
        let mut whole = self.is_guarded(ont, &t.name).then_some((select, cols));
        if let Some(written) = ont.written.get(&t.name) {
            // (a name nothing of the space has: an entity may be called `Client as written`)
            let mut own = format!("{} as written", view);
            while ont.types.keys().chain(ont.relationships.iter().map(|r| &r.name)).any(|n| n.eq_ignore_ascii_case(&own)) {
                own.push('_');
            }
            let table = Self::raw_name(&own);
            self.passing.insert(t.name.clone(), table.clone());
            whole = Some((format!("SELECT * FROM {}", table), self.inline_table(&table, t, written)?));
        }
        self.views.insert(t.name.clone(), ViewInfo { view, source: format!("inline instances in {}", t.file), columns, raw: (shown != raw).then_some(raw), passed: Vec::new(), whole });
        Ok(())
    }

    /// A table of rows written in an entity's file; back come its columns, as DuckDB calls them (of `amount` and
    /// `Amount` the second is `Amount_1`).
    fn inline_table(&self, table: &str, t: &TypeDef, written: &[IndexMap<String, serde_yaml::Value>]) -> Result<Vec<String>> {
        let mut cols: Vec<String> = t.properties.keys().cloned().collect();
        for inst in written {
            for k in inst.keys() {
                if !cols.iter().any(|c| c == k) {
                    cols.push(k.clone());
                }
            }
        }
        let make = |cell: &dyn Fn(usize, &serde_yaml::Value) -> String| {
            let rows: Vec<String> = written.iter().map(|inst| format!("({})", cols.iter().enumerate().map(|(i, c)| inst.get(c).map(|v| cell(i, v)).unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join(", "))).collect();
            self.exec(&format!("CREATE TABLE {} AS SELECT * FROM (VALUES {}) AS t({})", table, rows.join(", "), cols.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")))
        };
        // DuckDB gives a column one type, and refuses 1000 beside "on request": such a column is text then, all of it.
        // Each is asked about by itself, so one it takes (5 beside "6") stays what it is where no other is refused
        make(&|_, v| yaml_lit(v)).or_else(|first| {
            let refused = |c: &String| {
                let cells: Vec<&serde_yaml::Value> = written.iter().filter_map(|inst| inst.get(c)).collect();
                let sorts: HashSet<u8> = cells.iter().map(|v| cell_sort(v)).filter(|s| *s > 0).collect();
                let alone = || self.exec(&format!("CREATE TABLE {} AS SELECT * FROM (VALUES {})", table, cells.iter().map(|v| format!("({})", yaml_lit(v))).collect::<Vec<_>>().join(", ")));
                (sorts.len() > 1 || sorts.contains(&NO_NUMBER)) && alone().and_then(|_| self.exec(&format!("DROP TABLE {}", table))).is_err()
            };
            let mixed: Vec<bool> = cols.iter().map(refused).collect();
            if !mixed.contains(&true) {
                return Err(first);
            }
            self.texts.borrow_mut().extend(cols.iter().zip(&mixed).filter(|(_, m)| **m).map(|(c, _)| (t.name.clone(), c.to_lowercase())));
            make(&|i, v| if mixed[i] { text_lit(v) } else { yaml_lit(v) })
        })?;
        self.query_columns(&format!("SELECT * FROM {}", table))
    }

    fn rel_view(&mut self, ont: &Ontology, rel: &Relationship) -> Result<()> {
        let Some(b) = &rel.source else { return Ok(()) };
        let src = ont.sources.get(&b.connection).ok_or_else(|| anyhow!("unknown connection `{}`", b.connection))?;
        if !is_duck_kind(&src.kind) {
            self.unreadable.insert(rel.qualified(), src.kind.clone());
            return Ok(());
        }
        let view = self.free_view_name(&rel.name).or_else(|_| self.free_view_name(&format!("{}_{}", rel.from, rel.name)))?;
        let root = self.root.clone();
        let (select, from) = self.select_for(&root, src, &b.table, &b.columns)?;
        let columns = if self.is_guarded(ont, &rel.qualified()) { Some(self.watch(src, &select)?) } else { None };
        let (shown, raw) = self.guarded(ont, &rel.qualified(), &select, columns.as_deref())?;
        self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
        self.raw_view(&view, &raw)?;
        let columns = self.columns_of(&view)?;
        let passed = std::mem::take(&mut self.reading.passed);
        self.views.insert(rel.qualified(), ViewInfo { view, source: from, columns, raw: (shown != raw).then_some(raw), passed, whole: None });
        Ok(())
    }

    fn json_type(&self) -> &'static str {
        if self.has_json { "JSON" } else { "VARCHAR" }
    }

    fn json_lit(&self, v: &Json) -> String {
        let l = lit(&v.to_string());
        if self.has_json { format!("{}::JSON", l) } else { l }
    }

    fn insert_rows(&self, table: &str, rows: Vec<String>) -> Result<()> {
        for chunk in rows.chunks(500) {
            self.exec(&format!("INSERT INTO {} VALUES {};", table, chunk.join(", ")))?;
        }
        Ok(())
    }

    /// The ontology itself as tables, so SQL can join rules to rows. Each text is written as the
    /// caller reads it (`Ontology::seen`): on a caller's public view, a private name a shown
    /// description mentions is `(private)` in the table already, so no query can match it, count it
    /// or hand it back reshaped (the re-check of 0.4.2, R3). The whole space's tables are as written.
    fn ontology_tables(&self, ont: &Ontology) -> Result<()> {
        let lit = |s: &str| self::lit(&ont.seen(s));
        let lit_opt = |s: &str| self::lit_opt(&ont.seen(s));
        let lit_list = |v: &[String]| self::lit_list(&v.iter().map(|x| ont.seen(x).into_owned()).collect::<Vec<_>>());
        let json_lit = |v: &Json| self.json_lit(&seen_json(ont, v.clone()));
        let j = self.json_type();
        self.exec(&format!(
            "CREATE TABLE nodes (name VARCHAR, kind VARCHAR, domain VARCHAR, description VARCHAR, key_property VARCHAR, owner VARCHAR, tags VARCHAR[], connection VARCHAR, source_kind VARCHAR, source_table VARCHAR, readable_here BOOLEAN, inline_rows INTEGER, view_name VARCHAR, file VARCHAR, properties {j}, extends VARCHAR);
             CREATE TABLE properties (type_name VARCHAR, name VARCHAR, kind VARCHAR, is_key BOOLEAN, required BOOLEAN, description VARCHAR, unit VARCHAR, allowed_values {j}, column_name VARCHAR, inherited_from VARCHAR);
             CREATE TABLE edges (relationship VARCHAR, qualified VARCHAR, from_type VARCHAR, to_type VARCHAR, cardinality VARCHAR, description VARCHAR, connection VARCHAR, source_kind VARCHAR, source_table VARCHAR, from_key VARCHAR, to_key VARCHAR, view_name VARCHAR, file VARCHAR, properties {j});
             CREATE TABLE constraints (id VARCHAR, name VARCHAR, applies_to VARCHAR, applies_to_kind VARCHAR, rule VARCHAR, severity VARCHAR, rationale VARCHAR, description VARCHAR, owner VARCHAR, tags VARCHAR[], sql VARCHAR, file VARCHAR);
             CREATE TABLE actions (name VARCHAR, description VARCHAR, inputs {j}, effects {j}, checks VARCHAR[], requires_approval_from VARCHAR, side_effects VARCHAR, tags VARCHAR[], file VARCHAR);
             CREATE TABLE sources (connection VARCHAR, kind VARCHAR, path VARCHAR, description VARCHAR, readable_here BOOLEAN, config {j}, file VARCHAR, server VARCHAR, owner VARCHAR, authority VARCHAR, sensitivity VARCHAR, retention VARCHAR);
             CREATE TABLE decisions (on_kind VARCHAR, on_name VARCHAR, definition VARCHAR, id VARCHAR, decided_by VARCHAR, decided_at VARCHAR, status VARCHAR, statement VARCHAR, source_kind VARCHAR, source_ref VARCHAR, source_link VARCHAR, sources {j}, supersedes VARCHAR, file VARCHAR);"
        ))?;
        // every decision behind a definition (format 4): what a decision log reads as a view
        let decisions: Vec<String> = crate::decisions::all(ont)
            .iter()
            .map(|d| {
                // never a link or a path that holds a secret (0.4.17)
                let shown: Vec<crate::schema::DecisionSource> = d.sources.iter().map(crate::references::shown_source).collect();
                let first = shown.first();
                format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(d.on),
                    lit(&d.name),
                    lit(&d.open),
                    lit_opt(d.id.as_deref().unwrap_or("")),
                    lit(&d.by),
                    lit_opt(&d.at),
                    lit(&d.status),
                    lit(&d.statement),
                    lit_opt(first.map(|s| s.kind.as_str()).unwrap_or("")),
                    lit_opt(first.and_then(|s| s.reference.as_deref()).unwrap_or("")),
                    lit_opt(first.and_then(|s| s.link.as_deref()).unwrap_or("")),
                    json_lit(&serde_json::to_value(&shown).unwrap_or(Json::Null)),
                    lit_opt(d.supersedes.as_deref().unwrap_or("")),
                    lit(&d.file),
                )
            })
            .collect();
        self.insert_rows("decisions", decisions)?;

        let mut nodes = Vec::new();
        let mut props = Vec::new();
        for t in ont.types.values() {
            let (conn, skind, stable) = match &t.source {
                Some(s) => (lit(&s.connection), lit_opt(&ont.sources.get(&s.connection).map(|x| x.kind.clone()).unwrap_or_default()), lit(&s.table)),
                None => ("NULL".into(), "NULL".into(), "NULL".into()),
            };
            let view = self.views.get(&t.name);
            let readable = view.is_some() || !t.instances.is_empty();
            let plist: Vec<Json> = t
                .properties
                .iter()
                .map(|(n, p)| {
                    let p = p.normalize();
                    let mut j = json!({ "name": n, "type": p.kind });
                    if p.key { j["key"] = json!(true); }
                    if !p.description.is_empty() { j["description"] = json!(p.description); }
                    if !p.values.is_empty() { j["values"] = serde_json::to_value(&p.values).unwrap_or(Json::Null); }
                    if let Some(u) = &p.unit { j["unit"] = json!(u); }
                    j
                })
                .collect();
            nodes.push(format!(
                "({}, 'type', {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                lit(&t.name),
                lit_opt(&ont.domain_of(&t.name).unwrap_or_default()),
                lit(t.description.trim()),
                lit_opt(&t.key_property().unwrap_or_default()),
                lit_opt(&t.owner),
                lit_list(&t.tags),
                conn,
                skind,
                stable,
                readable,
                t.instances.len(),
                view.map(|v| lit(&v.view)).unwrap_or_else(|| "NULL".into()),
                lit(&t.file),
                json_lit(&Json::Array(plist)),
                t.parent.as_deref().map(lit).unwrap_or_else(|| "NULL".into()),
            ));
            for (n, p) in &t.properties {
                let p = p.normalize();
                let col = t.source.as_ref().and_then(|s| s.columns.get(n)).cloned().unwrap_or_else(|| n.clone());
                props.push(format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(&t.name),
                    lit(n),
                    lit(&p.kind),
                    p.key,
                    p.required,
                    lit(&p.description),
                    p.unit.as_deref().map(lit).unwrap_or_else(|| "NULL".into()),
                    if p.values.is_empty() { "NULL".into() } else { json_lit(&serde_json::to_value(&p.values).unwrap_or(Json::Null)) },
                    lit(&col),
                    t.inherited.get(n).map(|x| lit(x)).unwrap_or_else(|| "NULL".into()),
                ));
            }
        }
        self.insert_rows("nodes", nodes)?;
        self.insert_rows("properties", props)?;

        let edges: Vec<String> = ont
            .relationships
            .iter()
            .map(|r| {
                let (conn, skind, stable, fk, tk) = match &r.source {
                    Some(s) => (
                        lit(&s.connection),
                        lit_opt(&ont.sources.get(&s.connection).map(|x| x.kind.clone()).unwrap_or_default()),
                        lit(&s.table),
                        lit(&s.from_key),
                        lit(&s.to_key),
                    ),
                    None => ("NULL".into(), "NULL".into(), "NULL".into(), "NULL".into(), "NULL".into()),
                };
                let plist: Vec<Json> = r.properties.iter().map(|(n, p)| json!({ "name": n, "type": p.kind })).collect();
                format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(&r.name),
                    lit(&r.qualified()),
                    lit(&r.from),
                    lit(&r.to),
                    lit_opt(&r.cardinality),
                    lit(r.description.trim()),
                    conn,
                    skind,
                    stable,
                    fk,
                    tk,
                    self.views.get(&r.qualified()).map(|v| lit(&v.view)).unwrap_or_else(|| "NULL".into()),
                    lit_opt(&r.file),
                    json_lit(&Json::Array(plist)),
                )
            })
            .collect();
        self.insert_rows("edges", edges)?;

        let constraints: Vec<String> = ont
            .constraints
            .values()
            .map(|c| {
                format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(&c.id),
                    lit(&c.name),
                    lit(&c.applies_to),
                    lit_opt(&ont.kind_of(&c.applies_to).map(|k| format!("{:?}", k).to_lowercase()).unwrap_or_default()),
                    lit(&c.rule),
                    lit(&c.severity.to_string()),
                    lit(c.rationale.trim()),
                    lit(c.description.trim()),
                    lit_opt(&c.owner),
                    lit_list(&c.tags),
                    c.sql.as_deref().map(lit).unwrap_or_else(|| "NULL".into()),
                    lit(&c.file),
                )
            })
            .collect();
        self.insert_rows("constraints", constraints)?;

        let actions: Vec<String> = ont
            .actions
            .values()
            .map(|a| {
                format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(&a.name),
                    lit(a.description.trim()),
                    json_lit(&serde_json::to_value(&a.inputs).unwrap_or(Json::Null)),
                    json_lit(&serde_json::to_value(&a.effects).unwrap_or(Json::Null)),
                    lit_list(&a.checks),
                    lit_opt(&a.requires_approval_from),
                    lit_opt(&a.side_effects),
                    lit_list(&a.tags),
                    lit(&a.file),
                )
            })
            .collect();
        self.insert_rows("actions", actions)?;

        let sources: Vec<String> = ont
            .sources
            .values()
            .map(|s| {
                // a setting's value that could be a secret is never in the table (screen-gaps batch 3)
                let opt = |v: &Option<String>| v.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(lit).unwrap_or_else(|| "NULL".into());
                format!(
                    "({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                    lit(&s.connection),
                    lit(&s.kind),
                    crate::sources::masked(&s.path).as_deref().map(lit).unwrap_or_else(|| "NULL".into()),
                    lit(s.description.trim()),
                    is_duck_kind(&s.kind),
                    json_lit(&Json::Object(crate::sources::safe_config(s))),
                    lit(&s.file),
                    opt(&crate::sources::masked(&s.server)),
                    opt(&s.owner),
                    opt(&s.authority.as_deref().map(|a| crate::sources::authority_of(a).map(|x| x.0.to_string()).unwrap_or_else(|| a.trim().to_string()))),
                    opt(&s.sensitivity.as_deref().map(|a| crate::sources::sensitivity_of(a).map(|x| x.0.to_string()).unwrap_or_else(|| a.trim().to_string()))),
                    opt(&s.retention),
                )
            })
            .collect();
        self.insert_rows("sources", sources)?;
        Ok(())
    }
}

/// A JSON value with each text in it as the caller reads it (`Ontology::seen`).
fn seen_json(ont: &Ontology, v: Json) -> Json {
    match v {
        Json::String(t) => Json::String(ont.seen(&t).into_owned()),
        Json::Array(a) => Json::Array(a.into_iter().map(|x| seen_json(ont, x)).collect()),
        Json::Object(o) => Json::Object(o.into_iter().map(|(k, x)| (k, seen_json(ont, x))).collect()),
        other => other,
    }
}

fn truncate_sql(sql: &str) -> String {
    let s: String = sql.chars().take(120).collect();
    if s.len() < sql.len() { format!("{}…", s) } else { s }
}

// ---------------- the open database ----------------

impl Db {
    /// Open an in-memory DuckDB, build one view per data-bound type and
    /// relationship (best effort; failures land in `skipped`), then load the
    /// ontology tables.
    pub fn open(ont: &Ontology) -> Result<Db> {
        let conn = Connection::open_in_memory().context("opening DuckDB")?;
        let has_json = conn.query_row("SELECT to_json(1)::VARCHAR", [], |_| Ok(())).is_ok();
        // the raw schema, and the connection that reads it first: Lorefile's own, set up before
        // the fence locks the configuration (the search path is this connection's alone)
        conn.execute_batch(&format!("CREATE SCHEMA {};", ident(RAW_SCHEMA))).map_err(|e| anyhow!("{}", e)).context("creating the raw schema")?;
        let raw_conn = conn.try_clone().map_err(|e| anyhow!("{}", e)).context("opening the raw connection")?;
        raw_conn
            .execute_batch(&format!("SET search_path = '{},main';", RAW_SCHEMA))
            .map_err(|e| anyhow!("{}", e))
            .context("setting the raw connection's search path")?;
        let root = std::fs::canonicalize(ont.rows_root()).unwrap_or_else(|_| ont.rows_root().to_path_buf());
        let told = Told::of(ont, &root);
        let mut b = Builder { conn: &conn, told, has_json, attached: HashMap::new(), views: IndexMap::new(), skipped: IndexMap::new(), unreadable: IndexMap::new(), root, files: Default::default(), patterns: Vec::new(), reading: Reading::default(), unread: Vec::new(), watched: Vec::new(), texts: Default::default(), passing: IndexMap::new() };
        // parents before kinds: a `where` kind's view reads its parent's
        let mut order: Vec<&TypeDef> = ont.types.values().filter(|t| !t.rows_are_kinds()).collect();
        order.sort_by_key(|t| ont.ancestors(&t.name).len());
        // a parent whose rows are its kinds' (format 4) after them, deepest first
        let mut unions: Vec<&TypeDef> = ont.types.values().filter(|t| t.rows_are_kinds()).collect();
        unions.sort_by_key(|t| std::cmp::Reverse(ont.ancestors(&t.name).len()));
        for t in order.into_iter().chain(unions) {
            b.reading = Reading::default();
            if let Err(e) = b.type_view(ont, t) {
                b.skipped.insert(t.name.clone(), b.told.short(&format!("{:#}", e)));
                b.unread.append(&mut b.reading.files);
            }
        }
        for r in &ont.relationships {
            if r.source.is_none() {
                continue;
            }
            b.reading = Reading::default();
            if let Err(e) = b.rel_view(ont, r) {
                b.skipped.insert(r.qualified(), b.told.short(&format!("{:#}", e)));
                b.unread.append(&mut b.reading.files);
            }
        }
        for table in b.passing.values() {
            b.exec(&format!("DROP TABLE IF EXISTS {}", table))?;
        }
        b.ontology_tables(ont)?;
        // The fence. Everything the views need is set up; from here on a query
        // may read only the files those views point at: no other file on the
        // machine, no extension install, no network. `lock_configuration` stops
        // a query from switching it back on. No fence, no database: fail closed.
        let files: Vec<String> = b.files.iter().cloned().collect();
        let sql = format!("SET allowed_paths = {}; SET enable_external_access = false; SET lock_configuration = true;", lit_list(&files));
        conn.execute_batch(&sql).map_err(|e| anyhow!("DuckDB could not be fenced to the data files, so no SQL door was opened: {}", e))?;
        let fenced = true;
        let (views, skipped, unreadable, patterns, unread, watched, told) = (b.views, b.skipped, b.unreadable, b.patterns, b.unread, b.watched, b.told);
        let picks_by_hidden = ont.types.values().any(|t| t.is_where_kind() && t.where_all.keys().any(|f| ont.picks_by_hidden(t, f)));
        Ok(Db { picks_by_hidden, conn: Mutex::new(conn), raw_conn: Mutex::new(raw_conn), fenced, views, skipped, unreadable, patterns, unread, watched, told, failed: AtomicBool::new(false), has_json })
    }

    /// Whether every pattern still stands for the files its view reads, a path that wasn't there still isn't, and the
    /// files of a view that could not be made are as they were. One that came or went since is in none of the views,
    /// and one that was half written then may be whole now: the database is opened again. So it is when a file whose view names its columns has others now.
    pub fn current(&self) -> bool {
        let failed = self.failed.swap(false, Ordering::Relaxed);
        self.unread.iter().all(|s| Seen::now(&s.0) == *s)
            && self.watched.iter().all(|w| self.still(w, failed))
            && self.patterns.iter().all(|p| crate::sources::fence(&p.root, &p.path).ok().and_then(|f| crate::sources::found(&p.root, &f, p.ext).ok()).unwrap_or_default().files == p.files)
    }

    /// Whether a view that names its columns still has those of its file. One that did not change costs a look at its
    /// length and its time, a csv file that only gained rows one at its first lines too; DuckDB is asked for the
    /// columns of any other, and, once a statement `failed`, of one that went by its first lines alone.
    fn still(&self, w: &Watched, failed: bool) -> bool {
        let mut was = w.files.lock().unwrap_or_else(|e| e.into_inner());
        let now: Vec<Seen> = was.files.iter().map(|s| Seen::now(&s.0)).collect();
        let doubt = failed && was.unasked;
        if now == was.files && !doubt {
            return true;
        }
        if !doubt && now.iter().zip(&was.files).zip(&was.starts).all(|((n, f), s)| n == f || s.as_ref().is_some_and(|s| s.still(&n.0))) {
            (was.files, was.unasked) = (now, true);
            return true;
        }
        let Some(sql) = &w.select else { return now == was.files };
        let looked = Looked::at(now, w.csv);
        let same = columns_of_query(&self.conn(), &self.told, sql).is_ok_and(|c| c == w.columns);
        if same {
            *was = looked;
        }
        same
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn version(&self) -> String {
        self.conn().version().unwrap_or_else(|_| "unknown".into())
    }

    /// The view for a type name or a `From.relationship` qualified name.
    pub fn view(&self, name: &str) -> Option<&ViewInfo> {
        self.views.get(name)
    }

    /// Why a type or relationship has no view, if it has none.
    pub fn view_error(&self, name: &str) -> Option<String> {
        if let Some(why) = self.skipped.get(name) {
            return Some(why.clone());
        }
        self.unreadable.get(name).map(|kind| {
            if crate::learn::is_from_user(kind) {
                format!("its rows arrive as a file a person gives the agent; the agent reads that file with its own tools, and Lorefile keeps only what {}'s columns mean", name)
            } else if kind.trim().eq_ignore_ascii_case("markdown") {
                format!("its rows are Markdown notes, read here with `instances` (type \"{}\"); SQL does not read notes in this release", name)
            } else {
                format!("kind `{}` is not readable here; agents query it with their own connector", kind)
            }
        })
    }

    /// (ontology name, view name, source) for everything SQL can see.
    pub fn views(&self) -> Vec<(String, String, String)> {
        self.views.iter().map(|(k, v)| (k.clone(), v.view.clone(), v.source.clone())).collect()
    }

    fn view_info(&self, name: &str) -> Result<&ViewInfo> {
        self.views.get(name).ok_or_else(|| match self.view_error(name) {
            Some(why) => anyhow!("{} is not readable here: {}", name, why),
            None => anyhow!("{} has no data binding DuckDB can read", name),
        })
    }

    /// Up to `limit` rows of a type or relationship view.
    pub fn rows(&self, name: &str, limit: usize) -> Result<Vec<Record>> {
        let v = self.view_info(name)?;
        Ok(self.select(&format!("SELECT * FROM {}", Self::read_from(v)), limit)?.rows)
    }

    /// What Lorefile's own reads select from: the unmasked select when the view masks, else the view.
    fn read_from(v: &ViewInfo) -> String {
        v.raw.as_ref().map(|r| format!("({})", r)).unwrap_or_else(|| ident(&v.view))
    }

    /// The first row whose key column (first of `key_cols` that exists) equals `key`, case-insensitively.
    pub fn find(&self, name: &str, key_cols: &[String], key: &str) -> Result<Option<Record>> {
        let v = self.view_info(name)?;
        for col in key_cols {
            let Some(actual) = v.columns.iter().find(|c| c.eq_ignore_ascii_case(col)) else { continue };
            let sql = format!("SELECT * FROM {} WHERE lower(CAST({} AS VARCHAR)) = lower({})", Self::read_from(v), ident(actual), lit(key));
            if let Some(rec) = self.select(&sql, 1)?.rows.into_iter().next() {
                return Ok(Some(rec));
            }
        }
        Ok(None)
    }

    pub fn count(&self, name: &str) -> Result<u64> {
        let v = self.view_info(name)?;
        let n: i64 = self.conn().query_row(&format!("SELECT count(*) FROM {}", ident(&v.view)), [], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// The public door: one read-only statement over the views, rows as JSON, capped at `MAX_ROWS`.
    pub fn query(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        let sql = check_read_only(sql)?;
        if self.picks_by_hidden {
            check_no_view_text(&sql)?;
        }
        let limit = if limit == 0 { MAX_ROWS } else { limit.min(MAX_ROWS) };
        let conn = self.conn();
        let mut r = self.select_on(&conn, &sql, limit)?;
        // only real failures are worth a warning; kinds DuckDB never reads are listed by `tables`
        for (name, why) in &self.skipped {
            r.warnings.push(format!("{} could not be attached: {}", name, why));
        }
        // and what a view it asks leaves out is said with its rows
        for (name, v) in self.views.iter().filter(|(_, v)| !v.passed.is_empty() && names(&sql, &v.view)) {
            r.warnings.extend(v.passed.iter().map(|w| format!("{}: {}", name, w)));
        }
        Ok(r)
    }

    /// Lorefile's own door: the same statement, the same guard, run with the raw schema first so
    /// every entity reads unmasked. For a guardrail's `sql:` and `validate --rows`, whose answer
    /// is a verdict; never for what a person or an agent reads.
    pub fn query_raw(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        let sql = check_read_only(sql)?;
        let limit = if limit == 0 { MAX_ROWS } else { limit.min(MAX_ROWS) };
        let conn = self.raw_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.select_on(&conn, &sql, limit).map_err(said_unmasked)?;
        for (name, why) in &self.skipped {
            r.warnings.push(format!("{} could not be attached: {}", name, why));
        }
        Ok(r)
    }

    /// Column names and DuckDB types of a SELECT, without running it.
    fn describe(&self, conn: &Connection, sql: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = conn.prepare(&format!("DESCRIBE SELECT * FROM ({}) AS q", sql)).map_err(|e| self.told.said(e))?;
        let mut rows = stmt.query([]).map_err(|e| self.told.said(e))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|e| self.told.said(e))? {
            let name: String = row.get(0)?;
            let ty: String = row.get(1)?;
            out.push((name, ty));
        }
        Ok(out)
    }

    /// Run a SELECT and return JSON rows. Exotic types are cast in SQL so the
    /// Rust side only ever sees NULL, booleans, integers, floats and text.
    fn select(&self, sql: &str, limit: usize) -> Result<QueryResult> {
        let conn = self.conn();
        self.select_on(&conn, sql, limit)
    }

    /// `select` on one of the two connections.
    fn select_on(&self, conn: &Connection, sql: &str, limit: usize) -> Result<QueryResult> {
        self.answer(conn, sql, limit).inspect_err(|_| self.failed.store(true, Ordering::Relaxed))
    }

    fn answer(&self, conn: &Connection, sql: &str, limit: usize) -> Result<QueryResult> {
        let started = Instant::now();
        // DuckDB renames duplicate output columns (a, a_1) inside the subquery, so names are unique here.
        let desc = self.describe(conn, sql)?;
        let mut exprs = Vec::new();
        let mut parse_json = Vec::new();
        for (name, ty) in &desc {
            let (e, p) = self.wrap_expr(name, ty);
            exprs.push(e);
            parse_json.push(p);
        }
        let final_sql = format!("SELECT {} FROM ({}) AS q LIMIT {}", exprs.join(", "), sql, limit + 1);
        let mut stmt = conn.prepare(&final_sql).map_err(|e| self.told.said(e))?;
        let mut rows = stmt.query([]).map_err(|e| self.told.said(e))?;
        let mut out: Vec<Record> = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next().map_err(|e| self.told.said(e))? {
            if out.len() >= limit {
                truncated = true;
                break;
            }
            let mut rec = Record::new();
            for (i, (name, _)) in desc.iter().enumerate() {
                let mut v = value_to_json(row.get_ref(i)?);
                if parse_json[i] {
                    if let Json::String(s) = &v {
                        if let Ok(parsed) = serde_json::from_str::<Json>(s) {
                            v = parsed;
                        }
                    }
                }
                rec.insert(name.clone(), v);
            }
            out.push(rec);
        }
        Ok(QueryResult {
            columns: desc.into_iter().map(|(name, kind)| Column { name, kind }).collect(),
            row_count: out.len(),
            rows: out,
            truncated,
            limit,
            elapsed_ms: started.elapsed().as_millis(),
            warnings: Vec::new(),
            from_sample: Vec::new(),
        })
    }

    /// Select-list expression for a column, plus whether the text should be parsed as JSON.
    fn wrap_expr(&self, name: &str, ty: &str) -> (String, bool) {
        let col = ident(name);
        let up = ty.trim().to_ascii_uppercase();
        let base = up.split('(').next().unwrap_or("").trim().to_string();
        let nested = up.ends_with(']') || base.starts_with("STRUCT") || base.starts_with("MAP") || base.starts_with("UNION");
        if nested {
            return if self.has_json {
                (format!("CAST(to_json({}) AS VARCHAR) AS {}", col, col), true)
            } else {
                (format!("CAST({} AS VARCHAR) AS {}", col, col), false)
            };
        }
        match base.as_str() {
            "BOOLEAN" | "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "UTINYINT" | "USMALLINT" | "UINTEGER" | "UBIGINT" | "FLOAT" | "DOUBLE" | "VARCHAR" => (col, false),
            "JSON" => (format!("CAST({} AS VARCHAR) AS {}", col, col), true),
            "DECIMAL" => (format!("CAST({} AS DOUBLE) AS {}", col, col), false),
            _ => (format!("CAST({} AS VARCHAR) AS {}", col, col), false),
        }
    }
}

fn value_to_json(v: ValueRef<'_>) -> Json {
    match v {
        ValueRef::Null => Json::Null,
        ValueRef::Boolean(b) => json!(b),
        ValueRef::TinyInt(i) => json!(i),
        ValueRef::SmallInt(i) => json!(i),
        ValueRef::Int(i) => json!(i),
        ValueRef::BigInt(i) => json!(i),
        ValueRef::HugeInt(i) => i64::try_from(i).map(|x| json!(x)).unwrap_or_else(|_| json!(i.to_string())),
        ValueRef::UHugeInt(i) => u64::try_from(i).map(|x| json!(x)).unwrap_or_else(|_| json!(i.to_string())),
        ValueRef::UTinyInt(i) => json!(i),
        ValueRef::USmallInt(i) => json!(i),
        ValueRef::UInt(i) => json!(i),
        ValueRef::UBigInt(i) => json!(i),
        ValueRef::Float(f) => json!(f),
        ValueRef::Double(f) => json!(f),
        ValueRef::Text(b) => json!(String::from_utf8_lossy(b)),
        ValueRef::Blob(b) => json!(format!("<{} bytes>", b.len())),
        _ => json!("<unsupported value>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-duck-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn guard_accepts_only_one_select() {
        assert!(check_read_only("select 1").is_ok());
        assert!(check_read_only("  WITH x AS (select 1) select * from x; ").is_ok());
        assert!(check_read_only("select 1 -- trailing comment\n").is_ok());
        assert!(check_read_only("select ';' as s").is_ok());
        assert!(check_read_only("select 1; drop table nodes").is_err());
        assert!(check_read_only("drop table nodes").is_err());
        assert!(check_read_only("insert into nodes values (1)").is_err());
        assert!(check_read_only("/* select */ copy nodes to 'x.csv'").is_err());
        assert!(check_read_only("").is_err());
        // past the views: a file by path, a file-reading function, an attached source, the raw schema
        for sql in [
            "select * from read_csv('/tmp/x.csv', header=true)",
            "select * from READ_PARQUET ('/tmp/x.parquet')",
            "select * from \"read_csv\"('/tmp/x.csv')",
            "select * from main.read_csv('/tmp/x.csv')",
            "select * from '/tmp/x.csv'",
            "select * from \"/tmp/x.csv\"",
            "select * from 'data/x.csv'",
            "select * from 'C:\\data\\x.csv'",
            "select * from '~/x.parquet'",
            "select * from $$/tmp/x.csv$$",
            "select * from ''\n'/tmp/x.csv'",
            "select * from E'\\x2ftmp\\x2fx\\x2ecsv'",
            "select * from glob('/tmp/*')",
            "select * from read_text('/etc/passwd')",
            "select * from src_erp.main.parts",
            "select * from \"SRC_ERP\" . main . parts",
            "select * from lorefile_raw.\"Contact\"",
            "select * from memory.\"Lorefile_Raw\".Contact",
            "select * from query('select 1')",
            "select * from query_table('t')",
            "select * from json_execute_serialized_sql('{}')",
            "select 1 where exists (select * from read_csv_auto('/tmp/x.csv'))",
            "with x as (select * from read_json('/tmp/x.json')) select * from x",
        ] {
            let err = check_read_only(sql).unwrap_err().to_string();
            assert!(err.contains("does not read files by path") || err.contains("read-only"), "{}: {}", sql, err);
        }
        // the views and the ontology tables, with words and literals that only look like trouble
        for sql in [
            "select copy, load, export from Supplier where kind = 'attach'",
            "select * from constraints where rationale like '%read_csv(%' or file = 'types/x.yaml'",
            "select source_link from decisions where source_link = 'https://mail.example/abc123'",
            "select * from Supplier -- see data/x.csv",
            "select src_id, t.src_name from Supplier t where t.src_name like '%.csv'",
            "select * from nodes where source_table like '%/report.pdf'",
            "select * from read_csv_docs",
        ] {
            assert!(check_read_only(sql).is_ok(), "{}: {:?}", sql, check_read_only(sql).err());
        }
    }

    /// What `canonicalize` gives on Windows starts with `\\?\`: a place to start from for DuckDB, never a pattern. The
    /// rest of any path is letters of a name.
    #[test]
    fn a_path_is_a_name_to_duckdb_and_the_front_of_a_windows_one_stays() {
        for (path, want) in [
            (r"\\?\C:\shop\data\orders.csv", r"\\?\C:\shop\data\orders.csv"),
            (r"\\?\UNC\server\share\data\orders.csv", r"\\?\UNC\server\share\data\orders.csv"),
            (r"\\?\C:\shop [old]\data\day [1].csv", r"\\?\C:\shop [[]old]\data\day [[]1].csv"),
            (r"C:\shop\data\orders.csv", r"C:\shop\data\orders.csv"),
            ("/shop/data/day [1].csv", "/shop/data/day [[]1].csv"),
            ("/shop/data/what? *.csv", "/shop/data/what[?] [*].csv"),
        ] {
            assert_eq!(as_a_name(path), want);
        }
    }

    /// A file that is half written when the database opens gets no view, and the view comes by itself once the file
    /// is whole: a pattern's, whose names are the same then, and one file's. Nothing opens again while nothing changed.
    #[test]
    fn a_view_skipped_for_a_half_written_file_comes_once_it_is_whole() {
        let d = tmp("half");
        write(&d, "ontology.yaml", "name: t\nformat: 5\n");
        write(&d, "sources/s.yaml", "sources:\n  - { connection: pq, kind: parquet, path: data }\n  - { connection: files, kind: csv, path: data }\n");
        let entity = |name: &str, from: &str, table: &str| format!("  - entity: {}\n    properties: {{ id: {{ type: string, key: true }} }}\n    source: {{ connection: {}, table: '{}', key: id }}\n", name, from, table);
        write(&d, "types/t.yaml", &format!("entities:\n{}{}{}{}", entity("Days", "pq", "day_*.parquet"), entity("One", "pq", "one"), entity("Lines", "files", "line_*.csv"), entity("Ours", "files", "ours")));
        write(&d, "data/ours.csv", "id\nO-1\n");
        let c = Connection::open_in_memory().unwrap();
        for (n, f) in ["day_1", "day_2", "one"].iter().enumerate() {
            c.execute_batch(&format!("COPY (SELECT 'P-{}' AS id) TO '{}' (FORMAT parquet)", n, d.join(format!("data/{}.parquet", f)).display())).unwrap();
        }
        let whole: Vec<(PathBuf, Vec<u8>)> = ["day_1", "one"].iter().map(|f| d.join(format!("data/{}.parquet", f))).map(|p| (p.clone(), std::fs::read(&p).unwrap())).collect();
        for (p, bytes) in &whole {
            std::fs::write(p, &bytes[..bytes.len() / 2]).unwrap();
        }
        // (cut in the middle of a letter)
        std::fs::write(d.join("data/line_1.csv"), b"id\nL-1\nL-2 caf\xc3").unwrap();
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let db = Db::open(&ont).unwrap();
        for n in ["Days", "One", "Lines"] {
            assert!(db.view(n).is_none() && db.skipped.contains_key(n), "{}", n);
        }
        assert!(db.current() && db.current(), "nothing changed: the same database");
        // another source's file, which is read anew each time, is no reason either
        write(&d, "data/ours.csv", "id\nO-1\nO-2\n");
        assert!(db.current());
        let made = |n: &str| {
            assert!(!db.current(), "{}", n);
            let again = Db::open(&ont).unwrap();
            assert!(again.view(n).is_some() && again.current(), "{}: {:?}", n, again.skipped);
        };
        std::fs::write(&whole[0].0, &whole[0].1).unwrap();
        made("Days");
        std::fs::write(&whole[0].0, &whole[0].1[..whole[0].1.len() / 2]).unwrap();
        let db = Db::open(&ont).unwrap();
        assert!(db.current());
        write(&d, "data/line_1.csv", "id\nL-1\nL-2 café\n");
        assert!(!db.current());
        let db = Db::open(&ont).unwrap();
        assert!(db.view("Lines").is_some() && db.view("One").is_none() && db.current());
        std::fs::write(&whole[1].0, &whole[1].1).unwrap();
        assert!(!db.current());
        assert!(Db::open(&ont).unwrap().view("One").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Whose value is never shown, and the one row's file with its column or without it.
    const SECRET: &str = "priya@acme.example";

    /// Written beside the file and put in its place, as a job that writes a new one does.
    fn put(d: &Path, file: &str, make: impl Fn(&Path)) {
        let (to, new) = (d.join("data").join(file), d.join("data/.new"));
        let _ = std::fs::remove_file(&new);
        make(&new);
        std::fs::rename(new, to).unwrap();
    }

    fn put_csv(d: &Path, file: &str, text: &str) {
        put(d, file, |p| std::fs::write(p, text).unwrap());
    }

    /// A marked field's column that comes to its file after the database was opened: what a question says before
    /// anyone looked at the file again (never the value), that the look finds it, and what the next ones say.
    /// `files` are the space's, with `MARK` where the field is marked; `views` the ones its rows are in; `write` the
    /// file, without the column and then with it.
    fn comes_later(tag: &str, files: &[(&str, &str)], views: &[&str], write_rows: &dyn Fn(&Path, bool)) {
        for mark in ["sensitivity: personal", "sensitivity: restricted", "private: true"] {
            let d = tmp(&format!("later-{}", tag));
            write(&d, "ontology.yaml", "name: t\nformat: 5\n");
            write(&d, "sources/s.yaml", "sources:\n  - { connection: files, kind: csv, path: data }\n  - { connection: pq, kind: parquet, path: data }\n  - { connection: db, kind: duckdb, path: data/people.duckdb }\n");
            write(&d, "data/readme.txt", "");
            for (f, text) in files {
                write(&d, f, &text.replace("MARK", mark));
            }
            write_rows(&d, false);
            let whole = Ontology::from_raw(loader::load(&d).unwrap());
            // a caller who may not see private definitions reads the public view
            let ont = if mark.starts_with("private") { crate::private::public_view(&whole, &crate::private::PrivateSet::of(&whole)) } else { whole };
            let ask = |db: &Db, v: &str| db.query(&format!("select * from \"{}\"", v), 10);
            let shown = |db: &Db, when: &str| {
                for v in views {
                    let r = ask(db, v).unwrap_or_else(|e| panic!("{} {} {}: {}", mark, v, when, e));
                    assert!(!r.rows.is_empty() && !format!("{:?}", r.rows).contains(SECRET), "{} {} {}: {:?}", mark, v, when, r.rows);
                    let email = r.rows[0].get("email");
                    let want = json!(crate::data::MASKED);
                    assert_eq!(email, if when == "before" || mark.starts_with("private") { None } else { Some(&want) }, "{} {} {}: {:?}", mark, v, when, r.rows);
                }
            };
            let db = Db::open(&ont).unwrap();
            shown(&db, "before");
            assert!(db.current() && db.current(), "{}: nothing changed, the same database", mark);
            write_rows(&d, true);
            // between the look and the read: the value is in no answer, nor in what an error says
            for v in views {
                let said = ask(&db, v).map(|r| format!("{:?}", r.rows)).unwrap_or_else(|e| format!("{:#}", e));
                assert!(!said.contains(SECRET), "{} {}: {}", mark, v, said);
                let own = db.query_raw(&format!("select * from \"{}\"", v), 10).map(|r| format!("{:?}", r.rows)).unwrap_or_default();
                assert!(!own.contains(SECRET), "{} {}: {}", mark, v, own);
            }
            assert!(!db.current(), "{}: the column is found", mark);
            let db = Db::open(&ont).unwrap();
            shown(&db, "after");
            assert!(db.current() && db.current(), "{}: and the database stays", mark);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    const FIELDS: &str = "properties: { id: { type: string, key: true }, plan: { type: string }, email: { type: string, MARK } }\n";

    fn csv_rows(column: &'static str) -> impl Fn(&Path, bool) {
        move |d, with| put_csv(d, "people.csv", &if with { format!("id,plan,{}\n1,pro,{}\n2,basic,\n", column, SECRET) } else { "id,plan\n1,pro\n2,basic\n".to_string() })
    }

    #[test]
    fn a_marked_column_that_comes_to_a_csv_file_later_is_never_shown() {
        for (tag, column, source) in [
            ("csv", "email", "table: people, key: id"),
            ("csv-capitals", "Email", "table: people, key: id"),
            ("csv-columns", "EMAIL_ADDR", "table: people, key: id, columns: { email: EMAIL_ADDR }"),
            ("csv-filter", "EMAIL_ADDR", "table: people, key: id, filter: { plan: pro }, columns: { email: EMAIL_ADDR }"),
        ] {
            let t = format!("entity: Day\n{}source: {{ connection: files, {} }}\n", FIELDS, source);
            let email = |d: &Path, with: bool| csv_rows(column)(d, with);
            if column == "Email" {
                // (shown by the file's own name for it)
                let d = tmp("later-capitals");
                write(&d, "ontology.yaml", "name: t\nformat: 5\n");
                write(&d, "sources/s.yaml", "connection: files\nkind: csv\npath: data\n");
                write(&d, "types/t.yaml", &t.replace("MARK", "sensitivity: personal"));
                write(&d, "data/readme.txt", "");
                email(&d, false);
                let ont = Ontology::from_raw(loader::load(&d).unwrap());
                let db = Db::open(&ont).unwrap();
                email(&d, true);
                assert!(!format!("{:?}", db.query("select * from Day", 10).unwrap().rows).contains(SECRET) && !db.current());
                assert_eq!(Db::open(&ont).unwrap().query("select * from Day", 10).unwrap().rows[0]["Email"], json!(crate::data::MASKED));
                let _ = std::fs::remove_dir_all(&d);
                continue;
            }
            comes_later(tag, &[("types/t.yaml", &t)], &["Day"], &email);
        }
    }

    #[test]
    fn a_marked_column_that_comes_to_a_file_of_a_pattern_later_is_never_shown() {
        let t = format!("entity: Day\n{}source: {{ connection: files, table: 'day_*.csv', key: id }}\n", FIELDS);
        comes_later("pattern", &[("types/t.yaml", &t)], &["Day"], &|d, with| {
            for (n, file) in ["day_1.csv", "day_2.csv"].iter().enumerate() {
                put_csv(d, file, &if with { format!("id,plan,email\n{},pro,{}\n", n, SECRET) } else { format!("id,plan\n{},pro\n", n) });
            }
        });
    }

    /// `rows` as a file DuckDB writes: parquet, or a `.duckdb` file with the table `people`.
    fn duck_rows(d: &Path, file: &str, with: bool) {
        put(d, file, |p| {
            let select = if with { format!("SELECT '1' AS id, 'pro' AS plan, '{}' AS email", SECRET) } else { "SELECT '1' AS id, 'pro' AS plan".to_string() };
            if file.ends_with(".parquet") {
                Connection::open_in_memory().unwrap().execute_batch(&format!("COPY ({}) TO '{}' (FORMAT parquet)", select, p.display())).unwrap();
            } else {
                Connection::open(p).unwrap().execute_batch(&format!("CREATE TABLE people AS {}", select)).unwrap();
            }
        });
    }

    #[test]
    fn a_marked_column_that_comes_to_a_parquet_file_later_is_never_shown() {
        let t = format!("entity: Day\n{}source: {{ connection: pq, table: people, key: id }}\n", FIELDS);
        comes_later("parquet", &[("types/t.yaml", &t)], &["Day"], &|d, with| duck_rows(d, "people.parquet", with));
    }

    #[test]
    fn a_marked_column_that_comes_to_a_duckdb_table_later_is_never_shown() {
        let t = format!("entity: Day\n{}source: {{ connection: db, table: people, key: id }}\n", FIELDS);
        comes_later("duckdb", &[("types/t.yaml", &t)], &["Day"], &|d, with| duck_rows(d, "people.duckdb", with));
        // and written over in place, which the open database may still read from
        comes_later("duckdb-over", &[("types/t.yaml", &t)], &["Day"], &|d, with| {
            duck_rows(d, "new.duckdb", with);
            std::fs::write(d.join("data/people.duckdb"), std::fs::read(d.join("data/new.duckdb")).unwrap()).unwrap();
        });
    }

    /// A file that is away when the database opens, as while a job deletes it and writes it anew, has its view again
    /// once it is back: by its name, a pattern or a folder of files, in csv, parquet and a `.duckdb` file, whether a
    /// field is marked or none is, and with its whole folder away. While nothing changes nothing opens again.
    #[test]
    fn what_was_away_when_the_database_opened_is_looked_for_again() {
        for mark in ["", ", sensitivity: personal"] {
            let d = tmp("away");
            write(&d, "ontology.yaml", "name: t\nformat: 5\n");
            write(&d, "sources/s.yaml", "sources:\n  - { connection: files, kind: csv, path: data }\n  - { connection: pq, kind: parquet, path: data }\n  - { connection: db, kind: duckdb, path: data/people.duckdb }\n  - { connection: deep, kind: csv, path: data/in/it }\n");
            // each entity, where it reads, and the file it has
            let all = [("Named", "files", "named", "named.csv"), ("Days", "files", "'day_*.csv'", "day_1.csv"), ("Deep", "deep", "'*.csv'", "in/it/x.csv"), ("Pq", "pq", "one", "one.parquet"), ("Parts", "pq", "'part_*.parquet'", "part_1.parquet"), ("Folder", "pq", "whole", "whole.parquet/a.parquet"), ("Table", "db", "people", "people.duckdb")];
            write(&d, "types/t.yaml", &format!("entities:\n{}  - entity: Some\n    extends: Named\n    where: {{ plan: pro }}\n", all.iter().map(|(n, c, t, _)| format!("  - entity: {}\n    properties: {{ id: {{ type: string, key: true }}, plan: {{ type: string }}, email: {{ type: string{} }} }}\n    source: {{ connection: {}, table: {}, key: id }}\n", n, mark, c, t)).collect::<String>()));
            let make = |file: &str| {
                std::fs::create_dir_all(d.join("data").join(file).parent().unwrap()).unwrap();
                if file.ends_with(".csv") { put_csv(&d, file, &format!("id,plan,email\n1,pro,{}\n", SECRET)) } else { duck_rows(&d, file, true) }
            };
            write(&d, "data/readme.txt", "");
            let ont = Ontology::from_raw(loader::load(&d).unwrap());
            let has = |db: &Db, n: &str| db.query(&format!("select * from \"{}\"", n), 10).is_ok_and(|r| r.rows.len() == 1);
            // none is there from the start; then they come one by one, and each comes by itself
            let mut db = Db::open(&ont).unwrap();
            for (n, _, _, file) in all {
                assert!(!has(&db, n) && db.current() && db.current(), "{}: nothing changed, the same database", n);
                make(file);
                assert!(!db.current(), "{} is there now", n);
                db = Db::open(&ont).unwrap();
                assert!(has(&db, n) && db.current() && db.current(), "{}: {:?}", n, db.skipped);
            }
            // (a kind that picks a parent's rows goes and comes with them)
            assert!(has(&db, "Some"));
            for (n, _, _, file) in all {
                std::fs::remove_file(d.join("data").join(file)).unwrap();
                let gone = Db::open(&ont).unwrap();
                assert!(!has(&gone, n) && !(n == "Named" && has(&gone, "Some")) && gone.current() && gone.current(), "{}: the same database while it is away", n);
                make(file);
                assert!(!gone.current(), "{} is back", n);
                let db = Db::open(&ont).unwrap();
                assert!(has(&db, n) && has(&db, "Some") && db.current(), "{}: {:?}", n, db.skipped);
            }
            // everything at once, and a folder where the `.duckdb` file should be
            std::fs::rename(d.join("data"), d.join("elsewhere")).unwrap();
            let gone = Db::open(&ont).unwrap();
            assert!(all.iter().all(|(n, ..)| !has(&gone, n)) && gone.current() && gone.current());
            std::fs::create_dir_all(d.join("data/people.duckdb")).unwrap();
            let folder = Db::open(&ont).unwrap();
            assert!(!has(&folder, "Table") && folder.current() && folder.current());
            std::fs::remove_dir_all(d.join("data")).unwrap();
            assert!(!folder.current());
            std::fs::rename(d.join("elsewhere"), d.join("data")).unwrap();
            assert!(!gone.current());
            let db = Db::open(&ont).unwrap();
            assert!(all.iter().all(|(n, ..)| has(&db, n)) && db.current(), "{:?}", db.skipped);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// A kind's rows are its parent's, and a parent's may be its kinds': a field marked on either is masked in both.
    #[test]
    fn a_marked_column_that_comes_to_a_kinds_rows_later_is_never_shown() {
        let plain = "properties: { id: { type: string, key: true }, plan: { type: string } }\n";
        let own = "properties: { email: { type: string, MARK } }\n";
        let source = "source: { connection: files, table: people, key: id }\n";
        for (tag, day, pro) in [
            ("kind", format!("{}{}", FIELDS, source), "where: { plan: pro }\n".to_string()),
            ("kind-own", format!("{}{}", plain, source), format!("where: {{ plan: pro }}\n{}", own)),
            ("union", format!("rows: kinds\n{}", FIELDS), source.to_string()),
            ("union-own", format!("rows: kinds\n{}", plain), format!("{}{}", own, source)),
        ] {
            let (day, pro) = (format!("entity: Day\n{}", day), format!("entity: Pro\nextends: Day\n{}", pro));
            comes_later(tag, &[("types/day.yaml", &day), ("types/pro.yaml", &pro)], &["Day", "Pro"], &csv_rows("email"));
        }
    }

    #[test]
    fn a_marked_column_that_comes_to_a_links_table_later_is_never_shown() {
        let day = "entity: Day\nproperties: { id: { type: string, key: true } }\n";
        for (tag, column, more) in [("link", "email", ""), ("link-columns", "EMAIL_ADDR", ", columns: { email: EMAIL_ADDR }")] {
            let link = format!("relationship: knows\nfrom: Day\nto: Day\ncardinality: many-to-many\nproperties: {{ email: {{ type: string, MARK }} }}\nsource: {{ connection: files, table: people, from_key: id, to_key: plan{} }}\n", more);
            comes_later(tag, &[("types/day.yaml", day), ("relationships/knows.yaml", &link)], &["knows"], &csv_rows(column));
        }
    }

    /// A csv file that only gained rows keeps its database, by its first lines alone; one with another first line, a
    /// half-written one and a question that failed since make DuckDB look. And a column's second one is as the first.
    #[test]
    fn a_csv_file_that_gained_rows_keeps_its_database_and_one_with_other_columns_does_not() {
        let d = tmp("gained");
        write(&d, "ontology.yaml", "name: t\nformat: 5\n");
        write(&d, "sources/s.yaml", "connection: files\nkind: csv\npath: data\n");
        write(&d, "types/t.yaml", "entity: Day\nproperties: { id: { type: string, key: true }, plan: { type: string }, email: { type: string, sensitivity: personal } }\nsource: { connection: files, table: people, key: id, columns: { plan: TIER } }\n");
        let (mut rows, file) = ("id,TIER\n1,pro\n".to_string(), d.join("data/people.csv"));
        write(&d, "data/people.csv", &rows);
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let db = Db::open(&ont).unwrap();
        let unasked = |db: &Db| db.watched[0].files.lock().unwrap().unasked;
        for n in 2..5 {
            rows.push_str(&format!("{},pro\n", n));
            std::fs::write(&file, &rows).unwrap();
            assert!(db.current() && unasked(&db), "{} rows", n);
            assert_eq!(db.query("select * from Day", 10).unwrap().rows.len(), n);
        }
        // (a question that failed may be the file's doing: the next one asks DuckDB)
        assert!(db.query("select nothing from Day", 10).is_err());
        assert!(db.current() && !unasked(&db));
        // another row before the others: the same columns, which DuckDB says
        std::fs::write(&file, rows.replace("1,pro\n", "0,pro\n1,pro\n")).unwrap();
        assert!(db.current() && !unasked(&db));
        // a field's column, a column that is no field's, and one that went
        for head in ["id,TIER,email", "id,TIER,note", "id"] {
            let row = ["9", "pro", SECRET][..head.split(',').count()].join(",");
            std::fs::write(&file, &rows).unwrap();
            let db = Db::open(&ont).unwrap();
            std::fs::write(&file, format!("{}\n{}\n{}\n", head, row, row)).unwrap();
            assert!(!db.current(), "{}", head);
            let db = Db::open(&ont).unwrap();
            let got: Vec<String> = db.query("select * from Day", 10).unwrap().columns.into_iter().map(|c| c.name).collect();
            assert_eq!(got.join(","), head.replace("TIER", "plan"));
        }
        // a first line that was half written says nothing of the whole one
        std::fs::write(&file, "id,TIER").unwrap();
        let db = Db::open(&ont).unwrap();
        std::fs::write(&file, format!("id,TIER,email\n1,pro,{}\n", SECRET)).unwrap();
        assert!(!db.current());
        // the same name twice, and a column by the name of a field that is read from another
        std::fs::write(&file, format!("id,TIER,email,email,plan\n1,pro,,{},old\n", SECRET)).unwrap();
        let row = Db::open(&ont).unwrap().query("select * from Day", 10).unwrap().rows.remove(0);
        assert_eq!(json!(row), json!({ "id": 1, "plan": "pro", "email": null, "email_1": crate::data::MASKED }));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// DuckDB's own words, as 1.5 writes them: what is wrong is kept, the row and the value are not, wherever they are
    /// said, and also where the row itself holds the words looked for.
    #[test]
    fn what_duckdb_says_of_a_row_is_said_without_it() {
        let told = Told { roots: vec!["/srv/my shop/".into()], columns: ["id", "email"].map(String::from).into(), private: vec!["\"moonlight\"".into()] };
        let tail = "\n\nPossible solutions:\n* Set the sample size\n\n  file = /srv/acme/data/people.csv\n  delimiter = , (Auto-Detected)\n";
        let line = |row: &str, what: &str| format!("Conversion Error: CSV Error on Line: 25002\nOriginal Line: {}\n{}{}", row, what, tail);
        let cases = [
            (line("x-9,priya@acme.example", "Error when converting column \"id\". Could not convert string \"x-9\" to 'BIGINT'\n\nColumn id is being converted as type BIGINT\nThis type was auto-detected from the CSV file."), "line 25002 of people.csv can't be read: `id` there isn't a whole number, as it is above."),
            // a column the space doesn't name, or keeps private, is not named: it may be the first row's value
            (line("x-9,priya@acme.example", "Error when converting column \"priya@acme.example\". Could not convert string \"x-9\" to 'BIGINT'\n\nColumn priya@acme.example is being converted as type BIGINT"), "line 25002 of people.csv can't be read: a value there isn't a whole number, as the ones above it in its column are."),
            (line("2,priya@acme.example,more", "Expected Number of Columns: 2 Found: 3"), "line 25002 of people.csv can't be read: it has 3 columns, and the file has 2."),
            (line("\"a\n  file = /x/priya\nColumn e is being converted as type priya\nExpected Number of Columns: priya Found: 1\"", "Value with unterminated quote found."), "line 25002 of people.csv can't be read: it isn't written as the rest of the file is."),
            ("Invalid Input Error: CSV Error on Line: 3\nOriginal Line: 1,priya@acme.example\nInvalid unicode (byte sequence mismatch) detected.".to_string(), "line 3 of the csv file can't be read: the file isn't UTF-8 text."),
            ("Conversion Error: Error while reading file \"/d/b.parquet\": failed to cast column \"email\" from type VARCHAR to BIGINT: : Could not convert string 'priya' to INT64".to_string(), "Conversion Error: Error while reading file \"b.parquet\": failed to cast column \"email\" from type VARCHAR to BIGINT."),
            ("Conversion Error: Error while reading file \"/srv/my shop/data/b.parquet\": failed to cast column \"priya\" from type VARCHAR to BIGINT: : Could not convert string '7' to INT64".to_string(), "Conversion Error: Error while reading file \"data/b.parquet\": failed to cast a column from type VARCHAR to BIGINT."),
            ("Conversion Error: Could not convert string 'priya' to ' x' to INT32 when casting from source column email\n\nLINE 1: SELECT 1".to_string(), "Conversion Error: Could not convert a value to INT32 when casting from source column email\n\nLINE 1: SELECT 1"),
            ("Conversion Error: Could not convert string 'priya' to INT32 when casting from source column priya\n\nLINE 1: SELECT 1".to_string(), "Conversion Error: Could not convert a value to INT32\n\nLINE 1: SELECT 1"),
            ("Invalid Input Error: Malformed JSON at byte 0 of input: unexpected character. Input: \"priya\"".to_string(), "Invalid Input Error: Malformed JSON at byte 0 of input: unexpected character."),
            ("Invalid Input Error: Could not parse string \"priya\" according to format specifier \"%Y\"\npriya\n^\nError: Expected a number".to_string(), "Invalid Input Error: Could not parse a value according to format specifier \"%Y\""),
        ];
        for (words, want) in cases {
            let got = told.words(&words);
            assert!(got.starts_with(want) && !got.contains("priya"), "{}\n{}", words, got);
        }
        // the other ways a value isn't what it was to be read as: of those, only what DuckDB says after it
        for (words, want) in [
            ("Conversion Error: invalid date field format: \"priya\", expected format is (YYYY-MM-DD) when casting from source column email\n\nLINE 1: SELECT 1", "Conversion Error: a value isn't written as it has to be, (YYYY-MM-DD) when casting from source column email\n\nLINE 1: SELECT 1"),
            ("Conversion Error: Type VARCHAR with value 'priya' can't be cast to the destination type TINYINT[] when casting from source column priya\n\nLINE 1: SELECT 1", "Conversion Error: a value can't be read as TINYINT[]\n\nLINE 1: SELECT 1"),
            ("Conversion Error: Type INT64 with value 300priya can't be cast because the value is out of range for the destination type INT8", "Conversion Error: a value can't be read as INT8"),
            ("Conversion Error: Could not cast value priya to DECIMAL(3,1)", "Conversion Error: a value can't be read as what it was to be"),
            ("Conversion Error: extract specifier \"priya\" not recognized", "Conversion Error: the part of a date that was asked for isn't one it knows"),
            ("Out of Range Error: Overflow in multiplication of INT64 (98priya * 2)!", "Out of Range Error: a number is too large for its type"),
            ("Constraint Error: Duplicate key \"id: priya\" violates primary key constraint.", "Constraint Error: a row breaks a rule of its table"),
        ] {
            assert_eq!(told.words(words), want);
        }
        // files of one pattern whose columns aren't the same: a private one, or a first row's value, isn't named
        for (words, want) in [
            (
                "Invalid Input Error: Schema mismatch between globbed files.\nMain file schema: /srv/my shop/data/d_1.csv\nCurrent file: /srv/my shop/data/d_2.csv\nColumn with name: \"id\" is missing\nColumn with name: \"email\" is expected to have type: BIGINT But has type: VARCHAR\nColumn with name: \"priya\" is missing\nPotential Fixes \n* Consider setting union_by_name=true.\n",
                "`data/d_2.csv` doesn't have the columns of `data/d_1.csv`: `id` isn't there, `email` is of another type, one that isn't named here differs, since it may be for some people only",
            ),
            (
                "Invalid Input Error: Failed to read file \"/mnt/d_2.parquet\": schema mismatch in glob: column \"id\" was read from the original file \"/mnt/d_1.parquet\", but could not be found in file \"/mnt/d_2.parquet\".\nCandidate names: email, priya\nIf you are trying to read files with different schemas, try setting union_by_name=True",
                "`d_2.parquet` doesn't have the columns of `d_1.parquet`: `id` isn't there",
            ),
            (
                "Invalid Input Error: Failed to read file \"/mnt/d_2.parquet\": schema mismatch in glob: column \"priya\" was read from the original file \"/mnt/d_1.parquet\", but could not be found in file \"/mnt/d_2.parquet\".\nCandidate names: id",
                "`d_2.parquet` doesn't have the columns of `d_1.parquet`: one that isn't named here differs, since it may be for some people only",
            ),
        ] {
            assert_eq!(told.words(words), want);
        }
        // about the statement: as DuckDB says it
        for words in ["Binder Error: Referenced column \"nosuch\" not found in FROM clause!", "Catalog Error: Table with name X does not exist!"] {
            assert_eq!(told.words(words), words);
            assert_eq!(said_unmasked(anyhow!("{}", words)).to_string(), words);
        }
        // over the unmasked rows, without the columns there are; and never with where in the program it was
        assert_eq!(said_unmasked(anyhow!("Binder Error: Referenced column \"x\" not found in FROM clause!\nCandidate bindings: \"moonlight\"")).to_string(), "Binder Error: Referenced column \"x\" not found in FROM clause!");
        assert_eq!(told.words("INTERNAL Error: it broke\n\nStack Trace:\n\n0  /opt/lorefile/bin/lorefile"), "INTERNAL Error: it broke");
        // while the views are made, no private column, neither by DuckDB nor in the statement
        let making = |words: &str| told.said_making(duckdb::Error::DuckDBFailure(duckdb::ffi::Error::new(1), Some(words.to_string()))).to_string();
        assert_eq!(making("Binder Error: Referenced column \"plan\" not found in FROM clause!\nCandidate bindings: \"MOONLIGHT\"\n\nLINE 1: .../shop/data/d.csv"), "Binder Error: Referenced column \"plan\" not found in FROM clause!");
        // nor the piece of the statement that it shows, where the rows written in a file are
        assert_eq!(making("Conversion Error: Could not convert string 'x' to INT32\n\nLINE 1: ...9000), ('c40', 'basic', 'secret')"), "Conversion Error: Could not convert a value to INT32");
        assert_eq!(making("Conversion Error: Could not convert string 'Spoke to \"Sam\" to agree the layoffs' to INT32\n\nLINE 1: ...\"worth\" = 'Spoke to \"Sam\" to agree the layoffs')"), "Conversion Error: Could not convert a value to INT32");
        assert_eq!(making("Conversion Error: Could not convert string 'a\nLINE 1: secret' to INT32\n\nLINE 1: ...secret')"), "Conversion Error: Could not convert a value");
        assert_eq!(making("Binder Error: Referenced column \"MOONLIGHT\" not found in FROM clause!"), "Binder Error. What it is about isn't repeated here, since it may be for some people only");
        assert_eq!(told.making("CREATE VIEW \"Day\" AS SELECT *, \"MOONLIGHT\" AS \"worth\" FROM t"), "making its view");
        assert_eq!(told.making("CREATE VIEW \"Day\" AS SELECT * FROM read_csv('/srv/my shop/data/d.csv')"), "running `CREATE VIEW \"Day\" AS SELECT * FROM read_csv('data/d.csv')`");
        // a file is said from the space's folder on, one outside it by its name; a path in no quotes, or an address, is left
        for (words, want) in [
            ("not found: /srv/my shop/data/people.csv", "not found: data/people.csv"),
            ("not found: /mnt/rows/people.csv (a file", "not found: people.csv (a file"),
            ("IO Error: Cannot open file '/mnt/rows/people.parquet': No such file", "IO Error: Cannot open file 'people.parquet': No such file"),
            ("read_parquet('s3://acme/people.parquet') where a = '/' and b / c", "read_parquet('s3://acme/people.parquet') where a = '/' and b / c"),
        ] {
            assert_eq!(told.short(words), want);
        }
        let e = said_unmasked(anyhow!("Invalid Input Error: priya@acme.example")).to_string();
        assert!(e.starts_with("Invalid Input Error. ") && !e.contains("priya"), "{}", e);
    }

    #[test]
    fn a_statement_names_a_view_as_a_word() {
        for sql in ["select * from Day", "select * from \"day\" d", "select DAY.id from Day", "with x as (select 1) select * from(Day)"] {
            assert!(names(sql, "Day"), "{}", sql);
        }
        for sql in ["select * from Days", "select * from Birthday", "select day_1 from X", ""] {
            assert!(!names(sql, "Day"), "{}", sql);
        }
        assert!(names("select * from \"Work Order\"", "Work Order"));
    }

    /// CSV, a `.duckdb` file with a renamed column, and inline instances all become views;
    /// the ontology tables join to them; the guard and the row cap hold.
    #[test]
    fn views_and_ontology_tables() {
        let d = tmp("views");
        write(&d, "ontology.yaml", "name: t\nformat: 5\n");
        write(&d, "data/suppliers.csv", "supplier_id,name,tier\nV-1,Acme,1\nV-2,Beta,3\n");
        // a real .duckdb file with a differently named key column
        let dbfile = d.join("data/erp.duckdb");
        {
            let c = Connection::open(&dbfile).unwrap();
            c.execute_batch("CREATE TABLE parts (part_no VARCHAR, name VARCHAR, safety_critical BOOLEAN, unit_cost DECIMAL(10,2), since DATE, tags VARCHAR[]);
                             INSERT INTO parts VALUES ('P-1', 'Caliper', true, 48.50, DATE '2021-03-01', ['brake','core']), ('P-2', 'Bolt', false, 0.10, NULL, []);").unwrap();
        }
        write(&d, "sources/s.yaml", "sources:\n  - { connection: files, kind: csv, path: data }\n  - { connection: erp, kind: duckdb, path: data/erp.duckdb }\n  - { connection: wh, kind: snowflake }\n");
        write(
            &d,
            "types/t.yaml",
            "entities:\n  - entity: Supplier\n    properties: { supplier_id: { type: string, key: true }, name: string, tier: { type: enum, values: [1,2,3] } }\n    source: { connection: files, table: suppliers, key: supplier_id }\n    tags: [core]\n  - entity: Part\n    properties: { part_id: { type: string, key: true }, name: string, safety_critical: boolean, unit_cost: number, since: date }\n    source: { connection: erp, table: parts, key: part_id, columns: { part_id: part_no } }\n  - entity: Region\n    properties: { code: { type: string, key: true }, name: string }\n    instances:\n      - { code: EMEA, name: Europe }\n      - { code: APAC, name: Asia Pacific }\n  - entity: PurchaseOrder\n    properties: { po_id: { type: string, key: true } }\n    source: { connection: wh, table: PO }\n",
        );
        write(&d, "constraints/c.yaml", "constraints:\n  - { id: R-1, name: tier one, applies_to: Supplier, rule: tier == 1, severity: block, rationale: because }\n");
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let db = Db::open(&ont).unwrap();

        assert!(db.view("Supplier").is_some());
        assert!(db.view("Part").is_some());
        assert!(db.view("Region").is_some());
        assert!(db.view("PurchaseOrder").is_none());
        assert!(db.view_error("PurchaseOrder").unwrap().contains("snowflake"));
        assert!(db.skipped.is_empty(), "{:?}", db.skipped);

        // the fence: a query reaches the data folder and nothing else on the machine
        assert!(db.fenced);
        let outside = if cfg!(windows) { "C:/Windows/win.ini" } else { "/etc/passwd" };
        let err = db.query(&format!("select * from read_csv_auto('{}')", outside), 5).unwrap_err().to_string();
        assert!(err.contains("does not read files by path"), "{}", err);
        // the guard aside, DuckDB itself refuses a file outside the data folders
        let err = db.select(&format!("select * from read_csv_auto('{}')", outside), 5).unwrap_err().to_string();
        assert!(err.to_lowercase().contains("permission") || err.to_lowercase().contains("disabled") || err.to_lowercase().contains("not allowed"), "{}", err);
        assert!(db.query(&format!("select * from read_text('{}')", outside), 5).is_err());
        assert!(db.query("select count(*) as n from Supplier", 5).is_ok(), "the data folder itself still works");
        assert!(db.query("install httpfs", 5).is_err());

        // renamed key column, decimal → number, date and list → text/json
        let p = db.find("Part", &["part_id".into()], "p-1").unwrap().unwrap();
        assert_eq!(p["part_id"], json!("P-1"));
        assert_eq!(p["unit_cost"], json!(48.5));
        assert_eq!(p["since"], json!("2021-03-01"));
        assert_eq!(p["tags"], json!(["brake", "core"]));
        assert!(db.find("Part", &["part_id".into()], "nope").unwrap().is_none());
        assert_eq!(db.count("Supplier").unwrap(), 2);
        assert_eq!(db.rows("Region", 10).unwrap().len(), 2);

        // join rules to rows through the ontology tables
        let r = db
            .query("select s.name, c.id from Supplier s join nodes n on n.name = 'Supplier' join constraints c on c.applies_to = n.name where s.tier = 1", 10)
            .unwrap();
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.rows[0]["name"], json!("Acme"));
        assert_eq!(r.rows[0]["id"], json!("R-1"));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let n = db.query("select name, tags, properties from nodes where name = 'Supplier'", 10).unwrap();
        assert_eq!(n.rows[0]["tags"], json!(["core"]));
        assert_eq!(n.rows[0]["properties"][0]["name"], json!("supplier_id"));
        assert_eq!(db.query("select count(*) as n from edges", 10).unwrap().rows[0]["n"], json!(0));
        assert_eq!(db.query("select kind, readable_here from sources where connection = 'wh'", 10).unwrap().rows[0]["readable_here"], json!(false));

        // the cap and the guard
        let big = db.query("select range as i from range(2000)", 0).unwrap();
        assert_eq!(big.rows.len(), MAX_ROWS);
        assert!(big.truncated);
        assert!(db.query("drop table nodes", 10).is_err());
        assert!(db.query("select 1; select 2", 10).is_err());
        let dup = db.query("select a, a from (select 1 a)", 10).unwrap();
        assert_eq!(dup.columns.len(), 2);
        assert_eq!(dup.rows[0]["a"], json!(1));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// S2: a source's path never widens the fence. A file outside the space's folder (an absolute
    /// path, `..`, or a link inside the space pointing out) gets no view and lets nothing in, and
    /// neither does a file that is not there; the folder of one that is there and inside is let in.
    #[test]
    fn a_source_path_outside_the_space_never_widens_the_fence() {
        let d = tmp("fence-space");
        let out = tmp("fence-outside");
        write(&out, "rows.csv", "id\nX-1\n");
        write(&out, "secret.txt", "the token\n");
        write(&d, "ontology.yaml", "name: t\nformat: 5\n");
        write(&d, "data/orders.csv", "id\nO-1\n");
        let outside = std::fs::canonicalize(&out).unwrap();
        let climb = format!("../{}", out.file_name().unwrap().to_string_lossy());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, d.join("data/link")).unwrap();
        write(
            &d,
            "sources/s.yaml",
            &format!(
                "sources:\n  - {{ connection: abs, kind: csv, path: '{}' }}\n  - {{ connection: up, kind: csv, path: '{}' }}\n  - {{ connection: linked, kind: csv, path: data/link }}\n  - {{ connection: etc, kind: csv, path: /etc }}\n  - {{ connection: files, kind: csv, path: data }}\n  - {{ connection: db, kind: duckdb, path: '{}/x.duckdb' }}\n  - {{ connection: pq, kind: parquet, path: data/missing }}\n",
                outside.display(),
                climb,
                outside.display()
            ),
        );
        write(
            &d,
            "types/t.yaml",
            "entities:\n  - entity: A\n    properties: { id: { type: string, key: true } }\n    source: { connection: abs, table: rows }\n  - entity: U\n    properties: { id: { type: string, key: true } }\n    source: { connection: up, table: rows }\n  - entity: L\n    properties: { id: { type: string, key: true } }\n    source: { connection: linked, table: rows }\n  - entity: E\n    properties: { id: { type: string, key: true } }\n    source: { connection: etc, table: nothing_here }\n  - entity: G\n    properties: { id: { type: string, key: true } }\n    source: { connection: files, table: '../../*' }\n  - entity: D\n    properties: { id: { type: string, key: true } }\n    source: { connection: db, table: t }\n  - entity: P\n    properties: { id: { type: string, key: true } }\n    source: { connection: pq, table: gone }\n  - entity: O\n    properties: { id: { type: string, key: true } }\n    source: { connection: files, table: orders }\n",
        );
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let db = Db::open(&ont).unwrap();
        assert!(db.view("O").is_some(), "inside the space: read as before");
        let mut names = vec!["A", "U", "E", "G", "D"];
        if cfg!(unix) {
            names.push("L");
        }
        for n in names {
            assert!(db.view(n).is_none(), "{} gets no view", n);
            let why = db.skipped.get(n).cloned().unwrap_or_default();
            assert!(why.contains("outside the space's folder") && why.contains("--data-dir"), "{}: {}", n, why);
        }
        assert!(db.skipped.get("P").map(|w| w.starts_with("not found")).unwrap_or(false), "{:?}", db.skipped);
        // the fence: only the file of the one view; nothing outside, and not a missing file
        let allowed = db.query("select current_setting('allowed_paths')::VARCHAR as a", 1).unwrap().rows[0]["a"].as_str().unwrap_or("").to_string();
        let data = std::fs::canonicalize(d.join("data")).unwrap();
        assert!(allowed.contains(&data.join("orders.csv").display().to_string()), "{}", allowed);
        // files, never a folder of ours (DuckDB adds the one it spills to itself)
        let folders = db.query("select current_setting('allowed_directories')::VARCHAR as a", 1).unwrap().rows[0]["a"].as_str().unwrap_or("").to_string();
        assert!(!folders.contains(&data.display().to_string()), "{}", folders);
        assert!(!allowed.contains(&outside.display().to_string()) && !allowed.contains("/etc") && !allowed.contains("missing"), "{}", allowed);
        for f in [outside.join("secret.txt"), PathBuf::from("/etc/hosts")] {
            assert!(db.query(&format!("select * from read_text('{}')", f.display()), 5).is_err(), "{}", f.display());
        }
        assert!(db.query(&format!("select * from read_text('{}/../../../../../../../../etc/hosts')", data.display()), 5).is_err(), "`..` through the data folder");
        assert!(db.query("select count(*) as n from O", 5).is_ok());
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn remote_sources_stay_outside_the_door_and_the_fence_holds() {
        let d = tmp("remote");
        write(&d, "ontology.yaml", "name: t\nformat: 5\n");
        write(&d, "data/orders.csv", "id,total\nO-1,10\n");
        write(&d, "sources/s.yaml", "sources:\n  - { connection: pg, kind: postgres, env: LOREFILE_TEST_PG_URL_UNSET }\n  - { connection: lake, kind: s3, path: s3://nothing/here }\n  - { connection: files, kind: csv, path: data }\n");
        write(&d, "types/t.yaml", "entities:\n  - entity: Order\n    properties: { id: { type: string, key: true } }\n    source: { connection: pg, table: orders }\n  - entity: Event\n    properties: { id: { type: string, key: true } }\n    source: { connection: lake, table: events }\n  - entity: Local\n    properties: { id: { type: string, key: true }, total: number }\n    source: { connection: files, table: orders }\n");
        let ont = Ontology::from_raw(loader::load(&d).unwrap());
        let db = Db::open(&ont).unwrap();
        assert!(db.view("Order").is_none() && db.view("Event").is_none(), "remote kinds get no view");
        assert!(db.unreadable.get("Order").map(|k| k == "postgres").unwrap_or(false), "{:?}", db.unreadable);
        assert!(db.view("Local").is_some());
        assert!(db.fenced, "declaring a remote source never opens the fence");
        let outside = if cfg!(windows) { "C:/Windows/win.ini" } else { "/etc/passwd" };
        assert!(db.query(&format!("select * from read_text('{}')", outside), 5).is_err());
        assert!(db.query("install httpfs", 5).is_err());
        assert!(db.query("select total from Local", 5).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
