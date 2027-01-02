//! The data door. Inline `instances:`, `csv` connections and `markdown` folders of notes (#70)
//! are read in plain Rust so `validate` can check real rows with no engine at all. Every other
//! readable kind (`parquet`, `duckdb`, `postgres`, `s3`/`httpfs`) goes through
//! DuckDB (`duck.rs`), opened lazily on first use and shared for the life of the
//! process. The interface is the same whichever path a type takes. Rows are read in place and
//! never written.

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
    /// Per entity read from a markdown source: the notes passed over, and why (#70).
    skipped: RefCell<HashMap<String, Skipped>>,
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
    pub db: &'a std::sync::Mutex<Option<Arc<Db>>>,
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

// ---------------------------------------------------------------------------
// A folder of Markdown notes as rows (`kind: markdown`, #70)
// ---------------------------------------------------------------------------

/// The front matter's closing `---` is looked for in this many lines.
pub const FRONT_MATTER_LINES: usize = 200;
/// At most this many notes are read from one folder (and looked at under a notes view's folder).
pub const MAX_NOTES: usize = 5_000;
/// A note larger than this is never read.
pub const MAX_NOTE_BYTES: u64 = 1024 * 1024;

/// Why a markdown source passed a note over (`Skipped`), in a note keeper's words.
pub const NO_FRONT_MATTER: &str = "no front matter";
pub const UNREADABLE_FRONT_MATTER: &str = "front matter that can't be read";
pub const NOT_KEY_VALUE: &str = "front matter that isn't `key: value` lines";
pub const DUPLICATE_KEY: &str = "a key another note has";
pub const NOT_UTF8: &str = "not UTF-8";
pub const TOO_LARGE: &str = "over 1 MB";
pub const UNREADABLE: &str = "unreadable";
pub const WRITTEN_BY_LOREFILE: &str = "written by Lorefile";
pub const OUTSIDE_LINK: &str = "a link to a file outside the space";
pub const PAST_MAX_NOTES: &str = "past the first 5,000 notes";
/// (counted, and never named: the file may be a private definition's)
pub const HOLDS_DEFINITIONS: &str = "a .yaml file, which holds definitions";

/// Is a reason a note was passed over a mistake someone can fix (W167)? A note with no front
/// matter is a person's own note (a README, a meeting note), and one Lorefile wrote is a
/// definition, as a `.yaml` file is: none is a row, and none is wrong, so they are counted and not warned about.
pub fn is_mistake(why: &str) -> bool {
    why != NO_FRONT_MATTER && why != WRITTEN_BY_LOREFILE && why != HOLDS_DEFINITIONS
}

/// The reason for a note whose key is empty: "no `client`".
pub fn no_key(keys: &[String]) -> String {
    format!("no `{}`", keys.join("`, `"))
}

/// A note's front matter and body: the text between its first line, `---`, and the next `---`
/// within `FRONT_MATTER_LINES` lines, and what follows. `None` when it has none. A byte-order mark
/// and Windows line ends are read past. One reader for the notes view (`markdown::parse_note`) and
/// a markdown source (#70), so both find the same front matter in the same note.
pub fn front_matter(text: &str) -> Option<(String, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    let mut lines = text.split('\n');
    if lines.next().map(|l| l.trim_end()) != Some("---") {
        return None;
    }
    let rest: Vec<&str> = text.split('\n').skip(1).collect();
    let close = rest.iter().take(FRONT_MATTER_LINES).position(|l| l.trim_end() == "---")?;
    Some((rest[..close].join("\n"), rest[close + 1..].join("\n")))
}

/// Is this a source of Markdown notes (#70)?
pub fn is_markdown(src: &SourceDef) -> bool {
    src.kind.trim().eq_ignore_ascii_case("markdown")
}

/// A markdown source's `key_from` that is not read (W167): it takes `filename`, and any other
/// value is passed over, so each note's key comes from its front matter.
pub fn key_from_problem(src: &SourceDef) -> Option<String> {
    let v = yaml_text(src.config.get("key_from")?);
    if v.trim().eq_ignore_ascii_case("filename") {
        return None;
    }
    Some(format!(
        "source `{}`: `key_from` takes `filename`, and `{}` is not read, so each note's key comes from its front matter. Write `key_from: filename` to key each note by its file name, or take the setting out",
        src.connection,
        v.trim()
    ))
}

/// The notes passed over by a markdown source (#70): how many for each reason, in the order first
/// met, and each note by file name with its reason (those past `MAX_NOTES` are counted, not named).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skipped {
    pub by: IndexMap<String, usize>,
    pub notes: Vec<(String, String)>,
}

impl Skipped {
    fn add(&mut self, why: &str, file: &str) {
        *self.by.entry(why.to_string()).or_default() += 1;
        self.notes.push((file.to_string(), why.to_string()));
    }

    fn add_unnamed(&mut self, why: &str, n: usize) {
        if n > 0 {
            *self.by.entry(why.to_string()).or_default() += n;
        }
    }

    pub fn total(&self) -> usize {
        self.by.values().sum()
    }

    /// Only the notes passed over for a mistake (`is_mistake`): what W167 says.
    pub fn mistakes(&self) -> Skipped {
        Skipped {
            by: self.by.iter().filter(|(w, _)| is_mistake(w)).map(|(w, n)| (w.clone(), *n)).collect(),
            notes: self.notes.iter().filter(|(_, w)| is_mistake(w)).cloned().collect(),
        }
    }

    /// The first `n` notes, each with its reason: "Bad.md: front matter that can't be read".
    pub fn first(&self, n: usize) -> Vec<String> {
        self.notes.iter().take(n).map(|(f, w)| format!("{}: {}", f, w)).collect()
    }

    /// "2 notes skipped: no front matter", or with several reasons "3 notes skipped: no front
    /// matter (2), a key another note has (1)".
    pub fn words(&self) -> String {
        let n = self.total();
        let notes = if n == 1 { "1 note skipped".to_string() } else { format!("{} notes skipped", grouped(n as u64)) };
        let why: Vec<String> = if self.by.len() == 1 { self.by.keys().cloned().collect() } else { self.by.iter().map(|(w, c)| format!("{} ({})", w, c)).collect() };
        format!("{}: {}", notes, why.join(", "))
    }

    /// As `where_is` gives it: the count, the words, the count by reason and the first three
    /// notes with their reasons.
    pub fn json(&self) -> Json {
        json!({ "notes": self.total(), "words": self.words(), "by": self.by, "first": self.first(3) })
    }
}

/// The notes a markdown binding reads, by file name, each with its real path (none for a link to a
/// file outside or a file of definitions, which is counted, never read: why), and how many more there are past
/// `MAX_NOTES`.
type NoteFiles = (Vec<(String, std::result::Result<PathBuf, &'static str>)>, usize);

/// The glob a markdown binding reads: its `table` when it names one (for that entity alone, so two
/// entities can read two sets of notes in one folder), else the source's `glob:`, else `*.md`.
pub fn notes_glob(src: &SourceDef, binding: &TypeSource) -> String {
    let own = binding.table.trim();
    if !own.is_empty() {
        return own.to_string();
    }
    src.config.get("glob").map(yaml_text).map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).unwrap_or_else(|| "*.md".to_string())
}

/// The folder (as the space names it, from its `path:`) and the file-name pattern a markdown
/// binding reads. A glob reads one folder: a part before its last `/` is a folder inside `path:`
/// with no wildcard, and `**` is refused in words.
pub fn notes_at(src: &SourceDef, binding: &TypeSource) -> std::result::Result<(String, String), String> {
    let Some(folder) = src.path.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
        return Err(format!("source `{}` (markdown) names no folder: give it `path: <folder>`, inside the space or a --data-dir folder", src.connection));
    };
    let glob = notes_glob(src, binding);
    if glob.contains("**") {
        return Err(format!("source `{}` reads one folder of notes, and `{}` has `**`, which this release does not read: name the folder in `path:`", src.connection, glob));
    }
    let (sub, pattern) = match glob.rsplit_once('/') {
        Some((d, p)) => (d.trim_matches('/'), p),
        None => ("", glob.as_str()),
    };
    if sub.contains(['*', '?', '[']) {
        return Err(format!("source `{}` reads one folder of notes: in `{}` only the file name may have a wildcard", src.connection, glob));
    }
    let dir = if sub.is_empty() { folder.to_string() } else { format!("{}/{}", folder.trim_end_matches('/'), sub) };
    Ok((dir, pattern.to_string()))
}

/// Where a markdown binding's notes are, as the space names them: `notes/Clients/*.md`.
pub fn notes_words(src: &SourceDef, binding: &TypeSource) -> String {
    match notes_at(src, binding) {
        Ok((dir, pattern)) => format!("{}/{}", dir.trim_end_matches('/'), pattern),
        Err(_) => notes_glob(src, binding),
    }
}

/// Does a file name match a glob's pattern: `*` any run of characters, `?` one, anything else
/// itself? A name starting with `.` matches only a pattern that does.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) && p[pi] != '*' {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// One note's front matter as a map (with each top-level number as written, `raw_scalars`), or why
/// it is passed over.
fn read_note(path: &std::path::Path) -> std::result::Result<(serde_yaml::Mapping, HashMap<String, String>), &'static str> {
    let meta = std::fs::metadata(path).map_err(|_| UNREADABLE)?;
    if meta.len() > MAX_NOTE_BYTES {
        return Err(TOO_LARGE);
    }
    let bytes = std::fs::read(path).map_err(|_| UNREADABLE)?;
    let text = String::from_utf8(bytes).map_err(|_| NOT_UTF8)?;
    let (yaml, _) = front_matter(&text).ok_or(NO_FRONT_MATTER)?;
    // `---` then `---` with nothing between: front matter with no `key: value` line
    if yaml.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
        return Err(NOT_KEY_VALUE);
    }
    // brackets nested past what any parser is let read are refused before one reads them
    if crate::plainyaml::too_deep("", &yaml).is_some() {
        return Err(UNREADABLE_FRONT_MATTER);
    }
    let doc: serde_yaml::Value = serde_yaml::from_str(&yaml).map_err(|_| UNREADABLE_FRONT_MATTER)?;
    let map = doc.as_mapping().cloned().ok_or(NOT_KEY_VALUE)?;
    // a note the notes view wrote is a definition, not a row
    if map.get(serde_yaml::Value::String("lorefile".into())).is_some_and(|v| v.is_mapping()) {
        return Err(WRITTEN_BY_LOREFILE);
    }
    Ok((map, raw_scalars(&yaml)))
}

/// Each top-level `key: value` of front matter whose value is a plain scalar on its line, as
/// written (a comment after it left off): what a number was before YAML read it, so `code: 007`
/// in a text field is "007" and `rate: 2.50` is "2.50", as a csv cell would be.
fn raw_scalars(yaml: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in yaml.lines() {
        if line.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((k, v)) = line.split_once(": ") else { continue };
        let v = v.split(" #").next().unwrap_or("").trim();
        if v.is_empty() || v.starts_with(['[', '{', '|', '>', '&', '*', '!', '"', '\'', '#']) {
            continue;
        }
        out.insert(k.trim().trim_matches(|c| c == '"' || c == '\'').to_string(), v.to_string());
    }
    out
}

/// A front-matter value as a csv cell would hold it: a number or yes/no as its text (a number as
/// written, `raw`, when the line said it plainly), so the field's declared type decides what it
/// is, never YAML's guess; a list or a map as JSON.
fn front_value(v: &serde_yaml::Value, raw: Option<&str>) -> Json {
    match v {
        serde_yaml::Value::Null => Json::Null,
        serde_yaml::Value::String(s) => json!(s),
        serde_yaml::Value::Number(n) => json!(raw.map(str::to_string).unwrap_or_else(|| n.to_string())),
        serde_yaml::Value::Bool(b) => json!(b.to_string()),
        serde_yaml::Value::Tagged(t) => front_value(&t.value, None),
        other => yaml_to_json(other),
    }
}

/// The recipe for rows read from notes here: `instances` (SQL does not read notes in this release).
pub fn notes_recipe(entity: &str) -> Json {
    json!({ "how": "read_here", "words": format!("Readable here: instances(type=\"{}\") lists them, one row a note, read in place.", entity) })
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
    let fields = masked_in(ont, type_name);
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

/// The fields masked in the rows of an entity or of a link's own table, for `instances` and the SQL door alike: its
/// own; its kinds', which its rows carry; for a kind that picks its parent's rows, those of the parent's other kinds
/// that it has no field of. Each goes by its column too, as a link's rows are listed, unless that names a field; and
/// the JSON one is read from is masked whole (`schema::json_around`). In a view without the private definitions, a
/// private kind's count as well (`Ontology::marked_too`).
pub(crate) fn masked_in(ont: &Ontology, name: &str) -> Vec<String> {
    let Some(t) = ont.type_(name) else {
        let marked = |r: &Relationship| -> Vec<String> {
            let fields: Vec<&String> = r.properties.iter().filter(|(_, p)| p.masked()).map(|(f, _)| f).collect();
            let columns = r.source.iter().flat_map(|s| fields.iter().filter_map(|f| s.columns.get(*f)));
            let around = r.source.iter().flat_map(|s| fields.iter().flat_map(|f| json_around(&s.columns, r.properties.keys(), f)));
            fields.iter().copied().chain(columns).cloned().chain(around).collect()
        };
        return ont.relationship(name).into_iter().flat_map(marked).collect();
    };
    let parent = t.rows_of.as_ref().and_then(|p| ont.types.get(p));
    let others = parent.map_or(&[][..], |p| ont.marked_by_kinds(&p.name)).iter().filter(|f| !t.properties.contains_key(*f));
    let mut fields = t.masked_fields();
    fields.extend(ont.marked_by_kinds(&t.name).iter().chain(others).chain(ont.marked_too.get(&t.name).into_iter().flatten()).cloned());
    if fields.is_empty() {
        return fields;
    }
    let bindings: Vec<&TypeSource> = [Some(t), parent].into_iter().flatten().flat_map(read_by).collect();
    let columns = bindings.iter().flat_map(|b| fields.iter().filter_map(|f| b.columns.get(f))).filter(|c| !t.properties.keys().any(|f| f.eq_ignore_ascii_case(c))).cloned();
    // (a kind with rows of its own brings their JSON to its parent's)
    let all_kinds = ont.all_kinds_of(&t.name);
    let of_kinds = all_kinds.iter().filter_map(|k| ont.types.get(k)).flat_map(read_by);
    let around = bindings.iter().copied().chain(of_kinds).flat_map(|b| fields.iter().flat_map(|f| json_around(&b.columns, t.properties.keys(), f)));
    let more: Vec<String> = columns.chain(around).collect();
    fields.extend(more);
    let mut once: std::collections::HashSet<String> = std::collections::HashSet::new();
    fields.retain(|f| once.insert(f.clone()));
    fields
}

/// The bindings an entity's rows may be read by.
pub(crate) fn read_by(t: &TypeDef) -> impl Iterator<Item = &TypeSource> {
    t.source.iter().chain(t.sample.iter())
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
        // in plain words too beside a document database's match (0.4.37 review): a small model reads this one first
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
        let mut rc = json!({
            "how": "call", "connection": b.connection, "server": server, "tool": b.tool, "params": b.params, "key": key,
            "query": format!("{} {}", b.tool, params),
            "words": format!("Call tool `{}` on the `{}` MCP server with params {}; that server returns the rows, this ontology says what they mean.", b.tool, server, params),
        });
        // where a person connects it and how they sign in (0.4.37), for when the AI doesn't have the server
        if let Some(c) = crate::mcp_source::connect_block(ont, &b.connection) {
            rc["connect"] = c;
        }
        // the server didn't list this tool, or an argument it passes, when an AI last sent its tool list (0.4.37)
        if let Some(n) = crate::mcp_tools::note(ont, &b.connection, &b.tool, b.params.keys()) {
            rc["tools_note"] = json!(n);
        }
        return rc;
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
    // a document database (0.4.37): the collection and the match, in its own words
    if DOCUMENT_KINDS.contains(&kind.as_str()) {
        return documents_recipe(src, &kind, b, &key);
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

/// The kinds of document database (0.4.37): a binding's `table` is the collection (a table, for DynamoDB) and its
/// `filter` the match.
pub const DOCUMENT_KINDS: [&str; 4] = ["mongodb", "mongo", "firestore", "dynamodb"];

/// How an agent reads a binding on a document database (0.4.37, `specs/2026-12-24-mcp-sources.md`, Part 6), in its
/// own terms: the collection (a table, for DynamoDB), the database when the source names one (`database:`, left out
/// when it could be a secret or names an environment variable), and the match, read-only with the agent's own
/// document-database MCP.
fn documents_recipe(src: Option<&SourceDef>, kind: &str, b: &TypeSource, key: &str) -> Json {
    let what = if kind == "dynamodb" { "table" } else { "collection" };
    let database = src
        .and_then(|s| s.config.get("database"))
        .filter(|v| crate::sources::could_be_secret("database", v).is_none() && crate::sources::env_name("database", v).is_none())
        .and_then(crate::site::text)
        .filter(|d| crate::site::sayable(d));
    // "any of" in the database's own terms (0.4.37 review): MongoDB's `$in`; Firestore and DynamoDB take the list and
    // are told their own word for it
    let mongo = matches!(kind, "mongodb" | "mongo");
    let matching: serde_json::Map<String, Json> = b
        .filter
        .iter()
        .map(|(f, vs)| {
            let vals: Vec<Json> = vs.all().iter().map(|v| serde_json::to_value(v).unwrap_or(Json::Null)).collect();
            (f.clone(), match vals.len() {
                1 => vals[0].clone(),
                _ if mongo => json!({ "$in": vals }),
                _ => json!(vals),
            })
        })
        .collect();
    let table = b.table.trim();
    let mut words = format!("Read {} `{}`", what, table);
    if let Some(d) = &database {
        words.push_str(&format!(" in database `{}`", d));
    }
    if !matching.is_empty() {
        words.push_str(&format!(", matching {}", Json::Object(matching.clone())));
    }
    words.push_str(", with your document-database MCP (read-only). This ontology says what the fields mean.");
    if matching.values().any(Json::is_array) {
        words.push_str(if kind == "dynamodb" { " A list in the match means any of its values: `IN` in DynamoDB's filter expression." } else { " A list in the match means any of its values: Firestore's `in` operator." });
    }
    let mut j = json!({ "how": "documents", "connection": b.connection, "kind": kind, "table": table });
    j[what] = json!(table);
    if let Some(d) = database {
        j["database"] = json!(d);
    }
    if !matching.is_empty() {
        j["match"] = Json::Object(matching);
    }
    j["key"] = json!(key);
    j["read_only"] = json!(true);
    j["words"] = json!(words);
    j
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
    // rows read from notes have no SQL view in this release (#70)
    let here = !base.instances.is_empty() || crate::references::rows_binding(ont, base).and_then(|b| ont.sources.get(&b.connection)).map(|s| crate::sources::readable_kind(&s.kind) && !is_markdown(s)).unwrap_or(false);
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
            skipped: RefCell::new(HashMap::new()),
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

    /// The process-wide DuckDB, opened on first use, and again once a pattern a source reads
    /// (`orders_*.csv`) finds other files than then. Opening never retries: a failure is
    /// remembered and reported on every later call.
    #[cfg(feature = "duckdb")]
    pub fn db(&self) -> Result<Arc<Db>> {
        self.db
            .get_or_init(|| {
                let kept = self.shared.as_ref().and_then(|sh| sh.db.lock().unwrap_or_else(|e| e.into_inner()).clone());
                if let Some(db) = kept.filter(|db| db.current()) {
                    return Ok(db);
                }
                let opened = Db::open(self.ont).map(Arc::new).map_err(|e| format!("{:#}", e));
                if let Some(sh) = &self.shared {
                    match &opened {
                        Ok(db) => {
                            *sh.db.lock().unwrap_or_else(|e| e.into_inner()) = Some(db.clone());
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
        let mut p = self.ont.rows_root().join(folder);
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
        match crate::sources::fence(self.ont.rows_root(), &p) {
            Ok(f) => Ok(f.path),
            Err(why) => crate::sources::unfenced_words(&src.connection, &why).map_or(Ok(p), |words| Err(anyhow!("{}", words))),
        }
    }

    fn props_of(t: &TypeDef) -> IndexMap<String, Property> {
        t.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect()
    }

    /// The binding a type's rows are read through, if it resolves: its `sample:` when it has one
    /// (format 3), else its source.
    fn binding_of<'b>(&'b self, t: &'b TypeDef) -> Option<(&'b SourceDef, &'b TypeSource)> {
        // a place for files (`holds: references`, 0.4.17) is never read here: Lorefile keeps only links to them (W174)
        let b = crate::references::rows_binding(self.ont, t)?;
        self.ont.sources.get(&b.connection).map(move |s| (s, b))
    }

    /// When a type's rows here are sample rows (its own `sample:`, or its parent's for a kind that
    /// picks the parent's rows), the sentence that says so: "Sample rows (sample_day.bags), not
    /// the real ones: those are in brs." `None` when the rows are the real ones.
    pub fn sample_note(&self, type_name: &str) -> Option<String> {
        let t = self.ont.type_(type_name)?;
        let base = if t.is_where_kind() { t.rows_of.as_ref().and_then(|b| self.ont.types.get(b))? } else { t };
        // sample rows in a place for files are never read (0.4.17)
        let s = base.sample.as_ref().filter(|s| !self.ont.sources.get(&s.connection).is_some_and(crate::references::is_store))?;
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

    /// Does this entity's own csv file hold more than `n` rows? Counted without reading them into
    /// rows, stopping at `n + 1`, so a task summary passes a large file over quickly (#69). Rows
    /// already read are counted as read. Inline rows, notes (at most `MAX_NOTES`) and the kinds
    /// DuckDB reads (at most 10,000) are never more than that here.
    pub fn rows_over(&self, t: &TypeDef, n: usize) -> bool {
        if let Some(rows) = self.cache.borrow().get(&t.name) {
            return rows.len() > n;
        }
        let Some((src, b)) = self.binding_of(t) else { return false };
        if !src.kind.eq_ignore_ascii_case("csv") || b.table.contains('*') {
            return false;
        }
        let Ok(path) = self.readable_file(src, &b.table) else { return false };
        let Ok(mut rdr) = csv::ReaderBuilder::new().flexible(true).from_path(&path) else { return false };
        let mut rec = csv::ByteRecord::new();
        let mut count = 0usize;
        while rdr.read_byte_record(&mut rec).unwrap_or(false) {
            count += 1;
            if count > n {
                return true;
            }
        }
        false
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
            Some((src, _)) => src.kind.eq_ignore_ascii_case("csv") || is_markdown(src) || duck_kind(&src.kind),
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

    /// An entity's own `instances:` as written, its private values too where this is the view that leaves them out
    /// (`Ontology::written`): only to pick a kind's rows by, and to read what the kind itself shows.
    fn written<'t>(&'t self, t: &'t TypeDef) -> &'t [IndexMap<String, serde_yaml::Value>] {
        self.ont.written.get(&t.name).unwrap_or(&t.instances)
    }

    /// The rows written in the entity's own `instances:`. A field it declares that a row leaves
    /// out reads as null, as a file's missing column does (0.3.4, B2): one area adding a field to
    /// another's entity breaks none of its rows. A check whose rule reads one says so.
    fn inline_rows(&self, t: &TypeDef) -> Vec<Record> {
        self.written(t)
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
            let rows = self.inline_rows(base);
            let Some(i) = rows.iter().position(|r| crate::rules::composite_key_of(r, base).eq_ignore_ascii_case(key.trim())) else { return Vec::new() };
            let inst = &self.written(base)[i];
            return t.properties.keys().filter(|p| !inst.keys().any(|k| k.eq_ignore_ascii_case(p))).cloned().collect();
        }
        let hit = self.written(base).iter().find(|inst| {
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

    /// The rows of a markdown source (#70): one per note in its folder whose name matches the glob
    /// (the binding's `table` when it names one, else the source's `glob:`, else `*.md`; one
    /// folder, no `**`), in file-name order. A note's front matter (between its first two `---`
    /// lines, read by `front_matter`, the notes view's reader) is its row: each key is a column,
    /// mapped to a field through `columns:` (else the field's own name, capitals ignored), typed by
    /// the field's declared type as a csv cell is, never by YAML's guess (`90` in a text field is
    /// the text "90"), with `filter:` and `convert:` applied. A key no field reads is kept as text,
    /// as a csv file's extra column is. With `key_from: filename` the key field is the note's file
    /// name without `.md`, as written. The body is not read.
    ///
    /// The folder is fenced as a csv file is (inside the space or a `--data-dir`), and so is each
    /// note, by where it really is, so a link inside the folder never reads past it, whatever its
    /// name. A note with no front matter, front matter that can't be read or isn't `key: value`
    /// lines, no key, a key another note already has, or that is not UTF-8, is larger than
    /// `MAX_NOTE_BYTES`, was written by Lorefile (a `lorefile:` map), is a link to a file outside or
    /// comes past the first `MAX_NOTES` is passed over and counted, never an error: one stray file
    /// takes no row offline.
    fn markdown_rows(&self, src: &SourceDef, binding: &TypeSource, props: &IndexMap<String, Property>, keys: &[String]) -> Result<(Vec<Record>, Skipped)> {
        let mut skipped = Skipped::default();
        let (files, past) = self.note_files(src, binding)?;
        let key_from_file = src.config.get("key_from").map(yaml_text).is_some_and(|k| k.trim().eq_ignore_ascii_case("filename"));
        let col_for: IndexMap<String, String> = props.keys().map(|p| (p.clone(), binding.columns.get(p).cloned().unwrap_or_else(|| p.clone()))).collect();
        let mut rows = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (name, path) in files {
            // a link to a file outside is counted where it falls, never read; a file of definitions too
            let path = match path {
                Ok(path) => path,
                Err(HOLDS_DEFINITIONS) => {
                    skipped.add_unnamed(HOLDS_DEFINITIONS, 1);
                    continue;
                }
                Err(why) => {
                    skipped.add(why, &name);
                    continue;
                }
            };
            let (map, raw) = match read_note(&path) {
                Ok(m) => m,
                Err(why) => {
                    skipped.add(why, &name);
                    continue;
                }
            };
            let get = |col: &str| -> Option<(String, &serde_yaml::Value)> { map.iter().find(|(k, _)| yaml_text(k).eq_ignore_ascii_case(col)).map(|(k, v)| (yaml_text(k), v)) };
            // a key, or a path inside a map a key holds (`client.plan`), as a csv file's JSON column
            let cell = |col: &str| -> Option<Json> {
                if let Some((k, v)) = get(col) {
                    return Some(front_value(v, raw.get(&k).map(String::as_str)));
                }
                let (head, path) = TypeSource::path_of(col)?;
                json_path(&serde_json::to_string(&yaml_to_json(get(head)?.1)).ok()?, path)
            };
            if !binding.filter.is_empty() && !filter_keeps(&binding.filter, cell) {
                continue;
            }
            let mut rec = Record::new();
            for (p, col) in &col_for {
                let v = match cell(col) {
                    Some(v) => {
                        let v = match binding.convert.get(p) {
                            Some(c) => convert_value(v, c, &props[p]),
                            None => v,
                        };
                        // a list or a map in a field that is not json reads as its text, as a cell would
                        let v = if !matches!(props[p].kind.as_str(), "json") && (v.is_array() || v.is_object()) { json!(v.to_string()) } else { v };
                        coerce_json(v, &props[p])
                    }
                    None => Json::Null,
                };
                rec.insert(p.clone(), v);
            }
            if key_from_file {
                if let [kp] = keys {
                    let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| name.clone());
                    let v = props.get(kp).map(|prop| coerce(&stem, prop)).unwrap_or_else(|| json!(stem));
                    let at = rec.keys().find(|k| k.eq_ignore_ascii_case(kp)).cloned().unwrap_or_else(|| kp.clone());
                    rec.insert(at, v);
                }
            }
            // the keys no field reads, kept as text, so rules can use them
            for (k, v) in map.iter() {
                let k = yaml_text(k);
                if !col_for.values().any(|c| c.eq_ignore_ascii_case(&k)) && !rec.keys().any(|r| r.eq_ignore_ascii_case(&k)) {
                    let v = match front_value(v, raw.get(&k).map(String::as_str)) {
                        Json::Null => Json::Null,
                        Json::String(s) => json!(s),
                        other => json!(other.to_string()),
                    };
                    rec.insert(k, v);
                }
            }
            // one row per key: a note with no key is not a row (a template, a daily note), and a
            // second note with a key already read is passed over
            if !keys.is_empty() {
                let key: Vec<String> = keys.iter().map(|k| rec.iter().find(|(f, _)| f.eq_ignore_ascii_case(k)).map(|(_, v)| match v { Json::String(s) => s.trim().to_lowercase(), Json::Null => String::new(), o => o.to_string() }).unwrap_or_default()).collect();
                if key.iter().all(|k| k.is_empty()) {
                    skipped.add(&no_key(keys), &name);
                    continue;
                }
                if !seen.insert(key.join("|")) {
                    skipped.add(DUPLICATE_KEY, &name);
                    continue;
                }
            }
            rows.push(rec);
        }
        skipped.add_unnamed(PAST_MAX_NOTES, past);
        Ok((rows, skipped))
    }

    /// The notes a markdown binding reads: (file name, real path), sorted by name, at most
    /// `MAX_NOTES`, and how many more there are. The folder and each note fenced by where it really
    /// is; a folder that is not there, or outside, says so, and a note that is a link to a file
    /// outside has no path (it is counted, never read).
    fn note_files(&self, src: &SourceDef, binding: &TypeSource) -> Result<NoteFiles> {
        let (dir, pattern) = notes_at(src, binding).map_err(|e| anyhow!("{}", e))?;
        let folder = self.ont.rows_root().join(&dir);
        let real = match crate::sources::fence(self.ont.rows_root(), &folder) {
            Ok(f) => f.path,
            Err(why) => anyhow::bail!("{}", crate::sources::unfenced_words(&src.connection, &why).unwrap_or_else(|| format!("folder not found: {}", folder.display()))),
        };
        if !real.is_dir() {
            anyhow::bail!("{} is not a folder", folder.display());
        }
        let mut names: Vec<String> = std::fs::read_dir(&real)
            .with_context(|| format!("reading {}", folder.display()))?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| glob_match(&pattern, n))
            .collect();
        names.sort();
        let past = names.len().saturating_sub(MAX_NOTES);
        let mut out = Vec::new();
        for n in names.into_iter().take(MAX_NOTES) {
            // each note fenced too, by where it really is: a link in the folder to a file outside
            // is never read, whatever its name
            match crate::sources::fence(self.ont.rows_root(), &real.join(&n)) {
                Ok(f) if f.path.is_file() => out.push((n, Ok(f.path))),
                Ok(_) => {}
                Err(crate::sources::Unfenced::Missing) => {}
                Err(crate::sources::Unfenced::Definitions) => out.push((n, Err(HOLDS_DEFINITIONS))),
                Err(_) => out.push((n, Err(OUTSIDE_LINK))),
            }
        }
        Ok((out, past))
    }

    /// For an entity read from a markdown source, the notes passed over, in words ("2 notes
    /// skipped: no front matter"); `None` when none was (or its rows are not notes).
    pub fn skipped_note(&self, type_name: &str) -> Option<String> {
        self.skipped_notes(type_name).map(|s| s.words())
    }

    /// The notes an entity read from a markdown source passed over, when any was: its rows are
    /// read first when they haven't been.
    pub fn skipped_notes(&self, type_name: &str) -> Option<Skipped> {
        let t = self.ont.type_(type_name)?;
        let base = t.rows_of.as_ref().filter(|_| t.is_where_kind()).and_then(|b| self.ont.types.get(b)).unwrap_or(t);
        let (src, _) = self.binding_of(base)?;
        if !is_markdown(src) {
            return None;
        }
        if !self.skipped.borrow().contains_key(&base.name) {
            self.instances(&base.name).ok()?;
        }
        self.skipped.borrow().get(&base.name).filter(|s| s.total() > 0).cloned()
    }

    /// All rows for a type: inline instances first, then its source if readable here. In the view without the private
    /// definitions, without the values that are not its reader's (`Ontology::hidden_columns`).
    pub fn instances(&self, type_name: &str) -> Result<Vec<Record>> {
        let mut rows = self.whole_rows(type_name)?;
        self.leave_out(type_name, &mut rows);
        Ok(rows)
    }

    /// Takes what an entity's reader may not see out of its rows, in the view without the private definitions.
    fn leave_out(&self, type_name: &str, rows: &mut [Record]) {
        if let Some(h) = self.ont.type_(type_name).and_then(|t| self.ont.hidden_columns.get(&t.name)) {
            crate::private::strip_keys(rows, h);
        }
    }

    /// `instances`, with every value there is: what a kind picks its rows from.
    fn whole_rows(&self, type_name: &str) -> Result<Vec<Record>> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        if let Some(rows) = self.cache.borrow().get(&t.name) {
            return Ok(rows.clone());
        }
        let props = Self::props_of(t);
        // a kind that picks its parent's rows: the parent's rows that match, never a union
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or_default();
            let rows: Vec<Record> = if self.ont.types.contains_key(&base) { self.whole_rows(&base)? } else { vec![] };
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
        let mut rows = self.inline_rows(t);
        // `rows: kinds` (format 4): the rows of each kind, each read through its own binding
        if t.rows_are_kinds() {
            for k in self.row_kinds(t) {
                rows.extend(self.whole_rows(&k)?);
            }
            self.cache.borrow_mut().insert(t.name.clone(), rows.clone());
            return Ok(rows);
        }
        let mut bound: Vec<Record> = Vec::new();
        if let Some((src, binding)) = self.binding_of(t) {
            if src.kind.eq_ignore_ascii_case("csv") {
                bound.extend(self.csv_rows(src, binding, &props)?);
            } else if is_markdown(src) {
                let (notes, skipped) = self.markdown_rows(src, binding, &props, &t.key_properties())?;
                bound.extend(notes);
                self.skipped.borrow_mut().insert(t.name.clone(), skipped);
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
        let taken: std::collections::HashSet<String> = base.iter().filter_map(&key_of).collect();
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
        let mut row = self.find_whole(type_name, key)?;
        self.leave_out(type_name, row.as_mut_slice());
        Ok(row)
    }

    /// `find`, with every value the row has, as `whole_rows`.
    fn find_whole(&self, type_name: &str, key: &str) -> Result<Option<Record>> {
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
            // (not by a field its reader may not see: a hit would say its value)
            let open: Vec<&str> = ["name", "id"].into_iter().filter(|f| t.properties.contains_key(*f) || !self.ont.hidden_columns.get(&t.name).is_some_and(|h| h.iter().any(|c| c.eq_ignore_ascii_case(f)))).collect();
            rows.iter().find(|r| open.iter().any(|f| r.get(*f).map(matches).unwrap_or(false))).cloned()
        };

        // `rows: kinds`: the key among each kind's rows, by that kind's own key
        if t.rows_are_kinds() {
            return Ok(self.find_kind_whole(&t.name, key)?.map(|(_, r)| r));
        }
        // a `where` kind: the key among its parent's rows, then its `where`
        if t.is_where_kind() {
            let base = t.rows_of.clone().unwrap_or_default();
            if !self.ont.types.contains_key(&base) {
                return Ok(None);
            }
            let props = Self::props_of(t);
            return Ok(self.find_whole(&base, key)?.filter(|r| Self::where_matches(r, &t.where_all, &props)).map(|mut r| {
                type_kind_fields(&mut r, &props);
                null_missing(&mut r, &props);
                r
            }));
        }
        #[cfg(feature = "duckdb")]
        if let Some((src, binding)) = self.binding_of(t) {
            if duck_kind(&src.kind) {
                // inline rows first, then one indexed lookup instead of loading the table
                if let Some(r) = scan(&self.inline_rows(t)) {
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
        Ok(scan(&self.whole_rows(&t.name)?))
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
        Ok(self.find_kind_whole(type_name, key)?.map(|(kind, mut r)| {
            self.leave_out(&kind, std::slice::from_mut(&mut r));
            (kind, r)
        }))
    }

    fn find_kind_whole(&self, type_name: &str, key: &str) -> Result<Option<(String, Record)>> {
        let t = self.ont.type_(type_name).ok_or_else(|| anyhow!("unknown type {}", type_name))?;
        if !t.rows_are_kinds() {
            return Ok(self.find_whole(&t.name, key)?.map(|r| (t.name.clone(), r)));
        }
        for k in self.row_kinds(t) {
            if let Some((deepest, r)) = self.find_kind_whole(&k, key)? {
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
        // bound to a place for files (0.4.17, W174): nothing is read from it, whatever its kind
        if let Some(place) = crate::references::bound_place(self.ont, base) {
            j["readable_here"] = json!(false);
            j["place_for_files"] = json!(place);
            j["hint"] = json!(format!("{} is bound to `{}`, a place for files (`holds: references`): Lorefile never reads the files there for rows (W174). Bind it to where its rows live.", base.name, place));
            if let Some(o) = j.as_object_mut() {
                o.remove("recipe");
                if base.sample.as_ref().is_some_and(|b| b.connection == place) {
                    o.remove("sample");
                }
            }
        }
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
        // what the AI does at the place its rows live, in the words the page and summary use (0.4.17)
        if let Some(s) = j["connection"].as_str().and_then(|c| self.ont.sources.get(c)) {
            j["ai"] = json!(crate::sources::marks(s));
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
                // a kind on a system that doesn't exist yet says so, as its own answer does (0.4.14 review)
                let not_yet = kj["system_status"].as_str().map(|st| format!(", a system that is {} and doesn't exist yet", st)).unwrap_or_default();
                words.push(format!("{}{} (key {}{})", k, at, kj["key"].as_str().unwrap_or("?"), not_yet));
                let mut kind = json!({ "kind": k, "connection": kj["connection"], "table": kj["table"], "tool": kj.get("tool"), "key": kj["key"], "readable_here": kj["readable_here"] });
                if let Some(st) = kj.get("system_status") {
                    kind["system_status"] = st.clone();
                }
                kinds.push(kind);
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
            let words = self.ont.where_said(t);
            let all = !t.where_all.keys().any(|f| self.ont.picks_by_hidden(t, f));
            let mut parent = if self.ont.types.contains_key(&base) { self.where_is(&base)? } else { json!({}) };
            j["kind_of"] = json!(t.parent);
            j["rows_of"] = json!(base);
            let mut shown: serde_json::Map<String, Json> = t.where_all.iter().filter(|(f, _)| !self.ont.picks_by_hidden(t, f)).map(|(f, v)| (f.clone(), json!(v))).collect();
            if !all {
                shown.insert(crate::private::PLACEHOLDER.into(), json!([crate::private::PLACEHOLDER]));
            }
            j["where"] = Json::Object(shown);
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
                // (a reader who can't tell those rows from the rest is given no recipe: it would read them all)
                if !all {
                    j.as_object_mut().and_then(|o| o.remove("recipe"));
                }
                j["hint"] = json!(if all {
                    format!("{}'s rows{} where {}: fetch them with your own connector and keep those.", base, at, words)
                } else {
                    format!("{}'s rows{} where {}: you can't tell which rows those are, so don't count or list them from {}'s. Ask the owner.", base, at, words, base)
                });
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
                    } else if is_markdown(s) {
                        // a folder of notes (#70): one row a note, read in place; the glob is its table
                        let at = crate::sources::mask_userinfo(&notes_words(s, b));
                        j["path"] = json!(at);
                        j["readable_here"] = json!(true);
                        j["recipe"] = notes_recipe(&t.name);
                        // its settings (`glob`, `key_from`), so an agent sees how each note's key is found
                        if !s.config.is_empty() {
                            j["config"] = json!(crate::sources::safe_config(s));
                        }
                        match self.instances(&t.name) {
                            Ok(rows) => {
                                j["row_count"] = json!(rows.len());
                                let mut hint = format!("Notes in {}, one row each, read here: `instances` lists them. Lorefile never writes to them.", at);
                                if let Some(sk) = self.skipped_notes(&t.name) {
                                    hint = format!("{} {}.", hint, sk.words());
                                    j["skipped"] = sk.json();
                                }
                                j["hint"] = json!(hint);
                            }
                            Err(e) => {
                                j["loaded"] = json!(false);
                                j["hint"] = json!(format!("Its notes did not load: {:#}", e));
                            }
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
                    // a shape whose kinds have the rows says where to ask (0.4.34 review), as the page does
                    let kinds = crate::page::kinds_with_rows(self.ont, &t.name, 9);
                    j["hint"] = json!(match kinds.len() {
                        0 => "This type has no data binding; it is a concept only.".to_string(),
                        n => format!("{} has no binding of its own; its kinds have rows: {}{}. Ask where_is about each.", t.name, kinds.iter().take(8).cloned().collect::<Vec<_>>().join(", "), if n > 8 { ", …" } else { "" }),
                    });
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
            // a binding to notes may leave its glob to the source's (#70)
            for b in [t.source.as_ref(), t.sample.as_ref()].into_iter().flatten().filter(|b| b.connection == s.connection && (!b.table.is_empty() || is_markdown(s))) {
                let table = if b.table.is_empty() { notes_glob(s, b) } else { b.table.clone() };
                let names = tables.entry(table).or_default();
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
        let real_root = std::fs::canonicalize(self.ont.rows_root()).unwrap_or_else(|_| self.ont.rows_root().to_path_buf());
        let rel = |p: &std::path::Path| p.strip_prefix(self.ont.rows_root()).or_else(|_| p.strip_prefix(&real_root)).map(|r| r.display().to_string()).unwrap_or_else(|_| p.display().to_string());
        let (mut loaded, mut rows) = (0usize, 0u64);
        let mut missing: Vec<Json> = Vec::new();
        for (table, names) in &tables {
            let got: std::result::Result<u64, String> = if is_markdown(s) {
                // notes: the rows of the first entity reading them, as `instances` reads them
                match names.iter().find_map(|n| self.ont.type_(n)) {
                    Some(t) => self.instances(&t.name).map(|r| r.len() as u64).map_err(|e| e.to_string()),
                    None => Err("no entity reads these notes".to_string()),
                }
            } else if csv {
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
