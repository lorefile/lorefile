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
//! database may touch only the folders they read from (the fence). A space
//! whose fence cannot be set does not get a database at all.

use crate::data::{Column, QueryResult, Record};
use crate::ontology::{Ontology, Relationship};
use crate::schema::*;
use anyhow::{anyhow, bail, Context, Result};
use duckdb::types::ValueRef;
use duckdb::Connection;
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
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
}

pub struct Db {
    conn: Mutex<Connection>,
    /// A second connection to the same database whose search path puts `RAW_SCHEMA` first, so the
    /// same statement reads the unmasked views. Only Lorefile's own SQL runs here (`query_raw`).
    raw_conn: Mutex<Connection>,
    /// Always true for an open database: DuckDB was fenced to the folders the
    /// views read from (no other file, no extension, no network) before any
    /// query ran. A database that cannot be fenced is not opened.
    pub fenced: bool,
    /// Type name, or `From.relationship` for relationships → view.
    views: IndexMap<String, ViewInfo>,
    /// Type/relationship name → why its view could not be created (a real failure: missing file, bad credentials…).
    pub skipped: IndexMap<String, String>,
    /// Type/relationship name → source kind DuckDB does not read (snowflake, bigquery…). Expected, not an error.
    pub unreadable: IndexMap<String, String>,
    has_json: bool,
}

// ---------------- SQL text helpers ----------------

fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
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

// ---------------- builder (runs once at open) ----------------

struct Builder<'c> {
    conn: &'c Connection,
    has_json: bool,
    attached: HashSet<String>,
    views: IndexMap<String, ViewInfo>,
    skipped: IndexMap<String, String>,
    unreadable: IndexMap<String, String>,
    /// The ontology folder as an absolute path, so view paths and the fence agree.
    root: PathBuf,
    /// Folders the local views read from; the only ones queries may touch afterwards.
    local_dirs: HashSet<String>,
}

impl<'c> Builder<'c> {
    /// A file a view may read: where it really is, when that is inside the space's folder or a
    /// `--data-dir` and the file is there; only then is its folder let through the fence. A path
    /// that leaves the folder (`..`, a link, an absolute path) or a file that is not there lets
    /// nothing in, and the view is skipped with why.
    fn fenced(&mut self, src: &SourceDef, p: &Path) -> Result<PathBuf> {
        match crate::sources::fence(&self.root, p) {
            Ok(f) => {
                self.local_dirs.insert(f.dir.display().to_string());
                Ok(f.path)
            }
            Err(crate::sources::Unfenced::Outside(real)) => bail!("{}", crate::sources::outside_words(&src.connection, &real)),
            Err(crate::sources::Unfenced::Missing) => bail!("not found: {}", p.display()),
        }
    }

    fn exec(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql).map_err(|e| anyhow!("{}", e)).with_context(|| format!("running `{}`", truncate_sql(sql)))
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
        if self.attached.contains(alias) {
            return Ok(());
        }
        let opts = if options.is_empty() { "READ_ONLY".to_string() } else { format!("{}, READ_ONLY", options) };
        self.conn
            .execute_batch(&format!("ATTACH {} AS {} ({});", lit(target), ident(alias), opts))
            .map_err(|e| anyhow!("could not attach {}: {}", alias, e))?;
        self.attached.insert(alias.to_string());
        Ok(())
    }


    /// A FROM-able expression for one table of one source, attaching or loading what it needs.
    fn table_ref(&mut self, root: &Path, src: &SourceDef, table: &str) -> Result<String> {
        let kind = src.kind.to_ascii_lowercase();
        match kind.as_str() {
            "csv" => {
                let p = self.fenced(src, &file_in(root, src.path.as_ref(), table, "csv"))?;
                Ok(format!("read_csv({}, header = true)", lit(&p.display().to_string())))
            }
            "parquet" => {
                let p = self.fenced(src, &file_in(root, src.path.as_ref(), table, "parquet"))?;
                Ok(format!("read_parquet({})", lit(&p.display().to_string())))
            }
            "duckdb" => {
                let Some(file) = src.path.as_ref() else { bail!("source `{}` (duckdb) needs `path: <file>.duckdb`", src.connection) };
                let p = self.fenced(src, &root.join(file))?;
                let alias = alias_for(&src.connection);
                self.attach(&alias, &p.display().to_string(), "")?;
                let mut parts: Vec<&str> = vec![alias.as_str()];
                parts.extend(table.split('.'));
                Ok(dotted(&parts))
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
        let from = self.table_ref(root, src, table)?;
        let renames: Vec<String> = columns
            .iter()
            .filter(|(prop, col)| !prop.eq_ignore_ascii_case(col))
            .map(|(prop, col)| format!("{} AS {}", ident(col), ident(prop)))
            .collect();
        let select = if renames.is_empty() {
            format!("SELECT * FROM {}", from)
        } else {
            format!("SELECT * RENAME ({}) FROM {}", renames.join(", "), from)
        };
        Ok((select, from))
    }

    /// A view's select with each personal or restricted field's values masked (null kept null), and
    /// the select itself for Lorefile's own reads; the select as it is when nothing is masked.
    fn masked(&self, t: &TypeDef, select: &str) -> Result<(String, Option<String>)> {
        let fields = t.masked_fields();
        if fields.is_empty() {
            return Ok((select.to_string(), None));
        }
        let cols = self.query_columns(select)?;
        let hits: Vec<&String> = cols.iter().filter(|c| fields.iter().any(|f| f.eq_ignore_ascii_case(c))).collect();
        if hits.is_empty() {
            return Ok((select.to_string(), None));
        }
        let rep: Vec<String> = hits.iter().map(|c| format!("CASE WHEN {} IS NULL THEN NULL ELSE {} END AS {}", ident(c), lit(crate::data::MASKED), ident(c))).collect();
        Ok((format!("SELECT * REPLACE ({}) FROM ({})", rep.join(", "), select), Some(select.to_string())))
    }

    /// The columns a query gives, by DuckDB's `DESCRIBE`.
    fn query_columns(&self, sql: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(&format!("DESCRIBE {}", sql))?;
        let mut rows = stmt.query([])?;
        let mut cols = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            cols.push(name);
        }
        Ok(cols)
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
        let from = self.table_ref(root, src, &b.table)?;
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
        Ok((select, from))
    }

    /// A binding's select without the columns that hold the entity's private fields, for the
    /// space a caller who may not see them reads (`Ontology::hidden_columns`, set by the public
    /// view): the same select when there are none.
    fn without_hidden(&self, ont: &Ontology, t: &TypeDef, select: String) -> Result<String> {
        let Some(hidden) = ont.hidden_columns.get(&t.name).filter(|h| !h.is_empty()) else { return Ok(select) };
        let cols = self.query_columns(&select)?;
        let gone = |c: &String| hidden.iter().any(|h| h.eq_ignore_ascii_case(c));
        if !cols.iter().any(gone) {
            return Ok(select);
        }
        // the columns kept, by name: the view's text (which DuckDB's catalogue hands back) never
        // names a hidden one, as `EXCLUDE (<field>)` would (S2)
        let kept: Vec<String> = cols.iter().filter(|c| !gone(c)).map(|c| ident(c)).collect();
        if kept.is_empty() {
            return Ok(format!("SELECT NULL AS {} FROM ({}) WHERE false", ident("_"), select));
        }
        Ok(format!("SELECT {} FROM ({})", kept.join(", "), select))
    }

    fn type_view(&mut self, ont: &Ontology, t: &TypeDef) -> Result<()> {
        // `rows: kinds` (format 4): its kinds' views, one after the other, by column name
        if t.rows_are_kinds() {
            let kinds: Vec<&TypeDef> = ont.types.values().filter(|k| k.parent.as_deref() == Some(t.name.as_str()) && !k.is_where_kind()).collect();
            let mut parts: Vec<String> = Vec::new();
            let mut raw_parts: Vec<String> = Vec::new();
            for k in kinds {
                match self.views.get(&k.name) {
                    Some(v) => {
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
            self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), parts.join(" UNION ALL BY NAME ")))?;
            self.raw_view(&view, &raw_parts.join(" UNION ALL BY NAME "))?;
            let columns = self.columns_of(&view)?;
            self.views.insert(t.name.clone(), ViewInfo { view, source: "its kinds' rows".into(), columns, raw: None });
            return Ok(());
        }
        // a kind that picks its parent's rows: a view over the parent's view, structured `where`
        // only (identifiers and literals quoted), built before the fence like every view
        if t.is_where_kind() {
            let Some(base) = t.rows_of.as_ref() else { return Ok(()) };
            let Some(parent_view) = self.views.get(base).map(|v| (v.view.clone(), v.source.clone())) else {
                if let Some(k) = self.unreadable.get(base).cloned() {
                    self.unreadable.insert(t.name.clone(), k);
                }
                return Ok(());
            };
            let conds: Vec<String> = t
                .where_all
                .iter()
                .map(|(f, vs)| {
                    let vals: Vec<String> = vs.iter().map(|v| match v {
                        serde_yaml::Value::String(x) => lit(x),
                        serde_yaml::Value::Bool(b) => b.to_string(),
                        serde_yaml::Value::Number(n) => n.to_string(),
                        other => lit(serde_yaml::to_string(other).unwrap_or_default().trim()),
                    }).collect();
                    if vals.len() == 1 { format!("{} = {}", ident(f), vals[0]) } else { format!("{} IN ({})", ident(f), vals.join(", ")) }
                })
                .collect();
            let view = self.free_view_name(&t.name)?;
            self.exec(&format!("CREATE VIEW {} AS SELECT * FROM {} WHERE {}", ident(&view), ident(&parent_view.0), conds.join(" AND ")))?;
            self.raw_view(&view, &format!("SELECT * FROM {} WHERE {}", Self::raw_name(&parent_view.0), conds.join(" AND ")))?;
            let columns = self.columns_of(&view)?;
            self.views.insert(t.name.clone(), ViewInfo { view, source: parent_view.1, columns, raw: None });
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
            // a private field's column is not in the door (format 5 spec, B5)
            let select = self.without_hidden(ont, t, select)?;
            let (shown, raw) = self.masked(t, &select)?;
            self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
            self.raw_view(&view, &select)?;
            let columns = self.columns_of(&view)?;
            self.views.insert(t.name.clone(), ViewInfo { view, source: from, columns, raw });
            return Ok(());
        }
        if t.instances.is_empty() {
            return Ok(()); // a concept with no rows
        }
        // inline rows: the table lives in the raw schema and the view the door shows masks it
        let view = self.free_view_name(&t.name)?;
        let mut cols: Vec<String> = t.properties.keys().cloned().collect();
        for inst in &t.instances {
            for k in inst.keys() {
                if !cols.iter().any(|c| c == k) {
                    cols.push(k.clone());
                }
            }
        }
        let rows: Vec<String> = t
            .instances
            .iter()
            .map(|inst| format!("({})", cols.iter().map(|c| inst.get(c).map(yaml_lit).unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join(", ")))
            .collect();
        self.exec(&format!(
            "CREATE TABLE {} AS SELECT * FROM (VALUES {}) AS t({})",
            Self::raw_name(&view),
            rows.join(", "),
            cols.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")
        ))?;
        let select = format!("SELECT * FROM {}", Self::raw_name(&view));
        let (shown, raw) = self.masked(t, &select)?;
        self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), shown))?;
        let columns = self.columns_of(&view)?;
        self.views.insert(t.name.clone(), ViewInfo { view, source: format!("inline instances in {}", t.file), columns, raw });
        Ok(())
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
        self.exec(&format!("CREATE VIEW {} AS {}", ident(&view), select))?;
        self.raw_view(&view, &select)?;
        let columns = self.columns_of(&view)?;
        self.views.insert(rel.qualified(), ViewInfo { view, source: from, columns, raw: None });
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
        let mut b = Builder { conn: &conn, has_json, attached: HashSet::new(), views: IndexMap::new(), skipped: IndexMap::new(), unreadable: IndexMap::new(), root, local_dirs: HashSet::new() };
        // parents before kinds: a `where` kind's view reads its parent's
        let mut order: Vec<&TypeDef> = ont.types.values().filter(|t| !t.rows_are_kinds()).collect();
        order.sort_by_key(|t| ont.ancestors(&t.name).len());
        // a parent whose rows are its kinds' (format 4) after them, deepest first
        let mut unions: Vec<&TypeDef> = ont.types.values().filter(|t| t.rows_are_kinds()).collect();
        unions.sort_by_key(|t| std::cmp::Reverse(ont.ancestors(&t.name).len()));
        for t in order.into_iter().chain(unions) {
            if let Err(e) = b.type_view(ont, t) {
                b.skipped.insert(t.name.clone(), format!("{:#}", e));
            }
        }
        for r in &ont.relationships {
            if r.source.is_none() {
                continue;
            }
            if let Err(e) = b.rel_view(ont, r) {
                b.skipped.insert(r.qualified(), format!("{:#}", e));
            }
        }
        b.ontology_tables(ont)?;
        // The fence. Everything the views need is set up; from here on a query
        // may read only the folders those views point at: no other file on the
        // machine, no extension install, no network. `lock_configuration` stops
        // a query from switching it back on. No fence, no database: fail closed.
        let mut dirs: Vec<String> = b.local_dirs.iter().map(|d| format!("{}/", d.trim_end_matches('/'))).collect();
        dirs.sort();
        let sql = format!("SET allowed_directories = {}; SET enable_external_access = false; SET lock_configuration = true;", lit_list(&dirs));
        conn.execute_batch(&sql).map_err(|e| anyhow!("DuckDB could not be fenced to the data folders, so no SQL door was opened: {}", e))?;
        let fenced = true;
        let (views, skipped, unreadable) = (b.views, b.skipped, b.unreadable);
        Ok(Db { conn: Mutex::new(conn), raw_conn: Mutex::new(raw_conn), fenced, views, skipped, unreadable, has_json })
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
        let limit = if limit == 0 { MAX_ROWS } else { limit.min(MAX_ROWS) };
        let conn = self.conn();
        let mut r = self.select_on(&conn, &sql, limit)?;
        // only real failures are worth a warning; kinds DuckDB never reads are listed by `tables`
        for (name, why) in &self.skipped {
            r.warnings.push(format!("{} could not be attached: {}", name, why));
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
        let mut r = self.select_on(&conn, &sql, limit)?;
        for (name, why) in &self.skipped {
            r.warnings.push(format!("{} could not be attached: {}", name, why));
        }
        Ok(r)
    }

    /// Column names and DuckDB types of a SELECT, without running it.
    fn describe(&self, conn: &Connection, sql: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = conn.prepare(&format!("DESCRIBE SELECT * FROM ({}) AS q", sql)).map_err(|e| anyhow!("{}", e))?;
        let mut rows = stmt.query([]).map_err(|e| anyhow!("{}", e))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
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
        let mut stmt = conn.prepare(&final_sql).map_err(|e| anyhow!("{}", e))?;
        let mut rows = stmt.query([]).map_err(|e| anyhow!("{}", e))?;
        let mut out: Vec<Record> = Vec::new();
        let mut truncated = false;
        while let Some(row) = rows.next()? {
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
        // the fence: only the space's own data folder; nothing outside, and not a missing file's folder
        let allowed = db.query("select current_setting('allowed_directories')::VARCHAR as a", 1).unwrap().rows[0]["a"].as_str().unwrap_or("").to_string();
        let data = std::fs::canonicalize(d.join("data")).unwrap();
        assert!(allowed.contains(&data.display().to_string()), "{}", allowed);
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
