//! Sheets in: `lorefile import --from-sheets`, `--from-schema` and `--template sheets`
//! (specs/2026-11-28-readiness-build-spec.md, Part 7, decision 15; the airport example's Part 7).
//!
//! A large model is easier to type in a spreadsheet than as 2,000 YAML files. The sheets are a
//! folder of CSV files (or one sub-folder of them per area, all read together) or one `.xlsx`
//! workbook with one tab per sheet. The importer reads them into the Part 6 layout (one entity per
//! file under `types/<area>/<sub-area>/`, field sets under `fields/`, at most 50 guardrails a file,
//! areas in each entity's `domain:`), writes every text YAML-safe, and makes the owners teams in
//! `people.yaml`. Like the other importers nothing is written unless the result compiles, and
//! `--report` lists what was guessed, dropped or left for a person.
//!
//! Where it lands: a new or empty folder is written directly, everything graded "proposed". A space
//! that already has content gets one proposal on its own `imports/<id>` branch (`crate::bundle`),
//! so `main` and the folder stay as they are until a person accepts it.
//!
//! The ontology never executes and never holds credentials: a sources sheet with a password, a
//! token or a key in it is refused, and `--from-schema` reads a column list someone exported; it
//! never connects to the database.

use crate::edit;
use crate::ontology::{snake, Ontology};
use crate::schema::AREA_SEP;
use crate::validate;
use anyhow::{anyhow, bail, Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

// ===========================================================================
// The sheets and their columns
// ===========================================================================

/// Every sheet the importer reads, in the template's order, each with the columns it reads.
pub const SHEETS: &[(&str, &[&str])] = &[
    ("space", &["name", "version", "description", "namespace"]),
    ("areas", &["area", "sub_area", "description", "owner", "reviewer", "color"]),
    ("sources", &["connection", "kind", "description", "server", "path", "tool", "database", "schema", "topic", "project", "dataset", "account", "warehouse", "region", "catalog", "auth", "owner", "authority", "sensitivity", "retention"]),
    ("field_sets", &["set", "field", "type", "description", "unit", "values"]),
    ("entities", &["name", "area", "kind_of", "where", "description", "owner", "source", "table", "tool", "key", "params", "sample", "sample_table", "includes", "tags", "iri"]),
    ("fields", &["entity", "field", "type", "description", "values", "unit", "key", "required", "column", "tags", "iri"]),
    ("links", &["from", "name", "to", "cardinality", "description", "source", "table", "from_key", "to_key", "iri", "via", "resolved"]),
    ("instances", &["entity", "row", "field", "value"]),
    ("guardrails", &["id", "applies_to", "name", "rule", "severity", "rationale", "owner", "tags", "description", "sql", "iri"]),
    ("actions", &["name", "description", "inputs", "checks", "skips", "approvals", "side_effects", "effects", "tags", "iri"]),
    ("words", &["term", "means", "description", "iri"]),
    ("metrics", &["name", "when", "description", "connection", "table_or_tool", "filter", "measure", "params", "grain", "basis", "owner", "caveats", "sql", "tags"]),
    ("functions", &["name", "description", "inputs", "outputs", "runs", "args", "writes_back", "owner", "caveats", "may_be_called_by", "tags"]),
];

/// The settings a source may carry besides its connection, kind, words, server and path: names
/// of things, never secrets (the source schema keeps everything else in its free `config`).
const SOURCE_SETTINGS: [&str; 10] = ["database", "schema", "topic", "project", "dataset", "account", "warehouse", "region", "catalog", "auth"];

/// The sheets whose rows become a definition with an `extra:` map (format 5): on them a column
/// named `extra.<key>` reads into it. An instance row is a row of data, not a definition.
const EXTRA_SHEETS: [&str; 12] = ["space", "areas", "sources", "field_sets", "entities", "fields", "links", "guardrails", "actions", "words", "metrics", "functions"];

/// `extra.icon` → `icon`: the key a column names in its row's `extra:` map (the prefix in any
/// case, the key as written, spaces at its ends aside). `None` for every other column.
fn extra_key(header: &str) -> Option<&str> {
    let h = header.trim_start_matches('\u{feff}').trim();
    h.get(..6).filter(|p| p.eq_ignore_ascii_case("extra.")).map(|_| h[6..].trim())
}

/// A key `extra:` holds as written: it starts with a letter or `_`, and YAML reads it as plain
/// text (`plain_ok`): no `:`, `#`, `,`, quote or bracket, and not a word like `yes` or `null`.
fn plain_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_alphabetic() || c == '_') && plain_ok(key, true)
}

/// One top area as the areas sheet gives it: its words, colour, owner and reviewer (names), its
/// `extra:`, and its sub-areas.
#[derive(Debug, Default, Clone)]
struct AreaRow {
    description: String,
    color: String,
    owner: String,
    reviewer: String,
    extra: Map<String, Json>,
    subs: IndexMap<String, SubRow>,
}

/// One sub-area as the areas sheet gives it.
#[derive(Debug, Default, Clone)]
struct SubRow {
    description: String,
    owner: String,
    reviewer: String,
    extra: Map<String, Json>,
}

/// One field set as the field_sets sheet gives it: its words and `extra:` (from its row with no
/// field), and its fields.
#[derive(Debug, Default, Clone)]
struct SetRow {
    description: String,
    fields: Map<String, Json>,
    extra: Map<String, Json>,
}

impl AreaRow {
    /// It or one of its sub-areas names an owner or a reviewer (format 3).
    fn has_steward(&self) -> bool {
        !self.owner.is_empty() || !self.reviewer.is_empty() || self.subs.values().any(|s| !s.owner.is_empty() || !s.reviewer.is_empty())
    }
}

impl SubRow {
    /// As ontology.yaml's `areas:` lists it.
    fn to_json(&self, name: &str) -> Json {
        let mut m = Map::new();
        m.insert("name".into(), json!(name));
        for (k, v) in [("description", &self.description), ("owner", &self.owner), ("reviewer", &self.reviewer)] {
            if !v.is_empty() {
                m.insert(k.into(), json!(v));
            }
        }
        if !self.extra.is_empty() {
            m.insert("extra".into(), Json::Object(self.extra.clone()));
        }
        Json::Object(m)
    }
}

/// The biggest sheets input read: a folder of CSV files together, or one workbook file.
pub const MAX_INPUT_BYTES: u64 = 50 * 1024 * 1024;
/// A workbook is a zip: what its parts may unpack to, together, before anything is read.
#[cfg(feature = "xlsx")]
pub const MAX_UNPACKED_BYTES: u64 = 200 * 1024 * 1024;
/// The most rows one sheet may have.
pub const MAX_ROWS: usize = 200_000;

/// `Sub-area` → `sub_area`: lower case, spaces and dashes as `_`.
fn norm(s: &str) -> String {
    let s = s.trim_start_matches('\u{feff}').trim().to_lowercase();
    let mut out = String::new();
    for c in s.chars() {
        let c = if c == ' ' || c == '-' || c == '.' { '_' } else { c };
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    out.trim_matches('_').to_string()
}

/// The sheet a file or tab name stands for: `Entities.csv` → entities, `Glossary` → words.
fn sheet_of(name: &str) -> Option<&'static str> {
    let n = norm(name);
    let n = match n.as_str() {
        "types" | "entity" => "entities",
        "field" => "fields",
        "relationships" | "link" => "links",
        "constraints" | "rules" | "guardrail" => "guardrails",
        "action" => "actions",
        "glossary" | "terms" | "word" => "words",
        "metric" => "metrics",
        "function" => "functions",
        "source" => "sources",
        "fieldsets" | "field_set" | "sets" => "field_sets",
        "area" | "area_tree" => "areas",
        "manifest" => "space",
        "rows" | "instance" => "instances",
        other => other,
    };
    SHEETS.iter().map(|(s, _)| *s).find(|s| *s == n)
}

/// A column header as the sheet reads it, its other names folded in: `Kind of` → kind_of.
fn column_of(sheet: &str, header: &str) -> String {
    let c = norm(header);
    let mapped = match (sheet, c.as_str()) {
        (_, "desc") => "description",
        ("entities", "entity" | "type") => "name",
        ("entities", "extends" | "parent") => "kind_of",
        ("entities", "connection") => "source",
        ("entities", "domain") => "area",
        ("fields", "type_name" | "datatype" | "data_type") => "type",
        ("fields", "name" | "property") => "field",
        ("fields" | "field_sets", "is_key") => "key",
        ("fields" | "field_sets", "enum" | "allowed_values") => "values",
        ("fields", "source_column") => "column",
        ("links", "relationship" | "link") => "name",
        ("links", "entity") => "from",
        ("links", "target") => "to",
        ("guardrails", "rule_id") => "id",
        ("guardrails", "applies" | "entity") => "applies_to",
        ("guardrails", "cel" | "expression") => "rule",
        ("guardrails", "why") => "rationale",
        ("actions", "action") => "name",
        // the one-line column of 0.3.x is still read (format 5, spec A8)
        ("actions", "approval" | "requires_approval_from" | "approver") => "approvals",
        ("words", "word" | "glossary_term") => "term",
        ("words", "entity") => "means",
        ("metrics", "metric") => "name",
        ("metrics", "source") => "connection",
        ("metrics", "table" | "tool") => "table_or_tool",
        ("functions", "function") => "name",
        ("functions", "callers") => "may_be_called_by",
        ("sources", "name") => "connection",
        ("sources", "type") => "kind",
        ("field_sets", "field_set" | "name") => "set",
        ("areas", "subarea" | "sub_area_name") => "sub_area",
        ("areas", "top_area" | "name") => "area",
        ("instances", "id" | "row_id") => "row",
        _ => c.as_str(),
    };
    mapped.to_string()
}

/// The actions sheet's `approvals` cell as `approvals:` (format 5, spec A8): one entry per line,
/// `when => by`; a line with no `=>` is a `by` alone; a `by` written `[a, b]` is several names.
/// The rule and the names are read as written; `validate` says what is wrong with them.
fn approvals_cell(cell: &str) -> Json {
    let by = |b: &str| -> Json {
        let b = b.trim();
        match b.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            Some(inner) => json!(inner.split(',').map(str::trim).filter(|n| !n.is_empty()).collect::<Vec<_>>()),
            None => json!(b),
        }
    };
    Json::Array(
        cell.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| match l.split_once("=>") {
                Some((when, who)) if !when.trim().is_empty() => json!({ "when": when.trim(), "by": by(who) }),
                Some((_, who)) => json!({ "by": by(who) }),
                None => json!({ "by": by(l) }),
            })
            .collect(),
    )
}

/// `approvals:` as the actions sheet's cell: one entry per line, `when => by`, a `by` alone for an
/// entry with no `when`, several names as `[a, b]` (`approvals_cell` reads it back).
#[cfg(test)]
fn approvals_text(list: &[crate::schema::Approval]) -> String {
    list.iter()
        .map(|a| {
            let by = match &a.by {
                crate::schema::OneOrMany::One(n) => n.clone(),
                crate::schema::OneOrMany::Many(ns) => format!("[{}]", ns.join(", ")),
            };
            match a.when.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
                Some(w) => format!("{} => {}", w, by),
                None => by,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn columns(sheet: &str) -> &'static [&'static str] {
    SHEETS.iter().find(|(s, _)| *s == sheet).map(|(_, c)| *c).unwrap_or(&[])
}

// ===========================================================================
// What the importer says back
// ===========================================================================

/// What `--report` lists: what was guessed, dropped, or left for a person.
#[derive(Debug, Default, Clone)]
pub struct Notes {
    pub guessed: Vec<String>,
    pub dropped: Vec<String>,
    pub person: Vec<String>,
}

impl Notes {
    pub fn len(&self) -> usize {
        self.guessed.len() + self.dropped.len() + self.person.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn to_json(&self) -> Json {
        json!({ "guessed": self.guessed, "dropped": self.dropped, "for_a_person": self.person })
    }
    /// The report's lines, grouped.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (title, list) in [("guessed", &self.guessed), ("dropped", &self.dropped), ("left for a person", &self.person)] {
            if list.is_empty() {
                continue;
            }
            out.push(format!("{} ({}):", title, list.len()));
            out.extend(list.iter().map(|l| format!("  · {}", l)));
        }
        out
    }
}

// ===========================================================================
// Reading: a folder of CSV files, one sub-folder per area, or a workbook
// ===========================================================================

/// One row of a sheet: where it came from (for messages) and its cells by column.
#[derive(Debug, Clone, Default)]
pub struct Row {
    /// `baggage/entities.csv:12`, or `book.xlsx › entities:12`.
    pub at: String,
    /// The area sub-folder it was read from (`baggage`), when the sheets come one folder per area.
    pub folder: Option<String>,
    pub cells: HashMap<String, String>,
    /// Its `extra.<key>` cells as (key, cell), in column order; an empty cell is not here.
    pub extra: Vec<(String, String)>,
}

impl Row {
    pub fn get(&self, k: &str) -> &str {
        self.cells.get(k).map(|s| s.as_str()).unwrap_or("")
    }
    fn has(&self, k: &str) -> bool {
        !self.get(k).is_empty()
    }
}

/// Every sheet's rows, in the order read, and what reading them noticed.
#[derive(Debug, Default)]
pub struct Book {
    pub sheets: IndexMap<&'static str, Vec<Row>>,
    pub notes: Notes,
}

impl Book {
    pub fn rows(&self, sheet: &str) -> &[Row] {
        self.sheets.get(sheet).map(|v| v.as_slice()).unwrap_or(&[])
    }
    pub fn push(&mut self, sheet: &'static str, row: Row) {
        self.sheets.entry(sheet).or_default().push(row);
    }
}

/// Read sheets from a folder or an `.xlsx` workbook.
pub fn read(path: &Path) -> Result<Book> {
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    let mut book = Book::default();
    if path.is_dir() {
        read_folder(path, &mut book)?;
    } else {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "xlsx" | "xlsm" => read_workbook(path, &mut book)?,
            "csv" => {
                let sheet = sheet_of(&path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
                    .ok_or_else(|| anyhow!("{} is not named after a sheet (entities, fields, links, guardrails, actions, words, metrics, functions, sources, field_sets, areas, instances, space); give a folder of them", path.display()))?;
                let bytes = read_capped(path, &mut 0)?;
                read_csv(sheet, &bytes, &path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), None, &mut book)?;
            }
            "xls" | "ods" | "xlsb" => bail!("{} is an older or other spreadsheet format; save it as .xlsx, or export each sheet as CSV into a folder", path.display()),
            _ => bail!("{} is neither a folder of CSV files nor an .xlsx workbook", path.display()),
        }
    }
    if book.sheets.values().all(|v| v.is_empty()) {
        book.notes.person.push(format!("{} has no rows in any sheet the importer reads", path.display()));
    }
    Ok(book)
}

fn read_capped(path: &Path, total: &mut u64) -> Result<Vec<u8>> {
    let size = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len();
    *total += size;
    if *total > MAX_INPUT_BYTES {
        bail!("the sheets are larger than {} MB together; split the import by area", MAX_INPUT_BYTES / (1024 * 1024));
    }
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

/// The CSV files of a folder, and of each of its sub-folders (one per area), all as one set.
fn read_folder(dir: &Path, book: &mut Book) -> Result<()> {
    let mut total = 0u64;
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    let mut subdirs = Vec::new();
    let mut found = false;
    for p in &entries {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        // never follow a link out of the folder
        if std::fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            book.notes.dropped.push(format!("{} is a symbolic link; not followed", name));
            continue;
        }
        if p.is_dir() {
            subdirs.push(p.clone());
        } else if name.to_ascii_lowercase().ends_with(".csv") {
            let stem = name[..name.len() - 4].to_string();
            match sheet_of(&stem) {
                Some(sheet) => {
                    let bytes = read_capped(p, &mut total)?;
                    read_csv(sheet, &bytes, &name, None, book)?;
                    found = true;
                }
                None => book.notes.dropped.push(format!("{}: not a sheet the importer reads", name)),
            }
        }
    }
    for sub in subdirs {
        let folder = sub.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&sub)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        let mut any = false;
        for p in files {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.starts_with('.') || !name.to_ascii_lowercase().ends_with(".csv") {
                continue;
            }
            if std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                book.notes.dropped.push(format!("{}/{} is a symbolic link; not followed", folder, name));
                continue;
            }
            let stem = name[..name.len() - 4].to_string();
            match sheet_of(&stem) {
                Some(sheet) => {
                    let bytes = read_capped(&p, &mut total)?;
                    read_csv(sheet, &bytes, &format!("{}/{}", folder, name), Some(&folder), book)?;
                    any = true;
                }
                None => book.notes.dropped.push(format!("{}/{}: not a sheet the importer reads", folder, name)),
            }
        }
        found |= any;
    }
    if !found {
        bail!("{} holds no sheets: CSV files named entities.csv, fields.csv, links.csv … (or one folder of them per area). `lorefile import --template sheets` writes an empty set", dir.display());
    }
    Ok(())
}

/// One sheet's text: a header row, then rows. Unknown columns are reported, not fatal.
fn read_csv(sheet: &'static str, bytes: &[u8], label: &str, folder: Option<&str>, book: &mut Book) -> Result<()> {
    let mut rdr = csv::ReaderBuilder::new().flexible(true).has_headers(false).from_reader(bytes);
    let mut grid: Vec<(usize, Vec<String>)> = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| anyhow!("{}: not readable as CSV: {}", label, e))?;
        let line = rec.position().map(|p| p.line() as usize).unwrap_or(0);
        grid.push((line, rec.iter().map(|c| c.to_string()).collect()));
    }
    add_grid(sheet, grid, label, folder, book)
}

/// A sheet as rows of text cells, the first its header.
fn add_grid(sheet: &'static str, grid: Vec<(usize, Vec<String>)>, label: &str, folder: Option<&str>, book: &mut Book) -> Result<()> {
    let mut it = grid.into_iter();
    let Some((_, header)) = it.next() else {
        book.sheets.entry(sheet).or_default();
        return Ok(());
    };
    let known = columns(sheet);
    let mut cols: Vec<Option<String>> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for h in &header {
        // `extra.icon`: a key of the row's `extra:` map, on a sheet whose rows have one
        let extra = extra_key(h).filter(|_| EXTRA_SHEETS.contains(&sheet));
        let c = match extra {
            Some("") => bail!("{}: the column `{}` names no key; write it as `extra.<key>` (`extra.icon`). Nothing was written", label, h.trim()),
            Some(key) if !plain_key(key) => bail!("{}: the column `{}` can't name a key of `extra:`, because YAML can't hold `{}` as a plain key: a key starts with a letter or `_`, has no `:`, `#`, `,`, quote or bracket, and is not a word YAML reads as something else (yes, true, null). Rename the column (`extra.erp_table`); nothing was written", label, h.trim(), key),
            Some(key) => format!("extra.{}", key),
            None => column_of(sheet, h),
        };
        if c.is_empty() {
            cols.push(None);
            continue;
        }
        if !seen.insert(c.clone()) {
            bail!("{}: the column `{}` is there twice", label, h.trim());
        }
        // a column that holds a secret is refused before any row is read
        if sheet == "sources" {
            if let Some(why) = secret_column(&c) {
                bail!("{}: the column `{}` {}. Sources say where the data is and how it is reached (an environment variable, `auth: env`), never the secret itself; remove the column, nothing was written", label, h.trim(), why);
            }
        }
        if extra.is_some() || known.contains(&c.as_str()) {
            cols.push(Some(c));
        } else {
            book.notes.dropped.push(format!("{}: the column `{}` is not one the {} sheet reads, so it was left out", label, h.trim(), sheet));
            cols.push(None);
        }
    }
    let mut n = 0usize;
    for (line, cells) in it {
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        n += 1;
        if n > MAX_ROWS {
            bail!("{}: more than {} rows; split the import", label, MAX_ROWS);
        }
        let mut row = Row { at: format!("{}:{}", label, line), folder: folder.map(|f| f.to_string()), ..Default::default() };
        for (i, c) in cells.iter().enumerate() {
            match cols.get(i) {
                Some(Some(name)) if !c.trim().is_empty() => {
                    let v = c.trim().to_string();
                    // a column the sheet reads never has a `.` (`norm`), so the prefix is an `extra.` one's
                    match name.strip_prefix("extra.") {
                        Some(key) => row.extra.push((key.to_string(), v)),
                        None => {
                            row.cells.insert(name.clone(), v);
                        }
                    }
                }
                Some(_) => {}
                None if !c.trim().is_empty() => book.notes.dropped.push(format!("{}: a cell past the last column header was left out", row.at)),
                None => {}
            }
        }
        book.push(sheet, row);
    }
    book.sheets.entry(sheet).or_default();
    Ok(())
}

/// A workbook: one tab per sheet, read with calamine.
#[cfg(feature = "xlsx")]
fn read_workbook(path: &Path, book: &mut Book) -> Result<()> {
    use calamine::{Data, Reader};
    let size = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len();
    if size > MAX_INPUT_BYTES {
        bail!("{} is larger than {} MB; split the import by area", path.display(), MAX_INPUT_BYTES / (1024 * 1024));
    }
    check_zip(path)?;
    let mut wb: calamine::Xlsx<_> = calamine::open_workbook(path).map_err(|e| anyhow!("{} is not a workbook calamine can read: {}", path.display(), e))?;
    let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut found = false;
    for tab in wb.sheet_names() {
        let Some(sheet) = sheet_of(&tab) else {
            book.notes.dropped.push(format!("{} › {}: not a sheet the importer reads", file, tab));
            continue;
        };
        let range = wb.worksheet_range(&tab).map_err(|e| anyhow!("{} › {}: {}", file, tab, e))?;
        let (top, _) = range.start().unwrap_or((0, 0));
        let mut grid = Vec::new();
        for (i, r) in range.rows().enumerate() {
            if i > MAX_ROWS + 1 {
                bail!("{} › {}: more than {} rows; split the import", file, tab, MAX_ROWS);
            }
            let cells: Vec<String> = r
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    Data::String(s) => s.clone(),
                    Data::Bool(b) => b.to_string(),
                    Data::Int(n) => n.to_string(),
                    Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
                    Data::Float(f) => f.to_string(),
                    Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
                    Data::DateTime(d) => d.to_string(),
                    Data::Error(_) => String::new(),
                })
                .collect();
            grid.push((top as usize + i + 1, cells));
        }
        add_grid(sheet, grid, &format!("{} › {}", file, tab), None, book)?;
        found = true;
    }
    if !found {
        bail!("{} has no tab named after a sheet (entities, fields, links, guardrails, actions, words, metrics, functions, sources, field_sets, areas, instances, space)", file);
    }
    Ok(())
}

/// A workbook is a zip: refuse one whose parts say they unpack to more than the cap, or that
/// unpack more than 200 times over (a "zip bomb"), before calamine opens it.
#[cfg(feature = "xlsx")]
fn check_zip(path: &Path) -> Result<()> {
    let f = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| anyhow!("{} is not an .xlsx workbook (not a zip file: {})", path.display(), e))?;
    if z.len() > 10_000 {
        bail!("{} has {} parts; that is not a workbook of sheets", path.display(), z.len());
    }
    let mut total = 0u64;
    for i in 0..z.len() {
        let e = z.by_index_raw(i).map_err(|e| anyhow!("{}: {}", path.display(), e))?;
        total = total.saturating_add(e.size());
        if e.compressed_size() > 0 && e.size() / e.compressed_size().max(1) > 200 && e.size() > 10 * 1024 * 1024 {
            bail!("{}: the part {} unpacks {} times over; refused as a possible zip bomb", path.display(), e.name(), e.size() / e.compressed_size().max(1));
        }
    }
    if total > MAX_UNPACKED_BYTES {
        bail!("{} unpacks to more than {} MB; split it by area", path.display(), MAX_UNPACKED_BYTES / (1024 * 1024));
    }
    Ok(())
}

#[cfg(not(feature = "xlsx"))]
fn read_workbook(path: &Path, _book: &mut Book) -> Result<()> {
    bail!("this lorefile was built without .xlsx support (the `xlsx` feature), so it can't read {}. Export each tab as a CSV file into one folder (entities.csv, fields.csv …) and import the folder, or use a release build", path.display())
}

// ===========================================================================
// Secrets: the ontology never holds credentials
// ===========================================================================

/// Why a source column's name says it holds a secret, if it does.
pub fn secret_column(col: &str) -> Option<&'static str> {
    let c = col.to_ascii_lowercase();
    let words: Vec<&str> = c.split(|ch: char| !ch.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has = |w: &str| words.contains(&w) || c.contains(w);
    if has("password") || has("passwd") || words.contains(&"pwd") || words.contains(&"pass") {
        Some("names a password")
    } else if has("secret") {
        Some("names a secret")
    } else if has("token") {
        Some("names a token")
    } else if has("credential") || has("credentials") {
        Some("names credentials")
    } else if has("apikey") || words.contains(&"key") || has("private_key") || c.ends_with("_key") || c.starts_with("key_") {
        Some("names a key")
    } else if words.contains(&"dsn") || has("connection_string") || has("conn_str") {
        Some("names a connection string, which usually carries a password")
    } else {
        None
    }
}

/// Why a value looks like a password, a token or a key, if it does.
pub fn secret_value(v: &str) -> Option<&'static str> {
    let t = v.trim();
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    // an environment variable's name is how a source says where its secret is: fine
    if (t.starts_with("${") && t.ends_with('}')) || (t.starts_with("env:") && !t.contains(' ')) {
        return None;
    }
    if t.contains("-----BEGIN") {
        return Some("holds a private key");
    }
    for p in ["sk-", "sk_live_", "sk_test_", "rk_live_", "ghp_", "gho_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "xapp-", "glpat-", "akia", "asia", "aiza", "eyj"] {
        if low.starts_with(p) && t.len() >= 16 && !t.contains(' ') {
            return Some("looks like an access token or key");
        }
    }
    if low.contains("password=") || low.contains("pwd=") || low.contains("passwd=") || low.contains("token=") || low.contains("secret=") || low.contains("apikey=") || low.contains("api_key=") {
        return Some("carries a password, token or key");
    }
    // user:password@host in an address
    if let Some(rest) = t.split("://").nth(1) {
        if let Some(at) = rest.find('@') {
            if rest[..at].contains(':') {
                return Some("is an address with a password in it");
            }
        }
    }
    // a long run of letters and digits with no spaces, of both cases and digits: a token
    let long = t.len() >= 32 && !t.contains(' ') && !t.contains('/') && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '=' | '.'));
    if long && t.chars().any(|c| c.is_ascii_digit()) && t.chars().any(|c| c.is_ascii_uppercase()) && t.chars().any(|c| c.is_ascii_lowercase()) {
        return Some("looks like a token or key (a long run of mixed letters and digits)");
    }
    None
}

// ===========================================================================
// YAML out, always safe: every file is parsed back and must say what was meant
// ===========================================================================

/// A string as a plain YAML scalar, when nothing could misread it.
fn plain_ok(s: &str, flow: bool) -> bool {
    let Some(first) = s.chars().next() else { return false };
    if s.trim() != s || !(first.is_alphanumeric() || first == '_' || first == '/' || first == '(') {
        return false;
    }
    if s.chars().any(|c| c.is_control() || matches!(c, '{' | '}' | '[' | ']' | '"' | '\\' | '`' | '\'' | '#' | '|' | '>' | '*' | '&' | '!' | '%' | '@')) {
        return false;
    }
    if flow && s.contains(',') {
        return false;
    }
    if s.contains(':') || s.contains(" #") {
        return false;
    }
    let low = s.to_ascii_lowercase();
    if matches!(low.as_str(), "y" | "yes" | "n" | "no" | "true" | "false" | "on" | "off" | "null" | "~" | ".nan" | ".inf") {
        return false;
    }
    // anything YAML could read as a number or a date stays quoted
    if first.is_ascii_digit() || s.parse::<f64>().is_ok() {
        return false;
    }
    true
}

fn scalar(v: &Json, flow: bool) -> String {
    match v {
        Json::Null => "null".into(),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => n.to_string(),
        Json::String(s) if plain_ok(s, flow) => s.clone(),
        Json::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()),
        _ => String::new(),
    }
}

fn is_scalar(v: &Json) -> bool {
    !matches!(v, Json::Array(_) | Json::Object(_))
}

/// A value on one line: `{ a: 1, b: [x, y] }`.
fn flow(v: &Json) -> String {
    match v {
        Json::Array(a) => format!("[{}]", a.iter().map(flow).collect::<Vec<_>>().join(", ")),
        Json::Object(m) if m.is_empty() => "{}".into(),
        Json::Object(m) => format!("{{ {} }}", m.iter().map(|(k, v)| format!("{}: {}", scalar(&json!(k), true), flow(v))).collect::<Vec<_>>().join(", ")),
        other => scalar(other, true),
    }
}

/// How long a line may get before a mapping is written as a block instead.
const FLOW_MAX: usize = 220;

/// A mapping as block lines at `indent`; each value inline when it fits on one line.
fn block(m: &Map<String, Json>, indent: usize, out: &mut String, first_inline: bool) {
    let pad = " ".repeat(indent);
    for (i, (k, v)) in m.iter().enumerate() {
        if !(first_inline && i == 0) {
            out.push_str(&pad);
        }
        let key = scalar(&json!(k), false);
        match v {
            Json::Array(a) if a.is_empty() => out.push_str(&format!("{}: []\n", key)),
            Json::Array(a) if a.iter().all(is_scalar) && flow(v).len() + indent + key.len() < FLOW_MAX => out.push_str(&format!("{}: {}\n", key, flow(v))),
            Json::Array(a) => {
                out.push_str(&format!("{}:\n", key));
                for item in a {
                    out.push_str(&format!("{}  - ", pad));
                    match item {
                        Json::Object(im) if !im.is_empty() => block(im, indent + 4, out, true),
                        other => out.push_str(&format!("{}\n", flow(other))),
                    }
                }
            }
            Json::Object(o) if o.is_empty() => out.push_str(&format!("{}: {{}}\n", key)),
            Json::Object(o) => {
                let one = flow(v);
                // a mapping of mappings (properties, relationships) is a block of one-line entries
                let nested = o.values().any(|x| x.is_object() && x.as_object().map(|y| y.len() > 1).unwrap_or(false));
                if !nested && one.len() + indent + key.len() < FLOW_MAX {
                    out.push_str(&format!("{}: {}\n", key, one));
                } else {
                    out.push_str(&format!("{}:\n", key));
                    block(o, indent + 2, out, false);
                }
            }
            other => out.push_str(&format!("{}: {}\n", key, scalar(other, false))),
        }
    }
}

/// The text of one file holding `doc`, in the house style (one line per field, per link, per
/// list entry where it fits). It is parsed back; if that ever reads differently, the plainer
/// writer is used, and if that also fails the import stops: a file is never written that says
/// something other than what was meant.
pub fn to_yaml(doc: &Json, header: &str) -> Result<String> {
    let mut body = String::new();
    match doc {
        Json::Object(m) => block(m, 0, &mut body, false),
        other => body.push_str(&format!("{}\n", flow(other))),
    }
    let back = |t: &str| serde_yaml::from_str::<Json>(t).ok();
    let text = if back(&body).as_ref() == Some(doc) {
        body
    } else {
        let plain = crate::ossie::to_yaml(doc);
        if back(&plain).as_ref() != Some(doc) {
            bail!("could not write a YAML text that reads back the same (this is a bug; nothing was written)");
        }
        plain
    };
    Ok(format!("{}{}", header, text))
}

// ===========================================================================
// Cell syntax (the airport drafts' README, "Cell syntax")
// ===========================================================================

/// Split a cell on `sep`, outside double quotes and brackets: `a, "b, c", [d, e]`.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut depth, mut quoted) = (0i32, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            '[' | '{' | '(' if !quoted => {
                depth += 1;
                cur.push(c);
            }
            ']' | '}' | ')' if !quoted => {
                depth -= 1;
                cur.push(c);
            }
            c if c == sep && depth <= 0 && !quoted => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out.into_iter().filter(|x| !x.is_empty()).collect()
}

/// `open, closed` → ["open", "closed"] (quotes taken off).
fn list(s: &str) -> Vec<String> {
    split_top(s, ',').into_iter().map(|x| unquote(&x)).filter(|x| !x.is_empty()).collect()
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        serde_json::from_str::<String>(t).unwrap_or_else(|_| t[1..t.len() - 1].to_string())
    } else {
        t.to_string()
    }
}

/// A cell as the value it says: `12` a number, `true` a yes, `[a, b]` a list, `"010"` (quoted) text,
/// anything else text. Text-typed fields keep what was typed as text.
fn typed(cell: &str, text_field: bool) -> Json {
    let t = cell.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return Json::String(unquote(t));
    }
    if text_field {
        return Json::String(t.to_string());
    }
    match serde_yaml::from_str::<Json>(t) {
        Ok(Json::Null) | Err(_) => Json::String(t.to_string()),
        Ok(Json::Object(_)) => Json::String(t.to_string()),
        Ok(v) => v,
    }
}

/// An `extra.<key>` cell as its value, the way `typed` reads one: `12` a number, `true` a yes,
/// `[a, b]` a list, `"010"` (quoted) text, anything else text (`- a` too, which YAML reads as a list).
fn extra_value(cell: &str) -> Json {
    match typed(cell, false) {
        Json::Array(_) if !cell.trim_start().starts_with('[') => Json::String(cell.trim().to_string()),
        v => v,
    }
}

/// A row's `extra.<key>` cells as the `extra:` map of what it defines, in column order.
fn extra_of(r: &Row) -> Map<String, Json> {
    r.extra.iter().map(|(k, v)| (k.clone(), extra_value(v))).collect()
}

/// `extra:` on a definition, when its row has an `extra.<key>` cell.
fn put_extra(m: &mut Map<String, Json>, r: &Row) {
    let x = extra_of(r);
    if !x.is_empty() {
        m.insert("extra".into(), Json::Object(x));
    }
}

/// `name: Type, name: Type` → {name: Type}.
fn pairs(s: &str, at: &str, what: &str, errors: &mut Vec<String>) -> Map<String, Json> {
    let mut m = Map::new();
    for part in split_top(s, ',') {
        match part.split_once(':') {
            Some((k, v)) if !k.trim().is_empty() && !v.trim().is_empty() => {
                m.insert(k.trim().to_string(), Json::String(v.trim().to_string()));
            }
            _ => errors.push(format!("{}: `{}` in {} is not `name: Type`", at, part, what)),
        }
    }
    m
}

/// `name=value, name=value` → {name: value}, each value typed (`[a, b]` a list, `48` a number).
fn params(s: &str, at: &str, what: &str, errors: &mut Vec<String>) -> Map<String, Json> {
    let mut m = Map::new();
    for part in split_top(s, ',') {
        match part.split_once('=') {
            Some((k, v)) if !k.trim().is_empty() => {
                m.insert(k.trim().to_string(), typed(v, false));
            }
            _ => errors.push(format!("{}: `{}` in {} is not `name=value`", at, part, what)),
        }
    }
    m
}

/// `field: value, field: [a, b]` → {field: value} for `where`.
fn where_pairs(s: &str, at: &str, errors: &mut Vec<String>) -> Map<String, Json> {
    let mut m = Map::new();
    for part in split_top(s, ',') {
        match part.split_once(':') {
            Some((k, v)) if !k.trim().is_empty() && !v.trim().is_empty() => {
                m.insert(k.trim().to_string(), typed(v, false));
            }
            _ => errors.push(format!("{}: `{}` in where is not `field: value`", at, part)),
        }
    }
    m
}

/// A yes in a sheet: true, yes, y, 1, x, ✓.
fn truthy(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "y" | "1" | "x" | "✓" | "✔" | "key")
}

/// A name that becomes part of a file path: refused with a path separator, `..` or a leading `.`.
fn safe_name(name: &str, what: &str, at: &str, errors: &mut Vec<String>) -> bool {
    let n = name.trim();
    if n.is_empty() {
        errors.push(format!("{}: {} has no name", at, what));
        return false;
    }
    if n.contains('/') || n.contains('\\') || n.contains("..") || n.starts_with('.') || n.contains('\0') {
        errors.push(format!("{}: the {} name `{}` has a path separator, `..` or a leading `.`, so it can't be a file name; rename it", at, what, n));
        return false;
    }
    // an entity, action, source or field set names its file by its Latin letters and digits: with
    // no letter at all (`出発ゲート`) the file was `.yaml`, a hidden name the loader never reads
    if matches!(what, "entity" | "action" | "source" | "field set") && !n.chars().any(|c| c.is_ascii_alphabetic()) {
        errors.push(format!("{}: the {} name `{}` has no Latin letter (a to z), so it can't name its file; as on the page, a name starts with a letter and uses letters, digits, spaces, `_`, `-` and `.`", at, what, n));
        return false;
    }
    true
}

/// `Flight operations` → `flight-operations`: an area's folder (every letter and digit kept,
/// so `validate --layout` reads it as the same area).
fn folder(area: &str) -> String {
    let mut out = String::new();
    for c in area.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let s = out.trim_end_matches('-').to_string();
    if s.is_empty() { "area".into() } else { s }
}

/// `Airside/Stands` or `Airside / Stands` → `Airside / Stands`; more than two levels is refused.
fn area_path(s: &str, at: &str, errors: &mut Vec<String>) -> Option<(String, Option<String>)> {
    let parts: Vec<String> = s.split('/').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()).collect();
    match parts.len() {
        0 => None,
        1 => Some((parts[0].clone(), None)),
        2 => Some((parts[0].clone(), Some(parts[1].clone()))),
        _ => {
            errors.push(format!("{}: the area `{}` has {} levels; areas go two deep at most (`Airside / Stands`)", at, s, parts.len()));
            None
        }
    }
}

fn area_name(top: &str, sub: Option<&str>) -> String {
    match sub {
        Some(s) => format!("{}{}{}", top, AREA_SEP, s),
        None => top.to_string(),
    }
}

// ===========================================================================
// From rows to files (the Part 6 layout)
// ===========================================================================

/// What an import plans: every file's text, what it holds, and the notes.
#[derive(Debug, Default)]
pub struct Plan {
    /// Relative path → text, `ontology.yaml` first.
    pub files: Vec<(String, String)>,
    pub counts: IndexMap<&'static str, usize>,
    pub notes: Notes,
    /// Things the space already has exactly as the sheets say: left alone.
    pub unchanged: usize,
}

/// An entity as the sheets describe it, put together from its rows.
struct Ent {
    row: Row,
    area: Option<(String, Option<String>)>,
    fields: IndexMap<String, Map<String, Json>>,
    columns: Map<String, Json>,
    links: IndexMap<String, Map<String, Json>>,
    instances: IndexMap<String, Map<String, Json>>,
    tags: Vec<String>,
    includes: Vec<(String, Option<String>)>,
}

/// The plan as it is built: the files so far, and, for a space that has content, where its
/// things already are.
struct Ctx<'a> {
    existing: Option<&'a Ontology>,
    notes: Notes,
    errors: Vec<String>,
    files: IndexMap<String, String>,
    unchanged: usize,
    /// Each file of the space → how many things it defines (one: a sheet's version may replace it).
    defined_in: HashMap<String, usize>,
}

impl<'a> Ctx<'a> {
    fn new(existing: Option<&'a Ontology>) -> Ctx<'a> {
        let mut defined_in: HashMap<String, usize> = HashMap::new();
        if let Some(o) = existing {
            let mut add = |f: &str| *defined_in.entry(f.to_string()).or_insert(0) += 1;
            for t in o.types.values() {
                add(&t.file);
            }
            for r in &o.relationships {
                if o.types.get(&r.from).map(|t| t.file != r.file).unwrap_or(true) {
                    add(&r.file);
                }
            }
            for c in o.constraints.values() {
                add(&c.file);
            }
            for a in o.actions.values() {
                add(&a.file);
            }
            for s in o.sources.values() {
                add(&s.file);
            }
            for m in o.metrics.values() {
                add(&m.file);
            }
            for f in o.functions.values() {
                add(&f.file);
            }
            for f in o.field_sets.values() {
                add(&f.file);
            }
        }
        Ctx { existing, notes: Notes::default(), errors: Vec::new(), files: IndexMap::new(), unchanged: 0, defined_in }
    }

    fn taken(&self, rel: &str) -> bool {
        self.files.contains_key(rel) || self.existing.map(|o| o.root.join(rel).exists()).unwrap_or(false)
    }

    /// `rel`, or the first free sibling (`-2`, `-3`, …): an import never writes over a file it
    /// did not mean to replace.
    fn free(&self, rel: &str) -> String {
        // in the folders as the space spells them
        let made = |rel: &str| self.existing.map(|o| crate::onename::there(&o.root, self.files.keys(), rel)).unwrap_or_else(|| rel.to_string());
        let stem = rel.trim_end_matches(".yaml");
        std::iter::once(rel.to_string()).chain((2..).map(|n| format!("{}-{}.yaml", stem, n))).map(|p| made(&p)).find(|p| !self.taken(p)).unwrap_or_else(|| rel.to_string())
    }

    /// One thing in a file of its own: an entity, an action, a source, a field set. In a space
    /// that has it already, its file is replaced when it holds nothing else; else it is left for
    /// a person.
    fn single(&mut self, what: &str, name: &str, existing_file: Option<String>, default: &str, doc: &Json) -> Result<()> {
        let text = to_yaml(doc, "")?;
        match existing_file {
            Some(f) if self.defined_in.get(&f) == Some(&1) => {
                let now = self.existing.and_then(|o| std::fs::read_to_string(o.root.join(&f)).ok()).unwrap_or_default();
                if now == text {
                    self.unchanged += 1;
                } else {
                    self.files.insert(f, text);
                }
            }
            Some(f) => self.notes.person.push(format!("the {} {} is already in {}, which holds other definitions too, so the sheets' version was not imported; change it there", what, name, f)),
            None => {
                let p = self.free(default);
                self.files.insert(p, text);
            }
        }
        Ok(())
    }

    /// Items of one list (`constraints`, `terms`, `metrics`, `functions`) for a file, at most
    /// `per_file` a file.
    fn list(&mut self, key: &str, default: &str, items: Vec<Json>, per_file: usize) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        for chunk in items.chunks(per_file.max(1)) {
            let p = self.free(default);
            let text = to_yaml(&json!({ key: chunk }), "")?;
            self.files.insert(p, text);
        }
        Ok(())
    }
}

/// A list item the space already has: the same (left alone), different (left for a person), or new.
#[derive(PartialEq)]
enum Already {
    New,
    Same,
    Different(String),
}

fn without_file(mut v: Json) -> Json {
    if let Some(m) = v.as_object_mut() {
        m.remove("file");
    }
    v
}

fn already<T: serde::Serialize + serde::de::DeserializeOwned>(existing: Option<(&T, &str)>, doc: &Json) -> Already {
    let Some((have, file)) = existing else { return Already::New };
    let a = without_file(serde_json::to_value(have).unwrap_or(Json::Null));
    let b = serde_json::from_value::<T>(doc.clone()).ok().map(|t| without_file(serde_json::to_value(t).unwrap_or(Json::Null)));
    if b.as_ref() == Some(&a) {
        Already::Same
    } else {
        Already::Different(file.to_string())
    }
}

/// A field as a sheet row says it: `{type, key, required, description, values, unit, iri, extra}`,
/// or just the type when that is all there is.
fn field_spec(r: &Row, key_allowed: bool) -> Map<String, Json> {
    let mut m = Map::new();
    let kind = r.get("type").to_ascii_lowercase();
    m.insert("type".into(), json!(if kind.is_empty() { "string".to_string() } else { kind.clone() }));
    if key_allowed && truthy(r.get("key")) {
        m.insert("key".into(), json!(true));
    }
    if truthy(r.get("required")) {
        m.insert("required".into(), json!(true));
    }
    if r.has("description") {
        m.insert("description".into(), json!(r.get("description")));
    }
    if r.has("values") {
        m.insert("values".into(), Json::Array(split_top(r.get("values"), ',').iter().map(|v| typed(v, false)).collect()));
    }
    if r.has("unit") {
        m.insert("unit".into(), json!(r.get("unit")));
    }
    if r.has("iri") {
        m.insert("iri".into(), json!(r.get("iri")));
    }
    put_extra(&mut m, r);
    m
}

/// `{type: string}` alone reads better as `string`.
fn spec_json(m: &Map<String, Json>) -> Json {
    if m.len() == 1 && m.contains_key("type") {
        m["type"].clone()
    } else {
        Json::Object(m.clone())
    }
}

fn is_text_type(t: &str) -> bool {
    matches!(t, "" | "string" | "date" | "datetime")
}

/// The prefix of an id like `BAG-014` (`BAG`), its number and its width.
fn id_parts(id: &str) -> Option<(String, u64, usize)> {
    let (p, n) = id.rsplit_once('-')?;
    if p.is_empty() || n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) || !p.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
        return None;
    }
    Some((p.to_string(), n.parse().ok()?, n.len()))
}

/// A prefix for guardrail ids in an area nobody has numbered yet: `Baggage` → `BAG`,
/// `Flight operations` → `FO`; with no area, from the guarded thing's name.
fn derived_prefix(area: Option<&str>, applies_to: &str) -> String {
    let from = |s: &str| -> String {
        let words: Vec<String> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_string()).collect();
        let p: String = if words.len() >= 2 {
            words.iter().filter_map(|w| w.chars().next()).take(3).collect()
        } else {
            words.first().map(|w| w.chars().filter(|c| c.is_alphanumeric()).take(3).collect()).unwrap_or_default()
        };
        p.to_uppercase()
    };
    let p = match area {
        Some(a) if !a.trim().is_empty() => from(a),
        _ => from(&snake(applies_to).replace('_', " ")),
    };
    let p: String = p.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if p.len() < 2 || !p.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) { "GR".into() } else { p }
}

/// The plan for these rows, on their own (a new space) or laid over a space that has content.
pub fn plan(book: &Book, existing: Option<&Ontology>, space_name: &str) -> Result<Plan> {
    let mut cx = Ctx::new(existing);
    cx.notes = book.notes.clone();

    // ---- sources: where rows live, never a secret ----
    let mut kinds: HashMap<String, String> = existing.map(|o| o.sources.values().map(|s| (s.connection.clone(), s.kind.to_ascii_lowercase())).collect()).unwrap_or_default();
    let mut sources: IndexMap<String, (Row, Json)> = IndexMap::new();
    for r in book.rows("sources") {
        let conn = r.get("connection").to_string();
        if !safe_name(&conn, "source", &r.at, &mut cx.errors) {
            continue;
        }
        for (col, v) in r.cells.iter().map(|(c, v)| (c.clone(), v)).chain(r.extra.iter().map(|(k, v)| (format!("extra.{}", k), v))) {
            if let Some(why) = secret_value(v) {
                cx.errors.push(format!("{}: the {} cell of the source {} {}. Sources never hold credentials: name an environment variable (`${{SNOWFLAKE_PASSWORD}}`) or say `auth: env`, and keep the secret where your agents' own tools keep it. Nothing was written", r.at, col, conn, why));
            }
        }
        let kind = r.get("kind").to_ascii_lowercase();
        if kind.is_empty() {
            cx.errors.push(format!("{}: the source {} has no kind (csv, postgres, snowflake, bigquery, mcp …)", r.at, conn));
        }
        let mut m = Map::new();
        m.insert("connection".into(), json!(conn));
        m.insert("kind".into(), json!(kind));
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        if r.has("server") {
            m.insert("server".into(), json!(r.get("server")));
        }
        if r.has("path") {
            m.insert("path".into(), json!(r.get("path")));
        }
        if r.has("tool") {
            if kind == "mcp" {
                m.insert("tool".into(), json!(r.get("tool")));
            } else {
                cx.notes.dropped.push(format!("{}: a tool on the {} source {} (only an MCP source names one)", r.at, kind, conn));
            }
        }
        for s in SOURCE_SETTINGS {
            if r.has(s) {
                m.insert(s.to_string(), json!(r.get(s)));
            }
        }
        // who owns it, how far its rows are the truth, who may see them, how long they are kept: a
        // known word in the format's spelling (`System of record` → system_of_record); another word
        // is kept as written, and validate warns about it (W129)
        for k in ["owner", "authority", "sensitivity", "retention"] {
            if r.has(k) {
                let v = r.get(k).to_string();
                let v = match k {
                    "authority" => crate::sources::authority_of(&v).map(|x| x.0.to_string()).unwrap_or(v),
                    "sensitivity" => crate::sources::sensitivity_of(&v).map(|x| x.0.to_string()).unwrap_or(v),
                    _ => v,
                };
                m.insert(k.to_string(), json!(v));
            }
        }
        put_extra(&mut m, r);
        if sources.contains_key(&conn) {
            cx.errors.push(format!("{}: the source {} is in the sources sheet twice", r.at, conn));
            continue;
        }
        kinds.insert(conn.clone(), kind);
        sources.insert(conn, (r.clone(), Json::Object(m)));
    }

    // ---- areas: two levels, each with its owner and reviewer; owners become teams ----
    let mut owners: Vec<String> = Vec::new();
    let add_owner = |o: &str, owners: &mut Vec<String>| {
        let o = o.trim();
        if !o.is_empty() && !owners.iter().any(|x| crate::people::fold(x) == crate::people::fold(o)) {
            owners.push(o.to_string());
        }
    };
    // top area → its words, colour, stewards and sub-areas (each with its words and stewards)
    let mut domains: IndexMap<String, AreaRow> = IndexMap::new();
    for r in book.rows("areas") {
        let Some((top, sub0)) = area_path(r.get("area"), &r.at, &mut cx.errors) else {
            if r.has("sub_area") || r.has("description") || !r.extra.is_empty() {
                cx.errors.push(format!("{}: a row of the areas sheet with no area", r.at));
            }
            continue;
        };
        let sub = if r.has("sub_area") { Some(r.get("sub_area").split_whitespace().collect::<Vec<_>>().join(" ")) } else { sub0 };
        let d = domains.entry(top.clone()).or_default();
        // an owner and a reviewer are names (format 3); one that isn't is said and left out
        let mut steward = |k: &str| -> String {
            if !r.has(k) {
                return String::new();
            }
            match crate::people::owner_ok(r.get(k)) {
                Ok(n) => {
                    add_owner(&n, &mut owners);
                    n
                }
                Err(why) => {
                    cx.notes.dropped.push(format!("{}: the {} {} ({})", r.at, k, r.get(k), why));
                    String::new()
                }
            }
        };
        let (owner, reviewer) = (steward("owner"), steward("reviewer"));
        // `extra:` keys: as with the words, the first row to give one says it
        let add_extra = |into: &mut Map<String, Json>| {
            for (k, v) in extra_of(r) {
                into.entry(k).or_insert(v);
            }
        };
        match &sub {
            Some(s) => {
                let e = d.subs.entry(s.clone()).or_default();
                if e.description.is_empty() {
                    e.description = r.get("description").to_string();
                }
                add_extra(&mut e.extra);
                if !owner.is_empty() {
                    e.owner = owner;
                }
                if !reviewer.is_empty() {
                    e.reviewer = reviewer;
                }
            }
            None => {
                if d.description.is_empty() {
                    d.description = r.get("description").to_string();
                }
                add_extra(&mut d.extra);
                if r.has("color") {
                    d.color = r.get("color").to_ascii_lowercase();
                }
                if !owner.is_empty() {
                    d.owner = owner;
                }
                if !reviewer.is_empty() {
                    d.reviewer = reviewer;
                }
            }
        }
    }

    // ---- field sets ----
    let mut sets: IndexMap<String, SetRow> = IndexMap::new();
    for r in book.rows("field_sets") {
        let name = r.get("set").to_string();
        if !safe_name(&name, "field set", &r.at, &mut cx.errors) {
            continue;
        }
        let e = sets.entry(name.clone()).or_default();
        if !r.has("field") {
            e.description = r.get("description").to_string();
            e.extra = extra_of(r);
            continue;
        }
        if truthy(r.get("key")) {
            cx.notes.dropped.push(format!("{}: the field set {} marks {} as the key; a set's fields are shared, so the key stays each entity's own", r.at, name, r.get("field")));
        }
        let spec = field_spec(r, false);
        if e.fields.insert(r.get("field").to_string(), spec_json(&spec)).is_some() {
            cx.errors.push(format!("{}: the field set {} has {} twice", r.at, name, r.get("field")));
        }
    }

    // ---- entities ----
    let mut ents: IndexMap<String, Ent> = IndexMap::new();
    for r in book.rows("entities") {
        let name = r.get("name").to_string();
        if !safe_name(&name, "entity", &r.at, &mut cx.errors) {
            continue;
        }
        if ents.contains_key(&name) {
            cx.errors.push(format!("{}: the entity {} is in the entities sheet twice", r.at, name));
            continue;
        }
        let area = area_path(r.get("area"), &r.at, &mut cx.errors);
        let includes: Vec<(String, Option<String>)> = list(r.get("includes"))
            .into_iter()
            .map(|i| match i.split_once('(') {
                Some((s, p)) => (s.trim().to_string(), Some(p.trim_end_matches(')').trim().to_string())),
                None => (i.trim().to_string(), None),
            })
            .collect();
        ents.insert(name.clone(), Ent { row: r.clone(), area, fields: IndexMap::new(), columns: Map::new(), links: IndexMap::new(), instances: IndexMap::new(), tags: list(r.get("tags")), includes });
    }
    // an area no row of the areas sheet names is added, and said
    for e in ents.values() {
        if let Some((top, sub)) = &e.area {
            let fresh_top = !domains.contains_key(top) && !existing.map(|o| o.manifest.domains.iter().any(|d| d.name == *top)).unwrap_or(false);
            let d = domains.entry(top.clone()).or_default();
            if fresh_top && !book.rows("areas").is_empty() {
                cx.notes.guessed.push(format!("the area {} is not in the areas sheet; added with no words", top));
            }
            if let Some(s) = sub {
                let have = existing.and_then(|o| o.manifest.domains.iter().find(|d| d.name == *top)).map(|d| d.areas.iter().any(|a| a.name == *s)).unwrap_or(false);
                if !d.subs.contains_key(s) && !have {
                    if !book.rows("areas").is_empty() {
                        cx.notes.guessed.push(format!("the sub-area {} is not in the areas sheet; added with no words", area_name(top, Some(s))));
                    }
                    d.subs.insert(s.clone(), SubRow::default());
                }
            }
        }
    }

    // ---- fields: an entity's, or a link's (`From.link`) ----
    let mut link_fields: Vec<&Row> = Vec::new();
    let mut tag_notes: HashSet<(String, String)> = HashSet::new();
    for r in book.rows("fields") {
        let ent = r.get("entity");
        let field = r.get("field").to_string();
        if field.is_empty() {
            cx.errors.push(format!("{}: a field row with no field name", r.at));
            continue;
        }
        if !ents.contains_key(ent) && ent.contains('.') {
            link_fields.push(r);
            continue;
        }
        let Some(e) = ents.get_mut(ent) else {
            let why = if existing.map(|o| o.types.contains_key(ent)).unwrap_or(false) { " (it is in the space already; give its whole entities row too, so its file is written whole)" } else { "" };
            cx.errors.push(format!("{}: the field {} is on the entity `{}`, which is not in the entities sheet{}", r.at, field, ent, why));
            continue;
        };
        let spec = field_spec(r, true);
        if e.fields.insert(field.clone(), spec).is_some() {
            cx.errors.push(format!("{}: {}.{} is in the fields sheet twice", r.at, ent, field));
        }
        if r.has("column") && r.get("column") != field {
            e.columns.insert(field.clone(), json!(r.get("column")));
        }
        for t in list(r.get("tags")) {
            if !e.tags.contains(&t) {
                e.tags.push(t.clone());
            }
            if tag_notes.insert((ent.to_string(), t.clone())) {
                cx.notes.guessed.push(format!("a field has no tags in the format, so {}.{}'s tag `{}` is a tag on {}", ent, field, t, ent));
            }
        }
    }

    // ---- links ----
    let mut link_from: HashMap<String, String> = HashMap::new();
    for r in book.rows("links") {
        let from = r.get("from").to_string();
        let name = r.get("name").to_string();
        if name.is_empty() || !r.has("to") {
            cx.errors.push(format!("{}: a link needs from, name and to", r.at));
            continue;
        }
        let Some(e) = ents.get_mut(&from) else {
            cx.errors.push(format!("{}: the link {} starts at `{}`, which is not in the entities sheet", r.at, name, from));
            continue;
        };
        let mut m = Map::new();
        m.insert("to".into(), json!(r.get("to")));
        if r.has("cardinality") {
            m.insert("cardinality".into(), json!(r.get("cardinality")));
        }
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        if r.has("source") {
            let mut s = Map::new();
            s.insert("connection".into(), json!(r.get("source")));
            s.insert("table".into(), json!(r.get("table")));
            s.insert("from_key".into(), json!(r.get("from_key")));
            s.insert("to_key".into(), json!(r.get("to_key")));
            m.insert("source".into(), Json::Object(s));
        } else if r.has("table") {
            cx.notes.dropped.push(format!("{}: the link {}.{} names a table but no source (connection)", r.at, from, name));
        }
        if r.has("iri") {
            m.insert("iri".into(), json!(r.get("iri")));
        }
        // how its rows meet (0.4.14, W172): the field that holds the other end's key, or `elsewhere`
        for k in ["via", "resolved"] {
            if r.has(k) {
                m.insert(k.into(), json!(r.get(k)));
            }
        }
        put_extra(&mut m, r);
        if e.links.insert(name.clone(), m).is_some() {
            cx.errors.push(format!("{}: {} has the link {} twice", r.at, from, name));
        }
        // a guardrail may name the link with its entity (`EbsStay.stored_in`), as it must when
        // two entities declare a link of that name (W125): it is filed with that entity
        link_from.insert(format!("{}.{}", from, name), from.clone());
        link_from.entry(name).or_insert(from);
    }
    for r in link_fields {
        let (from, link) = r.get("entity").split_once('.').unwrap_or(("", ""));
        let spec = field_spec(r, false);
        match ents.get_mut(from).and_then(|e| e.links.get_mut(link)) {
            Some(l) => {
                let props = l.entry("properties").or_insert_with(|| json!({}));
                if let Some(p) = props.as_object_mut() {
                    p.insert(r.get("field").to_string(), spec_json(&spec));
                }
            }
            None => cx.errors.push(format!("{}: `{}` is neither an entity in the entities sheet nor a link in the links sheet", r.at, r.get("entity"))),
        }
    }

    // ---- instances: a short list of named things, typed by their fields ----
    for r in book.rows("instances") {
        let ent = r.get("entity");
        let field = r.get("field").to_string();
        if !r.has("row") || field.is_empty() {
            cx.errors.push(format!("{}: an instances row needs entity, row (which row it belongs to) and field", r.at));
            continue;
        }
        // the field's type, from the entity or what it is a kind of
        let mut kind = String::new();
        let mut cur = Some(ent.to_string());
        let mut hops = 0;
        while let Some(n) = cur.take() {
            if let Some(f) = ents.get(&n).and_then(|e| e.fields.get(&field)) {
                kind = f.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
                break;
            }
            if let Some(t) = existing.and_then(|o| o.types.get(&n)).and_then(|t| t.properties.get(&field)) {
                kind = t.normalize().kind;
                break;
            }
            hops += 1;
            cur = ents.get(&n).map(|e| e.row.get("kind_of").to_string()).filter(|p| !p.is_empty() && hops < 8);
        }
        let Some(e) = ents.get_mut(ent) else {
            cx.errors.push(format!("{}: an instance of `{}`, which is not in the entities sheet", r.at, ent));
            continue;
        };
        let v = typed(r.get("value"), is_text_type(&kind) && !kind.is_empty());
        e.instances.entry(r.get("row").to_string()).or_default().insert(field, v);
    }

    // ---- an entity's key, its source, and its file ----
    let set_fields = |name: &str| -> Option<Vec<(String, Json)>> {
        if let Some(set) = sets.get(name) {
            return Some(set.fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        }
        existing.and_then(|o| o.field_sets.get(name)).map(|fs| fs.properties.iter().map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap_or(Json::Null))).collect())
    };
    let mut ent_area: HashMap<String, Option<(String, Option<String>)>> = HashMap::new();
    let mut ent_docs: Vec<(String, Option<String>, String, Json)> = Vec::new();
    let parent_area: HashMap<String, Option<(String, Option<String>)>> = ents.iter().map(|(n, e)| (n.clone(), e.area.clone())).collect();
    let parent_of: HashMap<String, String> = ents.iter().map(|(n, e)| (n.clone(), e.row.get("kind_of").to_string())).filter(|(_, p)| !p.is_empty()).collect();
    let names: Vec<String> = ents.keys().cloned().collect();
    for name in names {
        let e = ents.get_mut(&name).expect("entity");
        let r = e.row.clone();
        let key = r.get("key").to_string();
        if !key.is_empty() {
            if let Some(f) = e.fields.get_mut(&key) {
                f.insert("key".into(), json!(true));
                // keep the order: key after type
                let mut m = Map::new();
                for (k, v) in f.iter() {
                    m.insert(k.clone(), v.clone());
                    if k == "type" {
                        m.insert("key".into(), json!(true));
                    }
                }
                *f = m;
            } else if let Some(pos) = e.includes.iter().position(|(s, p)| set_fields(s).map(|fs| fs.iter().any(|(f, _)| match p { Some(p) => format!("{}_{}", p, f) == key, None => *f == key })).unwrap_or(false)) {
                // a set's field is never the key: that set's fields are written on the entity itself
                let (s, p) = e.includes.remove(pos);
                for (f, spec) in set_fields(&s).unwrap_or_default() {
                    let fname = match &p { Some(p) => format!("{}_{}", p, f), None => f };
                    let mut m = match spec {
                        Json::String(t) => {
                            let mut m = Map::new();
                            m.insert("type".into(), json!(t));
                            m
                        }
                        Json::Object(m) => m,
                        _ => Map::new(),
                    };
                    m.retain(|k, v| !(k == "key" || (k == "required" && v == &json!(false)) || (k == "values" && v.as_array().map(|a| a.is_empty()).unwrap_or(false)) || (k == "description" && v.as_str() == Some(""))));
                    if fname == key {
                        let mut k2 = Map::new();
                        for (k, v) in m {
                            k2.insert(k.clone(), v);
                            if k == "type" {
                                k2.insert("key".into(), json!(true));
                            }
                        }
                        m = k2;
                    }
                    e.fields.entry(fname).or_insert(m);
                }
                cx.notes.guessed.push(format!("{}'s key {} comes from the field set {}; a set's field is never the key, so {}'s fields are written on {} itself instead of included", name, key, s, s, name));
            } else if r.has("kind_of") {
                // a kind's key is its parent's; the source says how its own rows name it
            } else {
                cx.notes.person.push(format!("{}: {}'s key {} is not one of its fields; add the field, or fix the key", r.at, name, key));
            }
        }
        let marked: Option<String> = e.fields.iter().find(|(_, f)| f.get("key") == Some(&json!(true))).map(|(n, _)| n.clone());
        let mut doc = Map::new();
        doc.insert("entity".into(), json!(name));
        if r.has("description") {
            doc.insert("description".into(), json!(r.get("description")));
        }
        if r.has("kind_of") {
            doc.insert("extends".into(), json!(r.get("kind_of")));
        }
        if r.has("where") {
            if !r.has("kind_of") {
                cx.errors.push(format!("{}: {} says where but is not a kind of anything (kind_of)", r.at, name));
            }
            doc.insert("where".into(), Json::Object(where_pairs(r.get("where"), &r.at, &mut cx.errors)));
        }
        if let Some((top, sub)) = &e.area {
            doc.insert("area".into(), json!(area_name(top, sub.as_deref())));
        }
        if r.has("owner") {
            doc.insert("owner".into(), json!(r.get("owner")));
        }
        if !e.tags.is_empty() {
            doc.insert("tags".into(), json!(e.tags));
        }
        if !e.fields.is_empty() {
            doc.insert("properties".into(), Json::Object(e.fields.iter().map(|(k, v)| (k.clone(), spec_json(v))).collect()));
        }
        if !e.includes.is_empty() {
            doc.insert("includes".into(), Json::Array(e.includes.iter().map(|(s, p)| match p { Some(p) => json!({ "set": s, "prefix": p }), None => json!(s) }).collect()));
        }
        if !e.links.is_empty() {
            doc.insert("relationships".into(), Json::Object(e.links.iter().map(|(k, v)| (k.clone(), Json::Object(v.clone()))).collect()));
        }
        let src_key = if key.is_empty() { marked.clone().unwrap_or_default() } else { key.clone() };
        if r.has("source") {
            let conn = r.get("source");
            let mcp = kinds.get(conn).map(|k| k == "mcp").unwrap_or(false);
            let (mut table, mut tool) = (r.get("table").to_string(), r.get("tool").to_string());
            if mcp && tool.is_empty() && !table.is_empty() {
                cx.notes.guessed.push(format!("{}: {} is bound to the MCP source {}, so its table {} is read as the tool to call", r.at, name, conn, table));
                tool = std::mem::take(&mut table);
            }
            let mut s = Map::new();
            s.insert("connection".into(), json!(conn));
            if !table.is_empty() {
                s.insert("table".into(), json!(table));
            }
            if !tool.is_empty() {
                s.insert("tool".into(), json!(tool));
            }
            if !src_key.is_empty() {
                s.insert("key".into(), json!(src_key));
            }
            if !e.columns.is_empty() {
                s.insert("columns".into(), Json::Object(e.columns.clone()));
            }
            if r.has("params") {
                for v in split_top(r.get("params"), ',') {
                    if let Some(why) = secret_value(v.split_once('=').map(|(_, x)| x).unwrap_or("")) {
                        cx.errors.push(format!("{}: a param of {} {}; the ontology never holds credentials", r.at, name, why));
                    }
                }
                s.insert("params".into(), Json::Object(params(r.get("params"), &r.at, "params", &mut cx.errors)));
            }
            doc.insert("source".into(), Json::Object(s));
        } else {
            if r.has("table") || r.has("tool") {
                cx.notes.dropped.push(format!("{}: {} names a table or tool but no source (connection), so it is not bound to rows", r.at, name));
            }
            if !e.columns.is_empty() {
                cx.notes.dropped.push(format!("{}: {}'s fields name source columns, but it has no source", r.at, name));
            }
        }
        if r.has("sample") {
            let mut s = Map::new();
            s.insert("connection".into(), json!(r.get("sample")));
            s.insert("table".into(), json!(r.get("sample_table")));
            if !src_key.is_empty() {
                s.insert("key".into(), json!(src_key));
            }
            doc.insert("sample".into(), Json::Object(s));
        }
        if !e.instances.is_empty() {
            doc.insert("instances".into(), Json::Array(e.instances.values().map(|m| Json::Object(m.clone())).collect()));
        }
        if r.has("iri") {
            doc.insert("iri".into(), json!(r.get("iri")));
        }
        put_extra(&mut doc, &r);
        if r.has("owner") {
            add_owner(r.get("owner"), &mut owners);
        }
        // a kind that says no area of its own is in its parent's: its file goes there too
        let mut placed = e.area.clone();
        let mut up = r.get("kind_of").to_string();
        let mut hops = 0;
        while placed.is_none() && !up.is_empty() && hops < 8 {
            hops += 1;
            placed = parent_area.get(&up).cloned().flatten().or_else(|| {
                existing.and_then(|o| o.domain_of(&up)).map(|d| {
                    let (t, s) = crate::ontology::split_area(&d);
                    (t.to_string(), s.map(|x| x.to_string()))
                })
            });
            up = parent_of.get(&up).cloned().unwrap_or_default();
        }
        let file = match &placed {
            Some((top, Some(sub))) => format!("types/{}/{}/{}.yaml", folder(top), folder(sub), edit::file_slug(&name)),
            Some((top, None)) => format!("types/{}/{}.yaml", folder(top), edit::file_slug(&name)),
            None => format!("types/{}.yaml", edit::file_slug(&name)),
        };
        ent_area.insert(name.clone(), placed.clone());
        ent_docs.push((name.clone(), existing.and_then(|o| o.types.get(&name)).map(|t| t.file.clone()), file, Json::Object(doc)));
    }
    let area_of = |n: &str| -> Option<(String, Option<String>)> {
        if let Some(a) = ent_area.get(n) {
            return a.clone();
        }
        let d = existing.and_then(|o| o.domain_of(n))?;
        let (t, s) = crate::ontology::split_area(&d);
        Some((t.to_string(), s.map(|x| x.to_string())))
    };

    // ---- actions ----
    let mut action_area: HashMap<String, Option<String>> = HashMap::new();
    let mut action_docs: Vec<(String, Option<String>, String, Json)> = Vec::new();
    for r in book.rows("actions") {
        let name = r.get("name").to_string();
        if !safe_name(&name, "action", &r.at, &mut cx.errors) {
            continue;
        }
        if action_area.contains_key(&name) {
            cx.errors.push(format!("{}: the action {} is in the actions sheet twice", r.at, name));
            continue;
        }
        let inputs = pairs(r.get("inputs"), &r.at, "inputs", &mut cx.errors);
        let mut effects = Vec::new();
        for eff in split_top(r.get("effects"), ';') {
            let t: Vec<&str> = eff.split_whitespace().collect();
            match t.as_slice() {
                [verb @ ("create" | "remove"), rel, from, "->", to] => effects.push(json!({ *verb: { "relationship": rel, "from": from, "to": to } })),
                _ => cx.errors.push(format!("{}: the effect `{}` of {} is not `create <link> <from input> -> <to input>` (or remove)", r.at, eff, name)),
            }
        }
        let mut m = Map::new();
        m.insert("action".into(), json!(name));
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        if !inputs.is_empty() {
            m.insert("inputs".into(), Json::Object(inputs.clone()));
        }
        if !effects.is_empty() {
            m.insert("effects".into(), Json::Array(effects));
        }
        let checks = list(r.get("checks"));
        if !checks.is_empty() {
            m.insert("checks".into(), json!(checks));
        }
        // `BAG-020: offloading happens before screening; BAG-021: …`, each with its reason
        let mut skips: Vec<Json> = Vec::new();
        for part in split_top(r.get("skips"), ';') {
            let (id, why) = part.split_once(':').map(|(a, b)| (a.trim(), b.trim().trim_matches('"').trim())).unwrap_or((part.trim(), ""));
            if id.is_empty() || why.is_empty() {
                cx.errors.push(format!("{}: the skip `{}` of {} needs a guardrail and its reason: `ID: why it is left out`, several separated by `;`", r.at, part, name));
                continue;
            }
            skips.push(json!({ "id": id, "reason": why }));
        }
        if !skips.is_empty() {
            m.insert("skips".into(), Json::Array(skips));
        }
        // who approves (format 5 `approvals:`): one entry per line, `when => by`; a line with no `=>`
        // is a `by` alone, and `[a, b]` is several names who each approve
        if r.has("approvals") && !r.get("approvals").trim().is_empty() {
            m.insert("approvals".into(), approvals_cell(r.get("approvals")));
        }
        if r.has("side_effects") {
            m.insert("side_effects".into(), json!(r.get("side_effects")));
        }
        let tags = list(r.get("tags"));
        if !tags.is_empty() {
            m.insert("tags".into(), json!(tags));
        }
        if r.has("iri") {
            m.insert("iri".into(), json!(r.get("iri")));
        }
        put_extra(&mut m, r);
        // its area: the first input that is an entity, else the folder it came from
        let top = inputs.values().filter_map(|t| t.as_str()).find_map(|t| area_of(t).map(|(top, _)| top)).or_else(|| r.folder.clone());
        let file = match &top {
            Some(t) => format!("actions/{}/{}.yaml", folder(t), edit::file_slug(&name)),
            None => format!("actions/{}.yaml", edit::file_slug(&name)),
        };
        action_area.insert(name.clone(), top);
        action_docs.push((name.clone(), existing.and_then(|o| o.actions.get(&name)).map(|a| a.file.clone()), file, Json::Object(m)));
    }

    // ---- guardrails: ids that fit the ones already there ----
    let mut used: HashSet<String> = existing.map(|o| o.constraints.keys().cloned().collect()).unwrap_or_default();
    let mut by_target: HashMap<String, IndexMap<String, usize>> = HashMap::new();
    let mut by_area: HashMap<String, IndexMap<String, usize>> = HashMap::new();
    let mut top_n: HashMap<String, (u64, usize)> = HashMap::new();
    let guard_area = |applies: &str| -> Option<(String, Option<String>)> {
        if let Some(a) = area_of(applies) {
            return Some(a);
        }
        if let Some(from) = link_from.get(applies).cloned().or_else(|| existing.and_then(|o| o.relationships.iter().find(|r| r.name == applies || r.qualified() == applies)).map(|r| r.from.clone())) {
            return area_of(&from);
        }
        if let Some(Some(t)) = action_area.get(applies) {
            return Some((t.clone(), None));
        }
        None
    };
    let note_id = |id: &str, applies: &str, used: &mut HashSet<String>, by_target: &mut HashMap<String, IndexMap<String, usize>>, by_area: &mut HashMap<String, IndexMap<String, usize>>, top_n: &mut HashMap<String, (u64, usize)>| {
        used.insert(id.to_string());
        if let Some((p, n, w)) = id_parts(id) {
            *by_target.entry(applies.to_string()).or_default().entry(p.clone()).or_insert(0) += 1;
            if let Some((t, _)) = guard_area(applies) {
                *by_area.entry(t).or_default().entry(p.clone()).or_insert(0) += 1;
            }
            let e = top_n.entry(p).or_insert((0, w));
            e.0 = e.0.max(n);
            e.1 = e.1.max(w);
        }
    };
    if let Some(o) = existing {
        for c in o.constraints.values() {
            note_id(&c.id, &c.applies_to, &mut used, &mut by_target, &mut by_area, &mut top_n);
        }
    }
    for r in book.rows("guardrails") {
        if r.has("id") {
            note_id(r.get("id"), r.get("applies_to"), &mut used, &mut by_target, &mut by_area, &mut top_n);
        }
    }
    let most = |m: Option<&IndexMap<String, usize>>| -> Option<String> { m.and_then(|m| m.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(p, _)| p.clone())) };
    // A row with no id that the space already has keeps the space's id: the same rule on the same
    // thing (spaces and line breaks aside), else the same name on it (its rule changed). Rules
    // first, then names; a guardrail is matched once, never one another row names by its id.
    // Importing the same sheets twice proposes no guardrail again.
    let ws = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut matched: HashMap<usize, (String, bool)> = HashMap::new();
    if let Some(o) = existing {
        let rows = book.rows("guardrails");
        let mut claimed: HashSet<String> = rows.iter().filter(|r| r.has("id")).map(|r| r.get("id").to_string()).collect();
        for by_rule in [true, false] {
            for (i, r) in rows.iter().enumerate() {
                if r.has("id") || matched.contains_key(&i) || !r.has("applies_to") || !r.has(if by_rule { "rule" } else { "name" }) {
                    continue;
                }
                let hit = o.constraints.values().find(|c| c.applies_to == r.get("applies_to") && !claimed.contains(&c.id) && if by_rule { ws(&c.rule) == ws(r.get("rule")) } else { ws(&c.name) == ws(r.get("name")) });
                if let Some(c) = hit {
                    claimed.insert(c.id.clone());
                    matched.insert(i, (c.id.clone(), by_rule));
                }
            }
        }
    }
    // file → its guardrails (each with its area's file)
    let mut guard_files: IndexMap<String, Vec<Json>> = IndexMap::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for (i, r) in book.rows("guardrails").iter().enumerate() {
        let applies = r.get("applies_to").to_string();
        if applies.is_empty() || !r.has("rule") || !r.has("name") {
            cx.errors.push(format!("{}: a guardrail needs applies_to, name and rule", r.at));
            continue;
        }
        let area = guard_area(&applies);
        let mut rule = r.get("rule").to_string();
        let id = if r.has("id") {
            r.get("id").to_string()
        } else if let Some((id, by_rule)) = matched.get(&i) {
            let have = existing.and_then(|o| o.constraints.get(id));
            if *by_rule {
                // only spaces differ: the space's text stays as it is
                if let Some(c) = have {
                    rule = c.rule.clone();
                }
                cx.notes.guessed.push(format!("{}: the guardrail \"{}\" had no id; {} already has it with the same rule, so it is {}", r.at, r.get("name"), applies, id));
            } else {
                cx.notes.guessed.push(format!("{}: the guardrail \"{}\" had no id; {} already has a guardrail of that name with another rule, so it is {}", r.at, r.get("name"), applies, id));
            }
            id.clone()
        } else {
            let prefix = most(by_target.get(&applies)).or_else(|| area.as_ref().and_then(|(t, _)| most(by_area.get(t)))).unwrap_or_else(|| derived_prefix(area.as_ref().map(|(t, _)| t.as_str()), &applies));
            let (mut n, w) = top_n.get(&prefix).copied().map(|(n, w)| (n + 1, w.max(3))).unwrap_or((1, 3));
            let mut id = format!("{}-{:0w$}", prefix, n, w = w);
            while used.contains(&id) {
                n += 1;
                id = format!("{}-{:0w$}", prefix, n, w = w);
            }
            note_id(&id, &applies, &mut used, &mut by_target, &mut by_area, &mut top_n);
            cx.notes.guessed.push(format!("{}: the guardrail \"{}\" had no id; it is {}", r.at, r.get("name"), id));
            id
        };
        if !safe_name(&id, "guardrail", &r.at, &mut cx.errors) {
            continue;
        }
        if !seen_ids.insert(id.clone()) {
            cx.errors.push(format!("{}: the guardrail id {} is used twice", r.at, id));
            continue;
        }
        let sev = match r.get("severity").to_ascii_lowercase().as_str() {
            "" => None,
            s @ ("block" | "warn" | "info") => Some(s.to_string()),
            "blocking" | "error" | "must" => {
                cx.notes.guessed.push(format!("{}: severity `{}` read as block", r.at, r.get("severity")));
                Some("block".into())
            }
            "warning" | "should" => {
                cx.notes.guessed.push(format!("{}: severity `{}` read as warn", r.at, r.get("severity")));
                Some("warn".into())
            }
            other => {
                cx.errors.push(format!("{}: severity `{}` is not block, warn or info", r.at, other));
                None
            }
        };
        let mut m = Map::new();
        m.insert("id".into(), json!(id));
        m.insert("name".into(), json!(r.get("name")));
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        m.insert("applies_to".into(), json!(applies));
        m.insert("rule".into(), json!(rule));
        if r.has("sql") {
            m.insert("sql".into(), json!(r.get("sql")));
        }
        if let Some(s) = sev {
            m.insert("severity".into(), json!(s));
        }
        if r.has("rationale") {
            m.insert("rationale".into(), json!(r.get("rationale")));
        }
        if r.has("owner") {
            m.insert("owner".into(), json!(r.get("owner")));
            add_owner(r.get("owner"), &mut owners);
        }
        let tags = list(r.get("tags"));
        if !tags.is_empty() {
            m.insert("tags".into(), json!(tags));
        }
        if r.has("iri") {
            m.insert("iri".into(), json!(r.get("iri")));
        }
        put_extra(&mut m, r);
        let doc = Json::Object(m);
        match already(existing.and_then(|o| o.constraints.get(&id)).map(|c| (c, c.file.as_str())), &doc) {
            Already::Same => {
                cx.unchanged += 1;
                continue;
            }
            Already::Different(f) => {
                cx.notes.person.push(format!("{}: the guardrail {} is already in {} with another definition, so the sheets' version was not imported; change it there", r.at, id, f));
                continue;
            }
            Already::New => {}
        }
        let file = match (&area, r.folder.as_deref()) {
            (Some((top, Some(sub))), _) => format!("constraints/{}/{}.yaml", folder(top), folder(sub)),
            (Some((top, None)), _) => format!("constraints/{}.yaml", folder(top)),
            (None, Some(f)) => format!("constraints/{}.yaml", folder(f)),
            (None, None) => "constraints/general.yaml".to_string(),
        };
        guard_files.entry(file).or_default().push(doc);
    }

    // ---- words ----
    let mut word_files: IndexMap<String, Vec<Json>> = IndexMap::new();
    for r in book.rows("words") {
        let term = r.get("term").to_string();
        if term.is_empty() || !r.has("means") {
            cx.errors.push(format!("{}: a word needs term and means", r.at));
            continue;
        }
        let mut m = Map::new();
        m.insert("term".into(), json!(term));
        m.insert("means".into(), json!(r.get("means")));
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        if r.has("iri") {
            m.insert("iri".into(), json!(r.get("iri")));
        }
        put_extra(&mut m, r);
        if let Some(o) = existing {
            if let Some(g) = o.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(&term) && g.means == r.get("means")) {
                if g.description == r.get("description") && serde_json::to_value(&g.extra).ok() == Some(Json::Object(extra_of(r))) {
                    cx.unchanged += 1;
                } else {
                    cx.notes.person.push(format!("{}: the word \"{}\" for {} is already in the glossary with other words, so the sheets' version was not imported", r.at, term, r.get("means")));
                }
                continue;
            }
        }
        let top = area_of(r.get("means")).map(|(t, _)| t).or_else(|| action_area.get(r.get("means")).cloned().flatten()).or_else(|| r.folder.clone());
        let file = match top {
            Some(t) => format!("glossary/{}.yaml", folder(&t)),
            None => "glossary/glossary.yaml".to_string(),
        };
        word_files.entry(file).or_default().push(Json::Object(m));
    }

    // ---- metrics (a row per variant: `when`) and functions ----
    let mut metric_groups: IndexMap<String, Vec<&Row>> = IndexMap::new();
    for r in book.rows("metrics") {
        if !safe_name(r.get("name"), "metric", &r.at, &mut cx.errors) {
            continue;
        }
        metric_groups.entry(r.get("name").to_string()).or_default().push(r);
    }
    let metric_source = |r: &Row, errors: &mut Vec<String>| -> Option<Map<String, Json>> {
        if !r.has("connection") {
            return None;
        }
        let conn = r.get("connection");
        let mut s = Map::new();
        s.insert("connection".into(), json!(conn));
        if r.has("table_or_tool") {
            let mcp = kinds.get(conn).map(|k| k == "mcp").unwrap_or(false);
            s.insert(if mcp { "tool" } else { "table" }.into(), json!(r.get("table_or_tool")));
        }
        if r.has("params") {
            s.insert("params".into(), Json::Object(params(r.get("params"), &r.at, "params", errors)));
        }
        if r.has("filter") {
            s.insert("filter".into(), json!(r.get("filter")));
        }
        if r.has("measure") {
            s.insert("measure".into(), json!(r.get("measure")));
        }
        Some(s)
    };
    let basis_of = |r: &Row, errors: &mut Vec<String>| -> Option<String> {
        match r.get("basis").to_ascii_lowercase().as_str() {
            "" => None,
            "modeled" => Some("modelled".into()),
            other => match crate::schema::Basis::parse(other) {
                Some(b) => Some(b.word().to_string()),
                None => {
                    errors.push(format!("{}: basis `{}` is not one of {}", r.at, other, crate::schema::Basis::words()));
                    None
                }
            },
        }
    };
    // area folder → (metrics, functions)
    let mut logic: IndexMap<String, (Vec<Json>, Vec<Json>)> = IndexMap::new();
    for (name, rows) in &metric_groups {
        let main = rows.iter().find(|r| !r.has("when")).copied().unwrap_or(rows[0]);
        for r in rows.iter() {
            if r.has("params") {
                for v in split_top(r.get("params"), ',') {
                    if let Some(why) = secret_value(v.split_once('=').map(|(_, x)| x).unwrap_or("")) {
                        cx.errors.push(format!("{}: a param of the metric {} {}; the ontology never holds credentials", r.at, name, why));
                    }
                }
            }
        }
        let mut m = Map::new();
        m.insert("metric".into(), json!(name));
        if main.has("description") && !main.has("when") {
            m.insert("description".into(), json!(main.get("description")));
        }
        if !main.has("when") {
            if let Some(s) = metric_source(main, &mut cx.errors) {
                m.insert("source".into(), Json::Object(s));
            }
        }
        let variants: Vec<Json> = rows
            .iter()
            .filter(|r| r.has("when"))
            .map(|r| {
                let mut v = Map::new();
                v.insert("when".into(), json!(r.get("when")));
                if r.has("description") {
                    v.insert("description".into(), json!(r.get("description")));
                }
                v.insert("source".into(), Json::Object(metric_source(r, &mut cx.errors).unwrap_or_default()));
                if let Some(b) = basis_of(r, &mut cx.errors) {
                    v.insert("basis".into(), json!(b));
                }
                put_extra(&mut v, r);
                Json::Object(v)
            })
            .collect();
        if !variants.is_empty() {
            m.insert("variants".into(), Json::Array(variants));
        }
        let rows_with_words = rows.iter().find(|r| !r.has("when")).copied();
        if let Some(r) = rows_with_words {
            for k in ["grain", "sql", "owner", "caveats"] {
                if r.has(k) {
                    m.insert(k.into(), json!(r.get(k)));
                }
            }
            if r.has("owner") {
                add_owner(r.get("owner"), &mut owners);
            }
            let tags = list(r.get("tags"));
            if !tags.is_empty() {
                m.insert("tags".into(), json!(tags));
            }
            if let Some(b) = basis_of(r, &mut cx.errors) {
                m.insert("basis".into(), json!(b));
            }
            put_extra(&mut m, r);
        }
        let doc = Json::Object(m);
        match already(existing.and_then(|o| o.metrics.get(name)).map(|x| (x, x.file.as_str())), &doc) {
            Already::Same => {
                cx.unchanged += 1;
                continue;
            }
            Already::Different(f) => {
                cx.notes.person.push(format!("{}: the metric {} is already in {} with another definition, so the sheets' version was not imported", main.at, name, f));
                continue;
            }
            Already::New => {}
        }
        logic.entry(main.folder.clone().unwrap_or_default()).or_default().0.push(doc);
    }
    let mut seen_fn: HashSet<String> = HashSet::new();
    for r in book.rows("functions") {
        let name = r.get("name").to_string();
        if !safe_name(&name, "function", &r.at, &mut cx.errors) {
            continue;
        }
        if !seen_fn.insert(name.clone()) {
            cx.errors.push(format!("{}: the function {} is in the functions sheet twice", r.at, name));
            continue;
        }
        let mut m = Map::new();
        m.insert("function".into(), json!(name));
        if r.has("description") {
            m.insert("description".into(), json!(r.get("description")));
        }
        let inputs = pairs(r.get("inputs"), &r.at, "inputs", &mut cx.errors);
        if !inputs.is_empty() {
            m.insert("inputs".into(), Json::Object(inputs));
        }
        let outputs = pairs(r.get("outputs"), &r.at, "outputs", &mut cx.errors);
        if !outputs.is_empty() {
            m.insert("outputs".into(), Json::Object(outputs));
        }
        if r.has("runs") {
            let t: Vec<&str> = r.get("runs").split_whitespace().collect();
            let mut runs = Map::new();
            match t.as_slice() {
                ["mcp", server, tool] => {
                    runs.insert("kind".into(), json!("mcp"));
                    runs.insert("server".into(), json!(server));
                    runs.insert("tool".into(), json!(tool));
                }
                ["http", url] | ["http", url, _] => {
                    runs.insert("kind".into(), json!("http"));
                    runs.insert("url".into(), json!(url));
                    if let Some(method) = t.get(2) {
                        runs.insert("method".into(), json!(method));
                    }
                    if let Some(why) = secret_value(url) {
                        cx.errors.push(format!("{}: the address of {} {}; the ontology never holds credentials", r.at, name, why));
                    }
                }
                ["manual"] => {
                    runs.insert("kind".into(), json!("manual"));
                }
                _ => cx.errors.push(format!("{}: runs `{}` of {} is not `mcp <server> <tool>`, `http <url>` or `manual`", r.at, r.get("runs"), name)),
            }
            if r.has("args") {
                for v in split_top(r.get("args"), ',') {
                    if let Some(why) = secret_value(v.split_once('=').map(|(_, x)| x).unwrap_or("")) {
                        cx.errors.push(format!("{}: an argument of {} {}; the ontology never holds credentials", r.at, name, why));
                    }
                }
                runs.insert("args".into(), Json::Object(params(r.get("args"), &r.at, "args", &mut cx.errors)));
            }
            m.insert("runs".into(), Json::Object(runs));
        } else if r.has("args") {
            cx.notes.dropped.push(format!("{}: args on {}, which says nowhere it runs", r.at, name));
        }
        if r.has("writes_back") {
            // "Entity [connection [table]]", several separated by `;` (format 4)
            let all: Vec<Json> = r
                .get("writes_back")
                .split(';')
                .map(|one| one.split_whitespace().collect::<Vec<&str>>())
                .filter(|t| !t.is_empty())
                .map(|t| {
                    let mut w = Map::new();
                    w.insert("entity".into(), json!(t[0]));
                    if let Some(c) = t.get(1) {
                        w.insert("connection".into(), json!(c));
                    }
                    if let Some(tb) = t.get(2) {
                        w.insert("table".into(), json!(tb));
                    }
                    Json::Object(w)
                })
                .collect();
            match all.len() {
                0 => {}
                1 => {
                    m.insert("writes_back".into(), all[0].clone());
                }
                _ => {
                    m.insert("writes_back".into(), Json::Array(all));
                }
            }
        }
        let callers = list(r.get("may_be_called_by"));
        if !callers.is_empty() {
            m.insert("may_be_called_by".into(), json!(callers));
        }
        for k in ["owner", "caveats"] {
            if r.has(k) {
                m.insert(k.into(), json!(r.get(k)));
            }
        }
        if r.has("owner") {
            add_owner(r.get("owner"), &mut owners);
        }
        let tags = list(r.get("tags"));
        if !tags.is_empty() {
            m.insert("tags".into(), json!(tags));
        }
        put_extra(&mut m, r);
        let doc = Json::Object(m);
        match already(existing.and_then(|o| o.functions.get(&name)).map(|x| (x, x.file.as_str())), &doc) {
            Already::Same => {
                cx.unchanged += 1;
                continue;
            }
            Already::Different(f) => {
                cx.notes.person.push(format!("{}: the function {} is already in {} with another definition, so the sheets' version was not imported", r.at, name, f));
                continue;
            }
            Already::New => {}
        }
        logic.entry(r.folder.clone().unwrap_or_default()).or_default().1.push(doc);
    }

    if !cx.errors.is_empty() {
        let n = cx.errors.len();
        let shown: Vec<String> = cx.errors.iter().take(40).map(|e| format!("  {}", e)).collect();
        let more = if n > 40 { format!("\n  … and {} more", n - 40) } else { String::new() };
        bail!("the sheets can't be imported as they are, so nothing was written ({} problem{}):\n{}{}", n, if n == 1 { "" } else { "s" }, shown.join("\n"), more);
    }

    // ---- the files ----
    let uses3 = !sets.is_empty() || domains.values().any(|d| !d.subs.is_empty() || d.has_steward()) || ents.values().any(|e| !e.includes.is_empty() || e.row.has("sample"));
    for (conn, (_, doc)) in &sources {
        let have = existing.and_then(|o| o.sources.get(conn)).map(|s| s.file.clone());
        cx.single("source", conn, have, &format!("sources/{}.yaml", edit::file_slug(conn)), doc)?;
    }
    for (name, set) in &sets {
        let mut m = Map::new();
        m.insert("field_set".into(), json!(name));
        if !set.description.is_empty() {
            m.insert("description".into(), json!(set.description));
        }
        m.insert("properties".into(), Json::Object(set.fields.clone()));
        if !set.extra.is_empty() {
            m.insert("extra".into(), Json::Object(set.extra.clone()));
        }
        let have = existing.and_then(|o| o.field_sets.get(name)).map(|f| f.file.clone());
        cx.single("field set", name, have, &format!("fields/{}.yaml", edit::file_slug(name)), &Json::Object(m))?;
    }
    for (name, have, file, doc) in &ent_docs {
        cx.single("entity", name, have.clone(), file, doc)?;
    }
    for (name, have, file, doc) in &action_docs {
        cx.single("action", name, have.clone(), file, doc)?;
    }
    for (file, items) in guard_files {
        cx.list("constraints", &file, items, validate::LAYOUT_GUARDRAILS_PER_FILE)?;
    }
    for (file, items) in word_files {
        cx.list("terms", &file, items, usize::MAX)?;
    }
    for (area, (ms, fs)) in logic {
        let base = if area.is_empty() { "logic/logic".to_string() } else { format!("logic/{}", folder(&area)) };
        let base_m = if area.is_empty() { "logic/metrics.yaml".to_string() } else { format!("{}.yaml", base) };
        if uses3 && !ms.is_empty() && !fs.is_empty() {
            let p = cx.free(&format!("{}.yaml", base));
            let text = to_yaml(&json!({ "metrics": ms, "functions": fs }), "")?;
            cx.files.insert(p, text);
        } else {
            cx.list("metrics", &base_m, ms.clone(), usize::MAX)?;
            let fpath = if area.is_empty() { "logic/functions.yaml".to_string() } else if ms.is_empty() { format!("{}.yaml", base) } else { format!("{}-functions.yaml", base) };
            cx.list("functions", &fpath, fs, usize::MAX)?;
        }
    }

    // ---- people.yaml: every owner a team, merged with those already there ----
    let mut people = existing.and_then(|o| o.people.clone()).unwrap_or_default();
    let mut teams = 0usize;
    for o in &owners {
        if crate::people::entry_for(Some(&people), o).is_none() {
            people.people.push(crate::schema::Person { name: o.clone(), team: Some(true), ..Default::default() });
            teams += 1;
        }
    }
    let people_text = if teams > 0 { Some(crate::people::render(&people)) } else { None };

    // ---- ontology.yaml: the areas and sub-areas, no `types:` lists ----
    let domain_json = |top: &str, d: &AreaRow| -> Json {
        let mut m = Map::new();
        m.insert("name".into(), json!(top));
        if !d.description.is_empty() {
            m.insert("description".into(), json!(d.description));
        }
        if !d.color.is_empty() {
            m.insert("color".into(), json!(d.color));
        }
        for (k, v) in [("owner", &d.owner), ("reviewer", &d.reviewer)] {
            if !v.is_empty() {
                m.insert(k.into(), json!(v));
            }
        }
        if !d.extra.is_empty() {
            m.insert("extra".into(), Json::Object(d.extra.clone()));
        }
        if !d.subs.is_empty() {
            m.insert("areas".into(), Json::Array(d.subs.iter().map(|(s, sr)| sr.to_json(s)).collect()));
        }
        Json::Object(m)
    };
    let manifest: Option<String> = match existing {
        None => {
            let space = book.rows("space").first();
            let mut m = Map::new();
            let name = space.map(|r| r.get("name")).filter(|n| !n.is_empty()).unwrap_or(space_name);
            m.insert("name".into(), json!(name));
            m.insert("version".into(), json!(space.map(|r| r.get("version")).filter(|v| !v.is_empty()).unwrap_or("0.1.0")));
            m.insert("description".into(), json!(space.map(|r| r.get("description")).filter(|v| !v.is_empty()).unwrap_or("Imported from sheets.")));
            if let Some(ns) = space.map(|r| r.get("namespace")).filter(|v| !v.is_empty()) {
                m.insert("namespace".into(), json!(ns));
            }
            // a new space says format 5, so an older Lorefile refuses it in words
            m.insert("format".into(), json!(crate::schema::FORMAT));
            if !domains.is_empty() {
                m.insert("areas".into(), Json::Array(domains.iter().map(|(t, d)| domain_json(t, d)).collect()));
            }
            if let Some(r) = space {
                put_extra(&mut m, r);
            }
            Some(to_yaml(&Json::Object(m), "")?)
        }
        Some(o) => {
            // add the areas the space doesn't have yet; keep everything else as written
            let text = std::fs::read_to_string(o.root.join("ontology.yaml")).unwrap_or_default();
            let mut doc: serde_yaml::Value = serde_yaml::from_str(&text).unwrap_or(serde_yaml::Value::Mapping(Default::default()));
            let mut changed = false;
            if let Some(map) = doc.as_mapping_mut() {
                let key = serde_yaml::Value::String("areas".into());
                if !map.contains_key(&key) && !domains.is_empty() {
                    map.insert(key.clone(), serde_yaml::Value::Sequence(vec![]));
                }
                if let Some(seq) = map.get_mut(&key).and_then(|d| d.as_sequence_mut()) {
                    for (top, d) in &domains {
                        let pos = seq.iter().position(|x| x.get("name").and_then(|n| n.as_str()) == Some(top.as_str()));
                        match pos {
                            None => {
                                seq.push(serde_yaml::to_value(domain_json(top, d)).unwrap_or_default());
                                changed = true;
                            }
                            Some(i) => {
                                let item = &mut seq[i];
                                // the sheet's owner and reviewer of an area the space has: the sheet's say
                                let set = |m: &mut serde_yaml::Mapping, k: &str, v: &str| -> bool {
                                    let key = serde_yaml::Value::String(k.into());
                                    if v.is_empty() || m.get(&key).and_then(|x| x.as_str()) == Some(v) {
                                        return false;
                                    }
                                    m.insert(key, serde_yaml::Value::String(v.to_string()));
                                    true
                                };
                                // and its `extra:` keys: the sheet's say, the others kept
                                let set_extra = |m: &mut serde_yaml::Mapping, extra: &Map<String, Json>| -> bool {
                                    let ek = serde_yaml::Value::String("extra".into());
                                    if extra.is_empty() {
                                        return false;
                                    }
                                    if !m.contains_key(&ek) {
                                        m.insert(ek.clone(), serde_yaml::Value::Mapping(Default::default()));
                                    }
                                    let Some(have) = m.get_mut(&ek).and_then(|x| x.as_mapping_mut()) else { return false };
                                    let mut changed = false;
                                    for (k, v) in extra {
                                        let (k, v) = (serde_yaml::Value::String(k.clone()), serde_yaml::to_value(v).unwrap_or_default());
                                        if have.get(&k) != Some(&v) {
                                            have.insert(k, v);
                                            changed = true;
                                        }
                                    }
                                    changed
                                };
                                if let Some(im) = item.as_mapping_mut() {
                                    changed |= set(im, "owner", &d.owner);
                                    changed |= set(im, "reviewer", &d.reviewer);
                                    changed |= set_extra(im, &d.extra);
                                }
                                for (s, sr) in &d.subs {
                                    let Some(im) = item.as_mapping_mut() else { continue };
                                    let ak = serde_yaml::Value::String("areas".into());
                                    if !im.contains_key(&ak) {
                                        im.insert(ak.clone(), serde_yaml::Value::Sequence(vec![]));
                                    }
                                    let Some(a) = im.get_mut(&ak).and_then(|a| a.as_sequence_mut()) else { continue };
                                    // a sub-area the space has takes the sheet's owner and reviewer; a new one is added
                                    let at = a.iter().position(|x| x.get("name").and_then(|n| n.as_str()) == Some(s.as_str()));
                                    let sm = at.and_then(|j| a.get_mut(j)).and_then(|x| x.as_mapping_mut());
                                    let found = sm.is_some();
                                    if let Some(sm) = sm {
                                        changed |= set(sm, "owner", &sr.owner);
                                        changed |= set(sm, "reviewer", &sr.reviewer);
                                        changed |= set_extra(sm, &sr.extra);
                                    }
                                    if !found {
                                        a.push(serde_yaml::to_value(sr.to_json(s)).unwrap_or_default());
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if changed {
                // in the manifest's own indent and list style (#63)
                Some(crate::patch::write_yaml(&text, &doc).map_err(|e| anyhow!("could not write ontology.yaml: {}", e))?)
            } else {
                None
            }
        }
    };
    if let Some(sp) = book.rows("space").first() {
        if existing.is_some() && (sp.has("name") || sp.has("description")) {
            cx.notes.dropped.push(format!("{}: the space sheet's name and description (the space already has its own)", sp.at));
        }
        if existing.is_some() && !sp.extra.is_empty() {
            cx.notes.dropped.push(format!("{}: the space sheet's `extra.` cells (the space already has its own `extra:`; change it in ontology.yaml)", sp.at));
        }
    }

    let mut files: Vec<(String, String)> = Vec::new();
    if let Some(m) = manifest {
        files.push(("ontology.yaml".to_string(), m));
    }
    files.extend(cx.files);
    if let Some(p) = people_text {
        files.push((crate::people::FILE.to_string(), p));
    }
    let mut counts: IndexMap<&'static str, usize> = IndexMap::new();
    counts.insert("entities", ents.len());
    counts.insert("fields", ents.values().map(|e| e.fields.len()).sum());
    counts.insert("links", ents.values().map(|e| e.links.len()).sum());
    counts.insert("guardrails", book.rows("guardrails").len());
    counts.insert("actions", action_docs.len());
    counts.insert("words", book.rows("words").len());
    counts.insert("metrics", metric_groups.len());
    counts.insert("functions", seen_fn.len());
    counts.insert("sources", sources.len());
    counts.insert("field_sets", sets.len());
    counts.insert("areas", domains.len() + domains.values().map(|d| d.subs.len()).sum::<usize>());
    counts.insert("teams", teams);
    Ok(Plan { files, counts, notes: cx.notes, unchanged: cx.unchanged })
}

// ===========================================================================
// Where an import lands
// ===========================================================================

/// Who made an import and why, and where a space's branches live.
pub struct Options {
    /// The author: "Vinay via CLI", or "person via CLI" (`trust::by_words`).
    pub by: String,
    /// One sentence for the person who reviews it.
    pub reason: String,
    /// The folder of spaces, when several share one repository (`--dir`); else the space itself.
    pub spaces_root: Option<PathBuf>,
    /// The words the summary and the history line use: "sheets", "a schema export".
    pub from: String,
}

/// What happened.
pub enum Landed {
    /// A new or empty folder: the files, every definition graded "proposed".
    Written { files: Vec<String>, graded: usize },
    /// A space with content: one proposal, on `imports/<id>` when its history is its own.
    Queued { id: String, branch: Option<String>, files: usize },
}

pub struct Done {
    pub dir: PathBuf,
    pub landed: Landed,
    pub counts: IndexMap<&'static str, usize>,
    pub notes: Notes,
    pub unchanged: usize,
    pub warnings: usize,
    pub stats: crate::ontology::Stats,
}

/// Files in a folder other than hidden ones (`.git`, `.lorefile`): a folder with none is empty.
fn has_content(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).any(|e| !e.file_name().to_string_lossy().starts_with('.'))).unwrap_or(false)
}

/// The error lines for diagnostics, with the line of the file they are about when it can be found.
pub fn error_lines(diags: &[&validate::Diag], files: &[(String, String)]) -> Vec<String> {
    diags
        .iter()
        .take(60)
        .map(|d| {
            let line = files.iter().find(|(p, _)| *p == d.file).and_then(|(_, t)| {
                let quoted: Vec<&str> = d.message.split('`').skip(1).step_by(2).filter(|q| !q.is_empty()).collect();
                quoted.iter().rev().find_map(|q| t.lines().position(|l| l.contains(q)).map(|i| i + 1))
            });
            match (line, d.file.is_empty()) {
                (Some(n), _) => format!("error {} {}:{}: {}", d.code, d.file, n, d.message),
                (None, false) => format!("error {} {}: {}", d.code, d.file, d.message),
                (None, true) => format!("error {}: {}", d.code, d.message),
            }
        })
        .collect()
}

/// Import a book into `into`: written directly into a new or empty folder, or queued as one
/// proposal on an `imports/<id>` branch onto a space that has content. Nothing is written unless
/// the result compiles.
pub fn import(book: &Book, into: &Path, opts: &Options) -> Result<Done> {
    if into.exists() && !into.is_dir() {
        bail!("{} is a file; --into takes a folder", into.display());
    }
    let content = into.exists() && has_content(into);
    let has_manifest = into.join("ontology.yaml").exists() || into.join("ontology.yml").exists();
    if content && !has_manifest {
        let holds_spaces = std::fs::read_dir(into)?.filter_map(|e| e.ok()).any(|e| e.path().is_dir() && e.path().join("ontology.yaml").exists());
        if holds_spaces {
            bail!("{} is a folder of spaces; import into one of them, or into a new folder inside it, e.g. --into {}", into.display(), into.join("imported").display());
        }
        bail!("{} has files but no ontology.yaml, so it is not a space; import into a new folder or into a space", into.display());
    }
    let space_name = into.file_name().map(|n| crate::spaces::slug(&n.to_string_lossy())).filter(|s| !s.is_empty()).unwrap_or_else(|| "imported".into());
    if !content {
        return write_new(book, into, opts, &space_name);
    }
    // a space with content: one proposal on its own branch, main untouched until a person accepts
    let raw = crate::loader::load(into)?;
    let ont = Ontology::from_raw(raw);
    let before = validate::validate(&ont);
    let plan = plan(book, Some(&ont), &space_name)?;
    if plan.files.is_empty() {
        let stats = ont.stats();
        return Ok(Done { dir: into.to_path_buf(), landed: Landed::Queued { id: String::new(), branch: None, files: 0 }, counts: plan.counts, notes: plan.notes, unchanged: plan.unchanged, warnings: before.warnings().len(), stats });
    }
    let summary = summary_line(&opts.from, &plan.counts);
    let q = crate::bundle::queue(&ont, &before, opts.spaces_root.as_deref().unwrap_or(into), &plan.files, &opts.reason, &opts.by, &summary, crate::bundle::IMPORT, true).map_err(|e| anyhow!(e))?;
    Ok(Done {
        dir: into.to_path_buf(),
        landed: Landed::Queued { id: q.proposal.id.clone(), branch: q.proposal.branch.clone(), files: q.files },
        counts: plan.counts,
        notes: plan.notes,
        unchanged: plan.unchanged,
        warnings: q.warnings,
        stats: q.stats,
    })
}

/// "Import from sheets: 126 entities · 1,148 links · 183 guardrails · 41 actions".
pub fn summary_line(from: &str, counts: &IndexMap<&'static str, usize>) -> String {
    let parts: Vec<String> = ["entities", "links", "guardrails", "actions", "metrics", "functions", "words", "sources", "field_sets"]
        .iter()
        .filter_map(|k| counts.get(k).filter(|n| **n > 0).map(|n| format!("{} {}", crate::ontology::grouped(*n), k.replace('_', " "))))
        .collect();
    if parts.is_empty() { format!("Import from {}", from) } else { format!("Import from {}: {}", from, parts.join(" · ")) }
}

fn write_new(book: &Book, into: &Path, opts: &Options, space_name: &str) -> Result<Done> {
    let mut plan = plan(book, None, space_name)?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let scratch = std::env::temp_dir().join(format!("lorefile-sheets-{}-{}", std::process::id(), nanos));
    let root = if into.exists() { into.to_path_buf() } else {
        std::fs::create_dir_all(&scratch)?;
        scratch.clone()
    };
    // compiled, and `ontology.yaml` given the format the space needs (the one helper every save uses)
    let first = crate::edit::compile_import(&root, &mut plan.files);
    let (ont, rep) = match first {
        Ok(x) => x,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(e);
        }
    };
    let errors: Vec<&validate::Diag> = rep.errors();
    if !errors.is_empty() {
        let _ = std::fs::remove_dir_all(&scratch);
        bail!("the imported space does not compile, so nothing was written:\n{}", error_lines(&errors, &plan.files).join("\n"));
    }
    // everything imported is graded "proposed": an import is somebody's draft until a person accepts it
    let mut book_t = crate::schema::TrustBook::default();
    let mut entries = Vec::new();
    let at = crate::trust::today();
    for k in crate::trust::Kind::ALL {
        for (name, v) in crate::trust::things(&ont, k) {
            entries.push(crate::trust::Entry::Set(k, name, crate::schema::TrustRecord { grade: crate::schema::Grade::Proposed, by: opts.by.clone(), at: at.clone(), of: crate::trust::fingerprint(&v), against: None, note: None, accepted_by: None, accepted_at: None }));
        }
    }
    let graded = entries.len();
    if graded > 0 {
        crate::trust::apply(&mut book_t, &entries);
        plan.files.push((crate::trust::FILE.to_string(), crate::trust::render(&book_t)));
    }
    let mut ont2 = ont;
    if graded > 0 {
        ont2.set_trust(Some(book_t.clone()));
    }
    let rep2 = validate::validate(&ont2);
    let _ = std::fs::remove_dir_all(&scratch);
    if !rep2.errors().is_empty() {
        bail!("the imported space does not compile with its grades, so nothing was written:\n{}", error_lines(&rep2.errors(), &plan.files).join("\n"));
    }
    for (rel, text) in &plan.files {
        let p = into.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&p, text).with_context(|| format!("writing {}", p.display()))?;
    }
    let _ = &opts.reason;
    Ok(Done {
        dir: into.to_path_buf(),
        landed: Landed::Written { files: plan.files.iter().map(|(p, _)| p.clone()).collect(), graded },
        counts: plan.counts,
        notes: plan.notes,
        unchanged: 0,
        warnings: rep2.warnings().len(),
        stats: ont2.stats(),
    })
}

// ===========================================================================
// --from-schema: a database's column list, as information_schema.columns exports it
// ===========================================================================

pub struct SchemaOptions {
    /// The source's name; else the file's name.
    pub connection: Option<String>,
    /// postgres, snowflake, bigquery, mysql …; else postgres, said as a guess.
    pub kind: Option<String>,
    /// The area every entity goes in, if any.
    pub area: Option<String>,
}

/// A database type as a field type, and whether that was a guess.
pub(crate) fn sql_type(t: &str) -> (&'static str, bool) {
    let t = t.trim().to_ascii_lowercase();
    let base = t.split(['(', ' ']).next().unwrap_or("");
    match base {
        "varchar" | "char" | "character" | "text" | "string" | "nvarchar" | "nchar" | "uuid" | "citext" | "bpchar" | "varchar2" | "clob" | "enum" => ("string", false),
        "int" | "integer" | "bigint" | "smallint" | "tinyint" | "int2" | "int4" | "int8" | "serial" | "bigserial" | "smallserial" | "mediumint" | "int64" => ("integer", false),
        "numeric" | "decimal" | "float" | "float4" | "float8" | "double" | "real" | "money" | "number" | "float64" | "bignumeric" => ("number", false),
        "bool" | "boolean" | "bit" => ("boolean", false),
        "date" => ("date", false),
        "timestamp" | "timestamptz" | "datetime" | "datetime2" | "smalldatetime" | "timestamp_ntz" | "timestamp_ltz" | "timestamp_tz" => ("datetime", false),
        "json" | "jsonb" | "variant" | "object" | "array" | "struct" | "record" | "super" => ("json", false),
        _ => ("string", true),
    }
}

/// `flight_legs` → `FlightLeg`, and whether the singular was a guess.
pub(crate) fn entity_name(table: &str) -> (String, bool) {
    let base = table.rsplit('.').next().unwrap_or(table).trim().trim_matches('"').trim_matches('`');
    let low = base.to_ascii_lowercase();
    let (stem, guessed) = if low.ends_with("ies") && low.len() > 4 {
        (format!("{}y", &base[..base.len() - 3]), true)
    } else if low.ends_with("sses") {
        (base[..base.len() - 2].to_string(), true)
    } else if low.ends_with('s') && !low.ends_with("ss") && !low.ends_with("us") && !low.ends_with("is") && low.len() > 3 {
        (base[..base.len() - 1].to_string(), true)
    } else {
        (base.to_string(), false)
    };
    let mut out = String::new();
    for w in stem.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let mut c = w.chars();
        if let Some(f) = c.next() {
            out.extend(f.to_uppercase());
            out.push_str(&c.as_str().to_lowercase());
        }
    }
    if out.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(true) {
        out = format!("T{}", out);
    }
    (out, guessed)
}

/// One line of a column list.
struct SchemaColumn {
    name: String,
    ty: String,
    key: bool,
    comment: String,
    line: usize,
}

/// The column list as sheets: one entity per table, bound to it; its columns as fields.
pub fn schema_book(path: &Path, opts: &SchemaOptions) -> Result<Book> {
    let bytes = read_capped(path, &mut 0)?;
    let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(bytes.as_slice());
    let headers: Vec<String> = rdr.headers().map_err(|e| anyhow!("{}: not readable as CSV: {}", path.display(), e))?.iter().map(norm).collect();
    let col = |names: &[&str]| headers.iter().position(|h| names.contains(&h.as_str()));
    let table_i = col(&["table", "table_name"]).ok_or_else(|| anyhow!("{} has no `table` (or table_name) column; export information_schema.columns as table, column, type, is_key, comment", path.display()))?;
    let column_i = col(&["column", "column_name"]).ok_or_else(|| anyhow!("{} has no `column` (or column_name) column", path.display()))?;
    let type_i = col(&["type", "data_type", "column_type"]);
    let key_i = col(&["is_key", "key", "is_primary_key", "primary_key", "column_key", "pk"]);
    let comment_i = col(&["comment", "column_comment", "description", "remarks"]);
    let schema_i = col(&["table_schema", "schema"]);
    let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut book = Book::default();
    let used: HashSet<usize> = [Some(table_i), Some(column_i), type_i, key_i, comment_i, schema_i].into_iter().flatten().collect();
    for (i, h) in headers.iter().enumerate() {
        if !used.contains(&i) && !matches!(h.as_str(), "table_catalog" | "ordinal_position" | "is_nullable" | "column_default" | "character_maximum_length" | "numeric_precision" | "numeric_scale") {
            book.notes.dropped.push(format!("{}: the column `{}` is not read", file, h));
        }
    }
    let connection = opts.connection.clone().filter(|c| !c.trim().is_empty()).unwrap_or_else(|| {
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "database".into());
        let s: String = snake(&stem).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        let s = s.trim_matches('_').to_string();
        if s.is_empty() { "database".into() } else { s }
    });
    let kind = match &opts.kind {
        Some(k) if !k.trim().is_empty() => k.trim().to_ascii_lowercase(),
        _ => {
            book.notes.guessed.push(format!("the source {} is taken to be postgres; say --kind snowflake (or bigquery, mysql …) when it is not", connection));
            "postgres".into()
        }
    };
    let mut tables: IndexMap<String, Vec<SchemaColumn>> = IndexMap::new();
    for (n, rec) in rdr.records().enumerate() {
        let rec = rec.map_err(|e| anyhow!("{}: not readable as CSV: {}", file, e))?;
        let get = |i: Option<usize>| i.and_then(|i| rec.get(i)).unwrap_or("").trim().to_string();
        let table = get(Some(table_i));
        let column = get(Some(column_i));
        if table.is_empty() || column.is_empty() {
            continue;
        }
        let schema = get(schema_i);
        let full = if schema.is_empty() || table.contains('.') { table } else { format!("{}.{}", schema, table) };
        let k = get(key_i);
        let is_key = truthy(&k) || k.eq_ignore_ascii_case("pri") || k.eq_ignore_ascii_case("primary");
        tables.entry(full).or_default().push(SchemaColumn { name: column, ty: get(type_i), key: is_key, comment: get(comment_i), line: n + 2 });
    }
    if tables.is_empty() {
        bail!("{} lists no columns", path.display());
    }
    book.push("sources", Row {
        at: format!("{}:1", file),
        folder: None,
        cells: [("connection", connection.clone()), ("kind", kind), ("description", format!("The database whose column list was read from {}. Lorefile never connects to it; agents query it with their own access.", file))].into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ..Default::default()
    });
    let mut names: HashMap<String, String> = HashMap::new();
    for (table, cols) in &tables {
        let (mut name, guessed) = entity_name(table);
        if let Some(other) = names.get(&name) {
            let alt = entity_name(&table.replace('.', "_")).0;
            book.notes.guessed.push(format!("{} and {} both read as {}; {} is {}", other, table, name, table, alt));
            name = alt;
        }
        names.insert(name.clone(), table.clone());
        if guessed {
            book.notes.guessed.push(format!("the table {} is the entity {}", table, name));
        }
        let keys: Vec<&String> = cols.iter().filter(|c| c.key).map(|c| &c.name).collect();
        let key = keys.first().map(|k| k.to_string()).unwrap_or_default();
        if keys.len() > 1 {
            book.notes.person.push(format!("{} has a key of {} columns ({}); its key is {} for now", table, keys.len(), keys.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "), key));
        } else if keys.is_empty() {
            book.notes.person.push(format!("{} has no key column in the list; say which column names one row", table));
        }
        let mut cells: HashMap<String, String> = HashMap::new();
        cells.insert("name".into(), name.clone());
        cells.insert("description".into(), format!("One row of {}.", table));
        cells.insert("source".into(), connection.clone());
        cells.insert("table".into(), table.clone());
        if !key.is_empty() {
            cells.insert("key".into(), key.clone());
        }
        if let Some(a) = &opts.area {
            cells.insert("area".into(), a.clone());
        }
        book.push("entities", Row { at: format!("{}:{}", file, cols[0].line), folder: None, cells, ..Default::default() });
        book.notes.person.push(format!("{} says only \"One row of {}.\": describe what one row is", name, table));
        for SchemaColumn { name: column, ty, key: is_key, comment, line } in cols {
            let (t, guess) = sql_type(ty);
            if guess && !ty.is_empty() {
                book.notes.guessed.push(format!("{}.{}: the type `{}` read as text", table, column, ty));
            }
            let field: String = column.chars().map(|c| if c.is_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '_' }).collect();
            let mut cells: HashMap<String, String> = HashMap::new();
            cells.insert("entity".into(), name.clone());
            cells.insert("field".into(), field.clone());
            cells.insert("type".into(), t.to_string());
            if !comment.is_empty() {
                cells.insert("description".into(), comment.clone());
            }
            if *is_key && *column == key {
                cells.insert("key".into(), "true".into());
            }
            if field != *column {
                cells.insert("column".into(), column.clone());
                book.notes.guessed.push(format!("{}.{} is the field {}", table, column, field));
            }
            book.push("fields", Row { at: format!("{}:{}", file, line), folder: None, cells, ..Default::default() });
        }
    }
    Ok(book)
}

// ===========================================================================
// --template sheets: every sheet the importer reads, one example row each
// ===========================================================================

/// The example row of each sheet: together they make a small space that imports cleanly.
fn example(sheet: &str) -> &'static [(&'static str, &'static str)] {
    match sheet {
        "space" => &[("name", "my-space"), ("version", "0.1.0"), ("description", "What this space is about, in one or two sentences.")],
        "areas" => &[("area", "Operations"), ("sub_area", "Gates"), ("description", "Where passengers board."), ("owner", "Gate operations lead"), ("reviewer", "Terminal duty manager")],
        "sources" => &[("connection", "ops_db"), ("kind", "postgres"), ("description", "The operations database. Agents query it with their own access; no password goes here."), ("database", "ops"), ("schema", "public"), ("auth", "env"), ("owner", "Gate operations lead"), ("authority", "system_of_record"), ("sensitivity", "internal"), ("retention", "2 years")],
        "field_sets" => &[("set", "audit"), ("field", "recorded_at"), ("type", "datetime"), ("description", "When the record was written")],
        "entities" => &[("name", "Gate"), ("area", "Operations / Gates"), ("description", "A door from the terminal to an aircraft: one row per gate."), ("owner", "Gate operations lead"), ("source", "ops_db"), ("table", "gates"), ("key", "gate_code"), ("includes", "audit")],
        "fields" => &[("entity", "Gate"), ("field", "gate_code"), ("type", "string"), ("description", "The gate's code, e.g. A12"), ("key", "true")],
        "links" => &[("from", "Gate"), ("name", "next_to"), ("to", "Gate"), ("cardinality", "many-to-many"), ("description", "Gates that share a waiting area")],
        "instances" => &[("entity", "Gate"), ("row", "1"), ("field", "gate_code"), ("value", "A12")],
        "guardrails" => &[("id", "OPS-001"), ("applies_to", "Gate"), ("name", "A gate has its code"), ("rule", "filled(gate_code)"), ("severity", "block"), ("rationale", "Boarding passes print the code: without it, nobody finds the gate."), ("owner", "Gate operations lead"), ("tags", "safety")],
        "actions" => &[("name", "close_gate"), ("description", "Close a gate for boarding."), ("inputs", "gate: Gate"), ("checks", "OPS-001"), ("approvals", "Duty manager"), ("side_effects", "Updates the departure screens.")],
        "words" => &[("term", "door"), ("means", "Gate"), ("description", "What ramp staff call a gate.")],
        "metrics" => &[("name", "gates_open"), ("description", "Gates open for boarding, per day."), ("connection", "ops_db"), ("table_or_tool", "gates"), ("filter", "status = 'open'"), ("measure", "count distinct gate_code"), ("grain", "day"), ("basis", "transactional"), ("owner", "Gate operations lead")],
        "functions" => &[("name", "page_gate_agent"), ("description", "Ask the gate agent to call a passenger."), ("inputs", "gate: Gate, message: string"), ("outputs", "done: boolean"), ("runs", "manual"), ("owner", "Gate operations lead")],
        _ => &[],
    }
}

/// The template's files: `<sheet>.csv` each, a header row and one example row.
pub fn template() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (sheet, cols) in SHEETS {
        let ex = example(sheet);
        let mut w = csv::WriterBuilder::new().from_writer(Vec::new());
        let _ = w.write_record(cols.iter());
        let row: Vec<&str> = cols.iter().map(|c| ex.iter().find(|(k, _)| k == c).map(|(_, v)| *v).unwrap_or("")).collect();
        let _ = w.write_record(row);
        let bytes = w.into_inner().unwrap_or_default();
        out.push((format!("{}.csv", sheet), String::from_utf8(bytes).unwrap_or_default()));
    }
    out
}

/// Write the template into a folder (never over a file that is there).
pub fn write_template(dir: &Path) -> Result<Vec<PathBuf>> {
    let files = template();
    for (f, _) in &files {
        if dir.join(f).exists() {
            bail!("{} already exists; the template never writes over a sheet. Pick an empty folder with --into", dir.join(f).display());
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut out = Vec::new();
    for (f, text) in files {
        let p = dir.join(&f);
        std::fs::write(&p, text).with_context(|| format!("writing {}", p.display()))?;
        out.push(p);
    }
    Ok(out)
}

// ===========================================================================
// The way back, for the round trip: a compiled space as the sheets it would be typed as
// ===========================================================================

#[cfg(test)]
#[path = "../tests/support/synth.rs"]
mod synth;

/// A compiled space written out as sheets (test helper for the round trip: export, import, the
/// same space). Says what the sheets can't carry in `lost`.
#[cfg(test)]
pub fn export(ont: &Ontology, lost: &mut Vec<String>) -> Vec<(String, String)> {
    use crate::schema::Include;
    fn y2j(v: &serde_yaml::Value) -> Json {
        serde_json::to_value(v).unwrap_or(Json::Null)
    }
    // a value as a cell that reads back the same
    fn cell(v: &Json) -> String {
        match v {
            Json::String(s) => {
                let back = typed(s, false);
                if back == Json::String(s.clone()) && !s.contains(',') && !s.starts_with('"') { s.clone() } else { serde_json::to_string(s).unwrap_or_default() }
            }
            Json::Null => String::new(),
            other => flow(other),
        }
    }
    fn kv(m: &IndexMap<String, serde_yaml::Value>, sep: &str) -> String {
        m.iter().map(|(k, v)| format!("{}{}{}", k, sep, cell(&y2j(v)))).collect::<Vec<_>>().join(", ")
    }
    // each sheet's rows: the cells of its columns, and the row's `extra:` as (key, cell)
    type Cells = (HashMap<&'static str, String>, Vec<(String, String)>);
    let mut rows: IndexMap<&str, Vec<Cells>> = IndexMap::new();
    let none: IndexMap<String, serde_yaml::Value> = IndexMap::new();
    // an `extra:` value with no cell (empty) or a key no column can name is said below, in `lost`
    let mut put = |sheet: &'static str, cells: Vec<(&'static str, String)>, extra: &IndexMap<String, serde_yaml::Value>| {
        let x = extra.iter().filter(|(k, _)| plain_key(k)).map(|(k, v)| (k.clone(), cell(&y2j(v)))).filter(|(_, v)| !v.is_empty()).collect();
        rows.entry(sheet).or_default().push((cells.into_iter().filter(|(_, v)| !v.is_empty()).collect(), x));
    };
    let m = &ont.manifest;
    put("space", vec![("name", m.name.clone()), ("version", m.version.clone()), ("description", m.description.clone()), ("namespace", m.namespace.clone().unwrap_or_default())], &m.extra);
    if !m.prefixes.is_empty() {
        lost.push("prefixes".into());
    }
    for d in &m.domains {
        put("areas", vec![("area", d.name.clone()), ("description", d.description.clone()), ("owner", d.owner.clone().unwrap_or_default()), ("reviewer", d.reviewer.clone().unwrap_or_default()), ("color", d.color.clone().unwrap_or_default())], &d.extra);
        for s in &d.areas {
            put("areas", vec![("area", d.name.clone()), ("sub_area", s.name.clone()), ("description", s.description.clone()), ("owner", s.owner.clone().unwrap_or_default()), ("reviewer", s.reviewer.clone().unwrap_or_default())], &s.extra);
        }
    }
    for s in ont.sources.values() {
        let mut c = vec![("connection", s.connection.clone()), ("kind", s.kind.clone()), ("description", s.description.clone()), ("server", crate::sources::masked(&s.server).unwrap_or_default()), ("path", crate::sources::masked(&s.path).unwrap_or_default())];
        for (k, v) in [("owner", &s.owner), ("authority", &s.authority), ("sensitivity", &s.sensitivity), ("retention", &s.retention)] {
            c.push((k, v.clone().unwrap_or_default()));
        }
        for (k, v) in &s.config {
            // a setting that could be a secret is never written out (screen-gaps batch 3)
            if crate::sources::could_be_secret(k, v).is_some() {
                lost.push(format!("source {} setting {} (it could be a secret)", s.connection, k));
                continue;
            }
            let v = match v { serde_yaml::Value::String(x) => x.clone(), other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string() };
            match SOURCE_SETTINGS.iter().chain(["tool"].iter()).find(|x| **x == k.as_str()) {
                Some(col) => c.push((col, v)),
                None => lost.push(format!("source {} setting {}", s.connection, k)),
            }
        }
        put("sources", c, &s.extra);
    }
    for fs in ont.field_sets.values() {
        if !fs.description.is_empty() || !fs.extra.is_empty() {
            put("field_sets", vec![("set", fs.name.clone()), ("description", fs.description.clone())], &fs.extra);
        }
        for (f, p) in &fs.properties {
            let p = p.normalize();
            put("field_sets", vec![("set", fs.name.clone()), ("field", f.clone()), ("type", p.kind.clone()), ("description", p.description.clone()), ("unit", p.unit.clone().unwrap_or_default()), ("values", p.values.iter().map(|v| cell(&y2j(v))).collect::<Vec<_>>().join(", "))], &p.extra);
        }
    }
    for t in ont.types.values() {
        let area = if t.domain_follows { String::new() } else { ont.domain_of(&t.name).unwrap_or_default() };
        let src = t.source.as_ref();
        let includes: Vec<String> = t.includes.iter().map(|i| match i { Include::Set(s) => s.clone(), Include::Prefixed(p) => format!("{}({})", p.set, p.prefix) }).collect();
        let where_ = t.where_.as_ref().map(|w| w.iter().map(|(k, v)| format!("{}: {}", k, match v { crate::schema::OneOrMany::One(x) => cell(&y2j(x)), crate::schema::OneOrMany::Many(xs) => flow(&Json::Array(xs.iter().map(y2j).collect())) })).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        put("entities", vec![
            ("name", t.name.clone()), ("area", area), ("kind_of", t.extends_name().unwrap_or_default()), ("where", where_), ("description", t.description.clone()), ("owner", t.owner.clone()),
            ("source", src.map(|s| s.connection.clone()).unwrap_or_default()), ("table", src.map(|s| s.table.clone()).unwrap_or_default()), ("tool", src.map(|s| s.tool.clone()).unwrap_or_default()),
            ("key", src.map(|s| s.key.clone()).unwrap_or_default()), ("params", src.map(|s| kv(&s.params, "=")).unwrap_or_default()),
            ("sample", t.sample.as_ref().map(|s| s.connection.clone()).unwrap_or_default()), ("sample_table", t.sample.as_ref().map(|s| s.table.clone()).unwrap_or_default()),
            ("includes", includes.join(", ")), ("tags", t.tags.join(", ")), ("iri", t.iri.clone().unwrap_or_default()),
        ], &t.extra);
        for (f, p) in t.own_properties() {
            let p = p.normalize();
            let column = src.and_then(|s| s.columns.get(f)).cloned().unwrap_or_default();
            put("fields", vec![("entity", t.name.clone()), ("field", f.clone()), ("type", p.kind.clone()), ("description", p.description.clone()), ("values", p.values.iter().map(|v| cell(&y2j(v))).collect::<Vec<_>>().join(", ")), ("unit", p.unit.clone().unwrap_or_default()), ("key", if p.key { "true".into() } else { String::new() }), ("required", if p.required { "true".into() } else { String::new() }), ("column", column), ("iri", p.iri.clone().unwrap_or_default())], &p.extra);
        }
        if let Some(s) = src {
            for c in s.columns.keys() {
                if !t.own_properties().any(|(f, _)| f == c) {
                    lost.push(format!("{}'s column for {} (not one of its own fields)", t.name, c));
                }
            }
        }
        for (i, inst) in t.instances.iter().enumerate() {
            for (k, v) in inst {
                put("instances", vec![("entity", t.name.clone()), ("row", (i + 1).to_string()), ("field", k.clone()), ("value", cell(&y2j(v)))], &none);
            }
        }
    }
    for r in &ont.relationships {
        let s = r.source.as_ref();
        if s.map(|s| !s.columns.is_empty()).unwrap_or(false) {
            lost.push(format!("the columns of the link {}", r.qualified()));
        }
        put("links", vec![("from", r.from.clone()), ("name", r.name.clone()), ("to", r.to.clone()), ("cardinality", r.cardinality.clone()), ("description", r.description.clone()), ("source", s.map(|s| s.connection.clone()).unwrap_or_default()), ("table", s.map(|s| s.table.clone()).unwrap_or_default()), ("from_key", s.map(|s| s.from_key.clone()).unwrap_or_default()), ("to_key", s.map(|s| s.to_key.clone()).unwrap_or_default()), ("iri", r.iri.clone().unwrap_or_default()), ("via", r.via.clone().unwrap_or_default()), ("resolved", r.resolved.clone().unwrap_or_default())], &r.extra);
        for (f, p) in &r.properties {
            put("fields", vec![("entity", r.qualified()), ("field", f.clone()), ("type", p.kind.clone()), ("description", p.description.clone()), ("values", p.values.iter().map(|v| cell(&y2j(v))).collect::<Vec<_>>().join(", ")), ("unit", p.unit.clone().unwrap_or_default()), ("required", if p.required { "true".into() } else { String::new() }), ("iri", p.iri.clone().unwrap_or_default())], &p.extra);
        }
    }
    for c in ont.constraints.values() {
        put("guardrails", vec![("id", c.id.clone()), ("applies_to", c.applies_to.clone()), ("name", c.name.clone()), ("rule", c.rule.clone()), ("severity", c.severity.to_string()), ("rationale", c.rationale.clone()), ("owner", c.owner.clone()), ("tags", c.tags.join(", ")), ("description", c.description.clone()), ("sql", c.sql.clone().unwrap_or_default()), ("iri", c.iri.clone().unwrap_or_default())], &c.extra);
    }
    for a in ont.actions.values() {
        let effects: Vec<String> = a.effects.iter().filter_map(|e| match (&e.create, &e.remove) { (Some(c), _) => Some(format!("create {} {} -> {}", c.relationship, c.from, c.to)), (_, Some(r)) => Some(format!("remove {} {} -> {}", r.relationship, r.from, r.to)), _ => None }).collect();
        put("actions", vec![("name", a.name.clone()), ("description", a.description.clone()), ("inputs", a.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ")), ("checks", a.checks.join(", ")), ("skips", a.skips.iter().map(|k| if k.reason.contains(';') { format!("{}: \"{}\"", k.id, k.reason.replace('"', "'")) } else { format!("{}: {}", k.id, k.reason) }).collect::<Vec<_>>().join("; ")), ("approvals", approvals_text(&a.approvals)), ("side_effects", a.side_effects.clone()), ("effects", effects.join("; ")), ("tags", a.tags.join(", ")), ("iri", a.iri.clone().unwrap_or_default())], &a.extra);
    }
    for g in &ont.glossary {
        put("words", vec![("term", g.term.clone()), ("means", g.means.clone()), ("description", g.description.clone()), ("iri", g.iri.clone().unwrap_or_default())], &g.extra);
    }
    let src_cells = |s: &crate::schema::MetricSource| -> Vec<(&'static str, String)> {
        vec![("connection", s.connection.clone()), ("table_or_tool", if s.tool.is_empty() { s.table.clone() } else { s.tool.clone() }), ("filter", s.filter.clone()), ("measure", s.measure.clone()), ("params", kv(&s.params, "="))]
    };
    for m in ont.metrics.values() {
        let mut c = vec![("name", m.name.clone()), ("description", m.description.clone()), ("grain", m.grain.words()), ("basis", m.basis.map(|b| b.word().to_string()).unwrap_or_default()), ("owner", m.owner.clone()), ("caveats", m.caveats.clone()), ("sql", m.sql.clone().unwrap_or_default()), ("tags", m.tags.join(", "))];
        if let Some(s) = &m.source {
            c.extend(src_cells(s));
        }
        put("metrics", c, &m.extra);
        for v in &m.variants {
            let mut c = vec![("name", m.name.clone()), ("when", v.when.clone()), ("description", v.description.clone()), ("basis", v.basis.map(|b| b.word().to_string()).unwrap_or_default())];
            c.extend(src_cells(&v.source));
            put("metrics", c, &v.extra);
        }
    }
    for f in ont.functions.values() {
        let runs = f.runs.as_ref().map(|r| match r.kind.as_str() { "mcp" => format!("mcp {} {}", r.server, r.tool), "http" => format!("http {}{}", r.url, if r.method.is_empty() { String::new() } else { format!(" {}", r.method) }), other => other.to_string() }).unwrap_or_default();
        let args = f.runs.as_ref().map(|r| kv(&r.args, "=")).unwrap_or_default();
        let wb = f.writes_back_all().iter().map(|w| [w.entity.as_str(), w.connection.as_str(), w.table.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("; ");
        put("functions", vec![("name", f.name.clone()), ("description", f.description.clone()), ("inputs", f.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ")), ("outputs", f.outputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ")), ("runs", runs), ("args", args), ("writes_back", wb), ("owner", f.owner.clone()), ("caveats", f.caveats.clone()), ("may_be_called_by", f.may_be_called_by.join(", ")), ("tags", f.tags.join(", "))], &f.extra);
    }
    // the sheets carry no decisions (nor, then, their `extra:`)
    for o in crate::extra::every_extra(ont).iter().filter(|o| o.kind != "decision") {
        for (k, v) in o.extra {
            if !plain_key(k) {
                lost.push(format!("{}'s extra.{} (no column can name that key)", o.words(), k));
            } else if cell(&y2j(v)).is_empty() {
                lost.push(format!("{}'s extra.{} (an empty value has no cell)", o.words(), k));
            }
        }
    }
    let mut out = Vec::new();
    for (sheet, cols) in SHEETS {
        let list = rows.get(sheet).map(|v| v.as_slice()).unwrap_or(&[]);
        // one `extra.<key>` column per key in use on the sheet, in the order first met
        let mut keys: Vec<&str> = Vec::new();
        for (k, _) in list.iter().flat_map(|(_, x)| x) {
            if !keys.contains(&k.as_str()) {
                keys.push(k);
            }
        }
        let mut w = csv::WriterBuilder::new().from_writer(Vec::new());
        let _ = w.write_record(cols.iter().map(|c| c.to_string()).chain(keys.iter().map(|k| format!("extra.{}", k))));
        for (r, x) in list {
            let extra = keys.iter().map(|k| x.iter().find(|(xk, _)| xk == k).map(|(_, v)| v.clone()).unwrap_or_default());
            let _ = w.write_record(cols.iter().map(|c| r.get(c).cloned().unwrap_or_default()).chain(extra));
        }
        out.push((format!("{}.csv", sheet), String::from_utf8(w.into_inner().unwrap_or_default()).unwrap_or_default()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_approvals_cell_is_one_entry_per_line_and_reads_back() {
        let cell = "amount < 50 => nobody\namount <= 500 => Store manager\n[Owner, Finance]\n";
        let j = approvals_cell(cell);
        assert_eq!(j, json!([{ "when": "amount < 50", "by": "nobody" }, { "when": "amount <= 500", "by": "Store manager" }, { "by": ["Owner", "Finance"] }]));
        let list: Vec<crate::schema::Approval> = serde_json::from_value(j).unwrap();
        assert_eq!(approvals_text(&list), cell.trim_end());
        // the one-line cell of 0.3.x is one `by`, kept whole; blank lines are skipped
        assert_eq!(approvals_cell("Support Lead above $500\n\n"), json!([{ "by": "Support Lead above $500" }]));
    }

    /// One temp folder per test: the process id and a counter, so parallel tests never share one.
    fn scratch(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-sheets-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn write_sheets(dir: &Path, sheets: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        for (f, t) in sheets {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
    }

    fn opts() -> Options {
        Options { by: "Priya via CLI".into(), reason: "test".into(), spaces_root: None, from: "sheets".into() }
    }

    fn load(dir: &Path) -> (Ontology, validate::Report) {
        crate::load_ontology(dir).unwrap()
    }

    /// Sorts every list of objects, takes out what only says where a thing is written or who
    /// stands behind it: two spaces that mean the same compare equal.
    fn canon(v: &mut Json) {
        match v {
            Json::Object(m) => {
                for k in ["file", "owner_kind", "owner_is", "trust", "graded", "domain_follows"] {
                    m.remove(k);
                }
                for (_, x) in m.iter_mut() {
                    canon(x);
                }
            }
            // a cell is read trimmed: a folded YAML text's last line break is not kept
            Json::String(t) if t.ends_with('\n') || t.ends_with(' ') => *t = t.trim_end().to_string(),
            Json::Array(a) => {
                for x in a.iter_mut() {
                    canon(x);
                }
                // the order of a list follows the order of the files: not a difference in meaning
                a.sort_by_key(|x| x.to_string());
            }
            _ => {}
        }
    }

    /// Every entity as `describe` answers it, every other thing as compiled (and a sample of them
    /// as `describe` answers too), each in a form where file order and file names don't show.
    fn described(ont: &Ontology) -> Vec<(String, Json)> {
        let mut out: Vec<(String, Json)> = Vec::new();
        let mut d = |key: String, mut j: Json| {
            canon(&mut j);
            out.push((key, j));
        };
        for n in ont.types.keys() {
            d(format!("entity {}", n), ont.describe(n).unwrap_or(Json::Null));
        }
        let v = |x: Json| x;
        for c in ont.constraints.values() {
            d(format!("guardrail {}", c.id), v(serde_json::to_value(c).unwrap()));
        }
        for a in ont.actions.values() {
            d(format!("action {}", a.name), v(serde_json::to_value(a).unwrap()));
        }
        for m in ont.metrics.values() {
            d(format!("metric {}", m.name), v(serde_json::to_value(m).unwrap()));
        }
        for f in ont.functions.values() {
            d(format!("function {}", f.name), v(serde_json::to_value(f).unwrap()));
        }
        for s in ont.sources.values() {
            d(format!("source {}", s.connection), v(serde_json::to_value(s).unwrap()));
        }
        for f in ont.field_sets.values() {
            d(format!("field set {}", f.name), v(serde_json::to_value(f).unwrap()));
        }
        for r in &ont.relationships {
            d(format!("link {}", r.qualified()), v(serde_json::to_value(r).unwrap()));
        }
        // and `describe`'s answers for a sample of every other kind (all of them in a small space)
        let mut names: Vec<String> = Vec::new();
        names.extend(ont.constraints.keys().cloned());
        names.extend(ont.actions.keys().cloned());
        names.extend(ont.metrics.keys().cloned());
        names.extend(ont.functions.keys().cloned());
        names.extend(ont.sources.keys().cloned());
        names.extend(ont.field_sets.keys().cloned());
        names.extend(ont.relationships.iter().map(|r| r.name.clone()));
        names.sort();
        names.dedup();
        let step = (names.len() / 300).max(1);
        for n in names.into_iter().step_by(step) {
            d(format!("describe {}", n), ont.describe(&n).unwrap_or(Json::Null));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The diagnostics as (code, message), file left out: the same problems in the same words. W157
    /// (an older format, read in memory) is left out too: a round trip writes the space as format 5.
    fn problems(rep: &validate::Report) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = rep.diags.iter().filter(|d| d.code != "W157").map(|d| (d.code.to_string(), d.message.clone())).collect();
        v.sort();
        v
    }

    fn assert_same(a: &Ontology, ra: &validate::Report, b: &Ontology, rb: &validate::Report, label: &str) {
        let (sa, sb) = (a.stats(), b.stats());
        assert_eq!((sa.types, sa.relationships, sa.constraints, sa.actions, sa.sources, sa.glossary_terms, sa.metrics, sa.functions), (sb.types, sb.relationships, sb.constraints, sb.actions, sb.sources, sb.glossary_terms, sb.metrics, sb.functions), "{}: the counts", label);
        let (da, db) = (described(a), described(b));
        assert_eq!(da.len(), db.len(), "{}", label);
        for ((na, ja), (nb, jb)) in da.iter().zip(db.iter()) {
            assert_eq!(na, nb, "{}", label);
            assert_eq!(ja, jb, "{}: describe {} differs", label, na);
        }
        let mut glossary_a: Vec<String> = a.glossary.iter().map(|g| serde_json::to_string(g).unwrap()).collect();
        let mut glossary_b: Vec<String> = b.glossary.iter().map(|g| serde_json::to_string(g).unwrap()).collect();
        glossary_a.sort();
        glossary_b.sort();
        assert_eq!(glossary_a, glossary_b, "{}: the words", label);
        // each area with its words, owner and reviewer, and its sub-areas with theirs
        type Areas = Vec<(String, String, String, Vec<(String, String, String)>)>;
        let st = |o: &Option<String>, r: &Option<String>| format!("{:?} {:?}", o, r);
        let areas = |o: &Ontology| -> Areas { o.manifest.domains.iter().map(|d| (d.name.clone(), d.description.clone(), st(&d.owner, &d.reviewer), d.areas.iter().map(|s| (s.name.clone(), s.description.clone(), st(&s.owner, &s.reviewer))).collect())).collect() };
        assert_eq!(areas(a), areas(b), "{}: the areas", label);
        // every `extra:`, by owner (the space's and the areas' too); the order of its keys aside
        let extras = |o: &Ontology| -> Vec<(String, Json)> {
            let mut v: Vec<(String, Json)> = crate::extra::every_extra(o).iter().map(|x| (x.words(), serde_json::to_value(x.extra).unwrap_or(Json::Null))).collect();
            v.sort_by(|p, q| p.0.cmp(&q.0));
            v
        };
        assert_eq!(extras(a), extras(b), "{}: every extra:", label);
        assert_eq!((a.manifest.name.as_str(), a.manifest.description.trim_end()), (b.manifest.name.as_str(), b.manifest.description.trim_end()), "{}", label);
        assert_eq!(ra.ok(), rb.ok(), "{}", label);
        assert_eq!(problems(ra), problems(rb), "{}: validate's diagnostics", label);
    }

    /// Export a space to sheets, import them into a new folder, and compare the two compiled.
    fn round_trip(from: &Path, tag: &str, data: bool) -> Vec<String> {
        let (a, ra) = load(from);
        let mut lost = Vec::new();
        let sheets = export(&a, &mut lost);
        let sdir = scratch(&format!("{}-sheets", tag));
        let refs: Vec<(&str, &str)> = sheets.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
        write_sheets(&sdir, &refs);
        let into = scratch(&format!("{}-space", tag));
        let book = read(&sdir).unwrap();
        let done = import(&book, &into, &opts()).unwrap();
        assert!(matches!(done.landed, Landed::Written { .. }));
        if data {
            let src = from.join("data");
            if src.is_dir() {
                synth::copy_dir(&src, &into.join("data"));
            }
        }
        // the grades say "proposed by Priya"; the original had none: the same space otherwise
        let _ = std::fs::remove_file(into.join(crate::trust::FILE));
        let (b, rb) = load(&into);
        let layout = validate::layout(&b);
        assert!(layout.is_empty(), "{}: validate --layout is quiet on an import: {:?}", tag, layout.iter().take(5).map(|d| &d.message).collect::<Vec<_>>());
        assert_same(&a, &ra, &b, &rb, tag);
        let _ = std::fs::remove_dir_all(&sdir);
        let _ = std::fs::remove_dir_all(&into);
        lost
    }

    #[test]
    fn the_template_imports_into_a_valid_space_with_every_sheet() {
        let dir = scratch("template");
        let files = write_template(&dir).unwrap();
        assert_eq!(files.len(), SHEETS.len(), "one file per sheet the importer reads");
        assert!(write_template(&dir).is_err(), "never over a sheet that is there");
        let into = scratch("template-space");
        let done = import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        assert!(done.notes.dropped.is_empty(), "every template column is read: {:?}", done.notes.dropped);
        for (k, n) in &done.counts {
            if *k != "teams" {
                assert!(*n >= 1, "the template's {} imported", k);
            }
        }
        assert_eq!(ont.format, crate::schema::FORMAT, "a new space says format 5");
        assert_eq!(ont.domain_of("Gate").as_deref(), Some("Operations / Gates"));
        assert!(into.join("types/operations/gates/gate.yaml").is_file());
        assert!(into.join("fields/audit.yaml").is_file());
        assert_eq!(ont.graded.get(crate::trust::Kind::Guardrail, "OPS-001").grade, Some(crate::schema::Grade::Proposed), "everything imported is proposed");
        assert_eq!(ont.graded.get(crate::trust::Kind::Binding, "Gate").record.map(|r| r.by), Some("Priya via CLI".into()));
        let people = ont.people.clone().unwrap();
        assert_eq!(people.people.iter().map(|p| (p.name.as_str(), p.team)).collect::<Vec<_>>(), vec![("Gate operations lead", Some(true)), ("Terminal duty manager", Some(true))], "owners are teams, once (the area's reviewer too)");
        let ops = ont.manifest.domains.iter().find(|d| d.name == "Operations").unwrap();
        assert_eq!((ops.areas[0].owner.as_deref(), ops.areas[0].reviewer.as_deref()), (Some("Gate operations lead"), Some("Terminal duty manager")), "the sub-area's owner and reviewer");
        assert!(validate::layout(&ont).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn text_is_written_yaml_safe_and_names_are_slugged_or_refused() {
        let dir = scratch("safe");
        write_sheets(&dir, &[
            ("entities.csv", "name,area,description,owner\nBag,Baggage / Bags,\"Same reason: a colon, a # and \"\"quotes\"\": all fine\",yes\n"),
            ("fields.csv", "entity,field,type,description,values,key\nBag,bag_id,string,\"id: the key\",,true\nBag,status,enum,\"one of: these\",\"open, closed, \"\"on, hold\"\"\",\n"),
            ("guardrails.csv", "applies_to,name,rule,severity,rationale\nBag,A bag is open or closed,\"status in [\"\"open\"\", \"\"closed\"\"]\",warn,\"Why: because. Also - this: and that #1\"\n"),
        ]);
        let into = scratch("safe-space");
        let done = import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        let bag = ont.type_("Bag").unwrap();
        assert_eq!(bag.description, "Same reason: a colon, a # and \"quotes\": all fine");
        assert_eq!(bag.owner, "yes", "a word YAML would read as true stays text");
        let status = bag.properties["status"].normalize();
        assert_eq!(status.values.len(), 3, "a quoted value keeps its comma: {:?}", status.values);
        let g = ont.constraints.values().next().unwrap();
        assert_eq!(g.rationale, "Why: because. Also - this: and that #1");
        assert!(g.id.starts_with("BAG-"), "an id from the area: {}", g.id);
        assert!(done.notes.guessed.iter().any(|n| n.contains("had no id")), "{:?}", done.notes.guessed);
        let _ = std::fs::remove_dir_all(&into);

        for bad in ["../evil", "a/b", ".hidden", "x\\y"] {
            let d2 = scratch("bad");
            write_sheets(&d2, &[("entities.csv", &format!("name,description\n{},x\n", bad))]);
            let e = import(&read(&d2).unwrap(), &scratch("bad-space"), &opts()).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains("can't be a file name") && e.contains("nothing was written"), "{}: {}", bad, e);
            let _ = std::fs::remove_dir_all(&d2);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_columns_are_reported_and_missing_ones_and_empty_sheets_are_fine() {
        let dir = scratch("columns");
        write_sheets(&dir, &[
            ("entities.csv", "Name,Description,Colour of the sky\nGate,A gate,blue\n"),
            ("links.csv", "from,name,to\n"),
            ("words.csv", ""),
            ("notes.csv", "a,b\n1,2\n"),
        ]);
        let book = read(&dir).unwrap();
        assert!(book.notes.dropped.iter().any(|n| n.contains("Colour of the sky")), "{:?}", book.notes.dropped);
        assert!(book.notes.dropped.iter().any(|n| n.contains("notes.csv")), "{:?}", book.notes.dropped);
        let into = scratch("columns-space");
        import(&book, &into, &opts()).unwrap();
        assert!(load(&into).1.ok());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn a_source_never_holds_a_credential() {
        for (header, row, why) in [
            ("connection,kind,password", "db,postgres,hunter2", "password"),
            ("connection,kind,api_key", "db,postgres,abc", "key"),
            ("connection,kind,token", "db,postgres,abc", "token"),
            ("connection,kind,description", "db,postgres,\"postgres://ops:hunter2@db.example/ops\"", "password in it"),
            ("connection,kind,auth", "db,postgres,ghp_abcdefghijklmnopqrstuvwxyz0123456789", "token"),
            ("connection,kind,account", "db,snowflake,AbCdEfGhIjKlMnOpQrStUvWxYz0123456789", "token"),
        ] {
            let dir = scratch("secret");
            write_sheets(&dir, &[("sources.csv", &format!("{}\n{}\n", header, row))]);
            let e = read(&dir).and_then(|b| import(&b, &scratch("secret-space"), &opts())).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(why) && e.contains("nothing was written") || e.contains("Nothing was written"), "{}: {}", header, e);
            let _ = std::fs::remove_dir_all(&dir);
        }
        // an environment variable's name is how a source says where its secret is
        let dir = scratch("env");
        write_sheets(&dir, &[("sources.csv", "connection,kind,account,auth,database\nwh,snowflake,${SNOWFLAKE_ACCOUNT},env,PROD\n"), ("entities.csv", "name,source,table\nGate,wh,gates\n")]);
        let into = scratch("env-space");
        import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, _) = load(&into);
        assert_eq!(ont.sources["wh"].config.get("database").and_then(|v| v.as_str()), Some("PROD"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn guardrail_ids_fit_the_ones_already_there() {
        let dir = scratch("ids");
        write_sheets(&dir, &[
            ("entities.csv", "name,area\nBag,Baggage\nStand,Airside / Stands\nFlight,Flight operations\n"),
            ("guardrails.csv", "id,applies_to,name,rule\nBAG-007,Bag,One,true\n,Bag,Two,true\nAFD-0012,Stand,Three,true\n,Stand,Four,true\n,Flight,Five,true\n,Flight,Six,true\n"),
        ]);
        let into = scratch("ids-space");
        import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, _) = load(&into);
        let ids: Vec<&String> = ont.constraints.keys().collect();
        for want in ["BAG-007", "BAG-008", "AFD-0012", "AFD-0013", "FO-001", "FO-002"] {
            assert!(ids.iter().any(|i| *i == want), "{} in {:?}", want, ids);
        }
        // the same sheets give the same ids
        let into2 = scratch("ids-space2");
        import(&read(&dir).unwrap(), &into2, &opts()).unwrap();
        assert_eq!(load(&into2).0.constraints.keys().collect::<Vec<_>>(), ids);
        for d in [&dir, &into, &into2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_guardrail_with_no_id_the_space_already_has_keeps_its_id() {
        let dir = scratch("again");
        let entities = ("entities.csv", "name,area\nBag,Baggage\nFlight,Flight operations\n");
        write_sheets(&dir, &[entities, ("guardrails.csv", "applies_to,name,rule,severity\nBag,A bag has a tag,tag != \"\",block\nBag,A bag is light,weight_kg < 32,warn\nFlight,A flight has a number,number != \"\",block\n")]);
        let into = scratch("again-space");
        import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, _) = load(&into);
        let ids: Vec<String> = ont.constraints.keys().cloned().collect();
        assert_eq!(ids, vec!["BAG-001", "BAG-002", "FO-001"]);

        // the same sheets again: no guardrail is proposed, and --report says which it matched
        let p = plan(&read(&dir).unwrap(), Some(&ont), "again").unwrap();
        assert!(!p.files.iter().any(|(f, _)| f.starts_with("constraints/")), "{:?}", p.files.iter().map(|(f, _)| f).collect::<Vec<_>>());
        assert!(p.unchanged >= 3, "{}", p.unchanged);
        assert!(p.notes.guessed.iter().any(|n| n.contains("\"A bag has a tag\" had no id; Bag already has it with the same rule, so it is BAG-001")), "{:?}", p.notes.guessed);
        assert!(p.notes.lines().iter().any(|l| l.contains("so it is FO-001")));

        // spaces in a rule are the same rule; the same name with another rule keeps its id and is
        // left for a person; a new row gets the next id; a row naming an id by hand keeps it
        let d2 = scratch("again-changed");
        write_sheets(&d2, &[entities, ("guardrails.csv", "id,applies_to,name,rule,severity\n,Bag,A bag has a tag,\"tag  !=\n \"\"\"\"\",block\n,Bag,A bag is light,weight_kg < 23,warn\n,Bag,A bag has an owner,owner != \"\",warn\nFO-001,Flight,A flight has a number,number != \"\",block\n")]);
        let p = plan(&read(&d2).unwrap(), Some(&ont), "again").unwrap();
        let constraints: Vec<&(String, String)> = p.files.iter().filter(|(f, _)| f.starts_with("constraints/")).collect();
        assert_eq!(constraints.len(), 1, "{:?}", constraints);
        let text = &constraints[0].1;
        assert!(text.contains("BAG-003") && text.contains("A bag has an owner"), "{}", text);
        assert!(!text.contains("BAG-001") && !text.contains("BAG-002") && !text.contains("FO-001"), "{}", text);
        assert!(p.notes.guessed.iter().any(|n| n.contains("\"A bag is light\" had no id; Bag already has a guardrail of that name with another rule, so it is BAG-002")), "{:?}", p.notes.guessed);
        assert!(p.notes.person.iter().any(|n| n.contains("BAG-002 is already in")), "{:?}", p.notes.person);
        assert!(!p.notes.person.iter().any(|n| n.contains("BAG-001")), "only spaces changed: {:?}", p.notes.person);
        for d in [&dir, &into, &d2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn one_folder_per_area_is_read_as_one_set_and_at_most_50_guardrails_a_file() {
        let dir = scratch("areas");
        let mut rules = String::from("applies_to,name,rule\n");
        for i in 0..120 {
            rules.push_str(&format!("Bag,Rule {},true\n", i));
        }
        write_sheets(&dir, &[
            ("spine/areas.csv", "area,sub_area,description,owner\nBaggage,,Bags.,Baggage lead\nBaggage,Bags,The bag itself.,\n"),
            ("spine/entities.csv", "name,area,owner\nFlight,,Ops lead\n"),
            ("baggage/entities.csv", "name,area,owner\nBag,Baggage / Bags,Baggage lead\n"),
            ("baggage/links.csv", "from,name,to\nBag,departs_on,Flight\n"),
            ("baggage/guardrails.csv", rules.as_str()),
        ]);
        let into = scratch("areas-space");
        let done = import(&read(&dir).unwrap(), &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        assert_eq!(ont.constraints.len(), 120);
        assert_eq!(ont.relationships.len(), 1);
        assert!(validate::layout(&ont).is_empty(), "{:?}", validate::layout(&ont));
        let files: HashSet<&String> = ont.constraints.values().map(|c| &c.file).collect();
        assert_eq!(files.len(), 3, "120 guardrails in files of at most 50: {:?}", files);
        assert_eq!(done.counts["teams"], 2);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn a_schema_export_becomes_one_entity_per_table_bound_to_it() {
        let dir = scratch("schema");
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("warehouse_columns.csv");
        std::fs::write(&csv, "table_schema,table_name,column_name,data_type,is_key,comment\nops,flight_legs,leg_id,bigint,YES,The leg's id\nops,flight_legs,departs_at,timestamp with time zone,,When it leaves\nops,flight_legs,Gate Code,varchar(8),,\nops,gates,gate_code,text,PRI,\nops,gates,geom,geography,,\n").unwrap();
        let book = schema_book(&csv, &SchemaOptions { connection: None, kind: Some("snowflake".into()), area: Some("Operations".into()) }).unwrap();
        let into = scratch("schema-space");
        let done = import(&book, &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        let leg = ont.type_("FlightLeg").unwrap();
        let src = leg.source.as_ref().unwrap();
        assert_eq!((src.connection.as_str(), src.table.as_str(), src.key.as_str()), ("warehouse_columns", "ops.flight_legs", "leg_id"));
        assert_eq!(leg.key_property().as_deref(), Some("leg_id"));
        assert_eq!(leg.properties["departs_at"].normalize().kind, "datetime");
        assert_eq!(src.columns.get("gate_code").map(|s| s.as_str()), Some("Gate Code"));
        assert_eq!(ont.sources["warehouse_columns"].kind, "snowflake");
        assert_eq!(ont.domain_of("Gate").as_deref(), Some("Operations"));
        assert!(done.notes.guessed.iter().any(|n| n.contains("geography")), "{:?}", done.notes.guessed);
        assert!(done.notes.person.iter().any(|n| n.contains("describe what one row is")));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn onto_a_space_with_content_it_is_one_proposal_on_an_import_branch() {
        if !edit::git_available() {
            return;
        }
        let space = scratch("onto");
        crate::spaces::write_starter(&space).unwrap();
        assert_eq!(edit::init_space(&space, &space, "person via CLI"), "on");
        let git = |args: &[&str]| String::from_utf8_lossy(&std::process::Command::new("git").arg("-C").arg(&space).args(args).output().unwrap().stdout).trim().to_string();
        let head = git(&["rev-parse", "HEAD"]);
        let dir = scratch("onto-sheets");
        write_sheets(&dir, &[
            ("areas.csv", "area,sub_area,description,owner\nBaggage,Bags,The bag itself.,Baggage lead\n"),
            ("entities.csv", "name,area,description,owner,key\nBag,Baggage / Bags,One bag.,Baggage lead,bag_id\n"),
            ("fields.csv", "entity,field,type\nBag,bag_id,string\n"),
            ("words.csv", "term,means\nsuitcase,Bag\n"),
        ]);
        let done = import(&read(&dir).unwrap(), &space, &Options { spaces_root: Some(space.clone()), ..opts() }).unwrap();
        let Landed::Queued { id, branch, files } = &done.landed else { panic!("queued") };
        assert_eq!(branch.as_deref(), Some(format!("imports/{}", id).as_str()));
        assert!(*files >= 3, "{}", files);
        assert_eq!(git(&["rev-parse", "HEAD"]), head, "main did not move");
        assert_eq!(git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(git(&["status", "--porcelain"]), "", "nothing written into the folder");
        assert!(!space.join("types/baggage/bags/bag.yaml").exists());
        let p = crate::proposals::get(&space, id).unwrap();
        assert_eq!((p.kind.as_str(), p.status.as_str(), p.via.as_str()), ("import", "pending", "Priya via CLI"));
        assert!(p.parts().iter().any(|(f, t, _)| f == "people.yaml" && t.contains("Baggage lead")), "the owner is a team");
        assert!(p.parts().iter().any(|(f, t, _)| f == "ontology.yaml" && t.contains("Bags") && t.contains("format: 5")), "the new area, and the format it needs");
        let tree = git(&["ls-tree", "-r", "--name-only", branch.as_deref().unwrap()]);
        assert!(tree.contains("types/baggage/bags/bag.yaml"), "{}", tree);
        // the same sheets again: what is there already is left alone, the rest is a second proposal
        let repo = crate::branch::Repo::of(&space, &space).unwrap().unwrap();
        let l = crate::branch::listing(&repo, &crate::proposals::list(&space), None).unwrap();
        let row = l["branches"].as_array().unwrap().iter().find(|r| r["kind"] == "import").cloned().unwrap();
        assert_eq!((row["state"].as_str(), row["who"].as_str()), (Some("open"), Some("Priya")), "{}", row);
        crate::proposals::set_aside(&space, id, "Vinay via page", "later").unwrap();
        let l = crate::branch::listing(&repo, &crate::proposals::list(&space), None).unwrap();
        assert_eq!(l["branches"].as_array().unwrap().iter().find(|r| r["kind"] == "import").unwrap()["state"], "set aside");
        let _ = std::fs::remove_dir_all(&space);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A small workbook written by hand: one tab per sheet, text as inline strings, numbers as numbers.
    #[cfg(feature = "xlsx")]
    fn workbook(path: &Path, tabs: &[(&str, Vec<Vec<&str>>)]) {
        use std::io::Write;
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let col = |i: usize| ((b'A' + i as u8) as char).to_string();
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        let mut put = |name: &str, text: String| {
            z.start_file(name, o).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        };
        let overrides: String = (0..tabs.len()).map(|i| format!("<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>", i + 1)).collect();
        put("[Content_Types].xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>{}</Types>", overrides));
        put("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into());
        let sheets: String = tabs.iter().enumerate().map(|(i, (n, _))| format!("<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>", esc(n), i + 1, i + 1)).collect();
        put("xl/workbook.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{}</sheets></workbook>", sheets));
        let rels: String = (0..tabs.len()).map(|i| format!("<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>", i + 1, i + 1)).collect();
        put("xl/_rels/workbook.xml.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}</Relationships>", rels));
        for (i, (_, rows)) in tabs.iter().enumerate() {
            let body: String = rows
                .iter()
                .enumerate()
                .map(|(r, cells)| {
                    let cs: String = cells
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| !v.is_empty())
                        .map(|(c, v)| if v.parse::<f64>().is_ok() { format!("<c r=\"{}{}\"><v>{}</v></c>", col(c), r + 1, v) } else { format!("<c r=\"{}{}\" t=\"inlineStr\"><is><t>{}</t></is></c>", col(c), r + 1, esc(v)) })
                        .collect();
                    format!("<row r=\"{}\">{}</row>", r + 1, cs)
                })
                .collect();
            put(&format!("xl/worksheets/sheet{}.xml", i + 1), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{}</sheetData></worksheet>", body));
        }
        z.finish().unwrap();
    }

    #[cfg(feature = "xlsx")]
    #[test]
    fn a_workbook_imports_one_tab_per_sheet() {
        let dir = scratch("xlsx");
        std::fs::create_dir_all(&dir).unwrap();
        let book = dir.join("airport.xlsx");
        workbook(&book, &[
            ("Entities", vec![vec!["name", "area", "description", "owner", "key"], vec!["Stand", "Airside / Stands", "Where an aircraft parks: one row per stand.", "Apron control", "stand_code"]]),
            ("fields", vec![vec!["entity", "field", "type", "description", "values"], vec!["Stand", "stand_code", "string", "The stand's code", ""], vec!["Stand", "size_class", "enum", "", "1, 2, 3"], vec!["Stand", "max_wingspan_m", "number", "Widest aircraft, in metres", ""]]),
            ("guardrails", vec![vec!["id", "applies_to", "name", "rule", "severity"], vec!["AFD-001", "Stand", "A stand has its size", "max_wingspan_m > 0", "block"]]),
            ("Notes", vec![vec!["anything"], vec!["here"]]),
        ]);
        let b = read(&book).unwrap();
        assert!(b.notes.dropped.iter().any(|n| n.contains("Notes")), "{:?}", b.notes.dropped);
        let into = scratch("xlsx-space");
        import(&b, &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        assert_eq!(ont.domain_of("Stand").as_deref(), Some("Airside / Stands"));
        assert_eq!(ont.type_("Stand").unwrap().properties["size_class"].normalize().values, vec![serde_yaml::Value::from(1), serde_yaml::Value::from(2), serde_yaml::Value::from(3)]);
        assert!(ont.constraint("AFD-001").is_some());
        // not a workbook at all: said plainly
        let fake = dir.join("fake.xlsx");
        std::fs::write(&fake, "name,description\n").unwrap();
        let e = read(&fake).err().unwrap().to_string();
        assert!(e.contains("not an .xlsx workbook"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[cfg(not(feature = "xlsx"))]
    #[test]
    fn without_the_xlsx_feature_a_workbook_is_refused_in_words() {
        let dir = scratch("noxlsx");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.xlsx"), "x").unwrap();
        let e = read(&dir.join("b.xlsx")).err().unwrap().to_string();
        assert!(e.contains("without .xlsx support") && e.contains("CSV"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_round_trip_keeps_a_shipped_example_the_same() {
        let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain");
        let lost = round_trip(&ex, "supply-chain", true);
        assert!(lost.is_empty(), "the sheets carry all of supply-chain: {:?}", lost);
    }

    #[test]
    fn the_round_trip_keeps_the_format_3_fixture_the_same() {
        let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format3");
        let lost = round_trip(&ex, "format3", true);
        assert!(lost.is_empty(), "{:?}", lost);
    }

    #[test]
    fn the_round_trip_keeps_each_areas_owner_and_reviewer() {
        // the format-3 fixture with stewards: an area's own, and a sub-area's own reviewer
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format3");
        let dir = scratch("stewards-src");
        copy_tree(&src, &dir);
        let y = std::fs::read_to_string(dir.join("ontology.yaml")).unwrap();
        let y = y.replace("    description: Bags from check-in to the aircraft and back.\n", "    description: Bags from check-in to the aircraft and back.\n    owner: Baggage operations manager\n    reviewer: Baggage lead\n").replace("        description: Bags changing flights here.\n", "        description: Bags changing flights here.\n        reviewer: Transfer desk lead\n");
        std::fs::write(dir.join("ontology.yaml"), &y).unwrap();
        let (o, _) = load(&dir);
        assert_eq!(o.manifest.domains[1].owner.as_deref(), Some("Baggage operations manager"));
        let mut lost = Vec::new();
        let sheets = export(&o, &mut lost);
        let areas = sheets.iter().find(|(f, _)| f == "areas.csv").map(|(_, t)| t.clone()).unwrap();
        assert!(areas.lines().next().unwrap().contains("owner,reviewer"), "{}", areas);
        assert!(areas.contains("Baggage operations manager,Baggage lead") && areas.contains("Transfer desk lead"), "{}", areas);
        let lost = round_trip(&dir, "stewards", true);
        assert!(lost.is_empty(), "{:?}", lost);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_round_trip_keeps_every_extra() {
        // the format-3 fixture with `extra:` on every kind a sheet has a row for, typed values too
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format3");
        let dir = scratch("extra-src");
        copy_tree(&src, &dir);
        // moved to format 5 first: before it, a source's `extra` is one of its settings
        fn up(root: &Path, dir: &Path) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    up(root, &p);
                } else if p.extension().and_then(|x| x.to_str()) == Some("yaml") {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().to_string();
                    let moved = crate::migrate::text(&rel, &std::fs::read_to_string(&p).unwrap(), rel == "ontology.yaml").unwrap();
                    std::fs::write(&p, moved.text).unwrap();
                }
            }
        }
        up(&dir, &dir);
        let edit = |rel: &str, pairs: &[(&str, &str)]| {
            let mut t = std::fs::read_to_string(dir.join(rel)).unwrap();
            for (from, to) in pairs {
                assert!(t.contains(from), "{}: {}", rel, from);
                t = t.replacen(from, to, 1);
            }
            std::fs::write(dir.join(rel), t).unwrap();
        };
        edit("ontology.yaml", &[
            ("functions in one file.\n", "functions in one file.\nextra: { logo: field.png }\n"),
            ("    color: teal\n", "    color: teal\n    extra: { icon: plane, width: 3 }\n"),
            ("        description: Where aircraft park.\n", "        description: Where aircraft park.\n        extra: { icon: stand }\n"),
        ]);
        edit("types/baggage/bags/bag.yaml", &[
            ("owner: Baggage operations manager\n", "owner: Baggage operations manager\nextra: { icon: suitcase, erp_table: VBAK, pinned: true, colours: [red, 2, true, 1.5], code: \"010\", note: \"Bags, all of them\", empty: [] }\n"),
            ("description: \"Weight at acceptance\" }", "description: \"Weight at acceptance\", extra: { scale: 0.5 } }"),
            ("description: \"The stand its flight is on\" }", "description: \"The stand its flight is on\", extra: { colour: grey } }"),
        ]);
        edit("constraints/baggage/bags.yaml", &[("    owner: Baggage operations manager\n", "    owner: Baggage operations manager\n    extra: { ticket: 4, area_code: BAG }\n")]);
        edit("logic/baggage.yaml", &[
            ("    grain: day\n", "    grain: day\n    extra: { chart: line }\n    variants:\n      - { when: transfer bags only, source: { connection: brs, table: ops.bags, filter: \"origin_type = 'transfer'\", measure: count distinct bag_id }, extra: { chart: bar } }\n"),
            ("    owner: Baggage planning lead\n", "    owner: Baggage planning lead\n    extra: { runbook: forecast-v2 }\n"),
        ]);
        edit("sources/systems.yaml", &[("    database: brs\n", "    database: brs\n    extra: { team: baggage }\n")]);
        edit("fields/audit.yaml", &[
            ("properties:\n", "extra: { since: 2024 }\nproperties:\n"),
            ("description: \"When the record was first written\" }", "description: \"When the record was first written\", extra: { precision: second } }"),
        ]);
        std::fs::create_dir_all(dir.join("actions")).unwrap();
        std::fs::write(dir.join("actions/hold_bag.yaml"), "action: hold_bag\ndescription: Hold a bag back from loading.\ninputs: { bag: Bag }\nextra: { button: Hold }\n").unwrap();
        std::fs::create_dir_all(dir.join("glossary")).unwrap();
        std::fs::write(dir.join("glossary/glossary.yaml"), "terms:\n  - term: suitcase\n    means: Bag\n    extra: { language: en }\n").unwrap();
        let (o, rep) = load(&dir);
        assert!(rep.errors().is_empty(), "{:?}", rep.errors());
        let owners: Vec<String> = crate::extra::every_extra(&o).iter().map(|x| x.words()).collect();
        assert_eq!(owners.len(), 15, "every kind a sheet carries has its extra: {:?}", owners);

        // one `extra.<key>` column per key in use on each sheet; none on a sheet with none in use
        let mut lost = Vec::new();
        let sheets = export(&o, &mut lost);
        assert!(lost.is_empty(), "{:?}", lost);
        let header = |f: &str| sheets.iter().find(|(n, _)| n == f).and_then(|(_, t)| t.lines().next()).unwrap_or("").to_string();
        assert!(header("entities.csv").ends_with(",iri,extra.icon,extra.erp_table,extra.pinned,extra.colours,extra.code,extra.note,extra.empty"), "{}", header("entities.csv"));
        assert!(header("guardrails.csv").ends_with(",iri,extra.ticket,extra.area_code"), "{}", header("guardrails.csv"));
        assert!(header("areas.csv").ends_with(",color,extra.icon,extra.width"), "{}", header("areas.csv"));
        assert!(header("metrics.csv").ends_with(",tags,extra.chart"), "a metric's and its variant's key is one column: {}", header("metrics.csv"));
        assert!(header("links.csv").ends_with(",iri,via,resolved,extra.colour"), "{}", header("links.csv"));
        assert!(!header("instances.csv").contains("extra.") && !header("words.csv").contains("extra.icon"), "{}", header("words.csv"));

        // and importing what the export wrote brings every one back as it was (`assert_same`)
        let lost = round_trip(&dir, "extra", true);
        assert!(lost.is_empty(), "{:?}", lost);

        // a value with no cell, or a key no column can name, is said lost
        let (mut o2, _) = load(&dir);
        o2.manifest.extra = serde_yaml::from_str("{ nothing: null, \"a: b\": 1 }").unwrap();
        let mut lost = Vec::new();
        export(&o2, &mut lost);
        assert_eq!(lost, vec!["the space's extra.nothing (an empty value has no cell)".to_string(), "the space's extra.a: b (no column can name that key)".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_extra_column_reads_typed_into_its_rows_definition() {
        let dir = scratch("extra-cells");
        write_sheets(&dir, &[
            ("areas.csv", "area,sub_area,description,extra.icon\nSales,,Selling.,tag\nSales,Orders,Orders.,cart\n"),
            ("entities.csv", "name,area,key,Extra.Icon,extra. erp_table ,Colour of the sky\nOrder,Sales / Orders,order_id,cart,VBAK,blue\nCustomer,Sales,customer_id,,KNA1,\n"),
            ("fields.csv", "entity,field,type,extra.tabs,extra.width,extra.code\nOrder,order_id,string,\"[summary, lines]\",3,\"\"\"010\"\"\"\nCustomer,customer_id,string,- a,,\nOrder.placed_by,role,string,,1.5,\n"),
            ("links.csv", "from,name,to,extra.colour\nOrder,placed_by,Customer,grey\n"),
            ("field_sets.csv", "set,field,type,description,extra.since\naudit,,,Who and when.,2024\naudit,recorded_at,datetime,,\n"),
            ("guardrails.csv", "id,applies_to,name,rule,extra.pinned,extra.icon\nOR-001,Order,An order has its id,order_id != \"\",true,shield\n"),
            ("instances.csv", "entity,row,field,value,extra.note\nCustomer,1,customer_id,C1,x\n"),
        ]);
        let book = read(&dir).unwrap();
        let dropped = book.notes.dropped.join("\n");
        assert!(dropped.contains("Colour of the sky") && dropped.contains("`extra.note` is not one the instances sheet reads"), "{}", dropped);
        assert!(!dropped.contains("Icon") && !dropped.contains("erp_table") && !dropped.contains("tabs"), "{}", dropped);
        let into = scratch("extra-cells-space");
        import(&book, &into, &opts()).unwrap();
        let (ont, rep) = load(&into);
        assert!(rep.ok(), "{:?}", rep.errors());
        let j = |m: &IndexMap<String, serde_yaml::Value>| serde_json::to_value(m).unwrap();
        // the key as written, the prefix in any case; an empty cell adds nothing
        assert_eq!(j(&ont.types["Order"].extra), json!({ "Icon": "cart", "erp_table": "VBAK" }));
        assert_eq!(j(&ont.types["Customer"].extra), json!({ "erp_table": "KNA1" }));
        let field = |t: &str, f: &str| ont.types[t].properties[f].normalize().extra;
        // `[a, b]` a list, a number a number, quoted text text; `- a` (YAML's list) stays text
        assert_eq!(j(&field("Order", "order_id")), json!({ "tabs": ["summary", "lines"], "width": 3, "code": "010" }));
        assert_eq!(j(&field("Customer", "customer_id")), json!({ "tabs": "- a" }));
        let link = &ont.types["Order"].relationships["placed_by"];
        assert_eq!(j(&link.extra), json!({ "colour": "grey" }));
        let crate::schema::PropertySpec::Full(role) = &link.properties["role"] else { panic!("a long-form field") };
        assert_eq!(j(&role.extra), json!({ "width": 1.5 }));
        assert_eq!(j(&ont.constraints["OR-001"].extra), json!({ "pinned": true, "icon": "shield" }));
        assert_eq!(j(&ont.field_sets["audit"].extra), json!({ "since": 2024 }));
        let sales = &ont.manifest.domains[0];
        assert_eq!((j(&sales.extra), j(&sales.areas[0].extra)), (json!({ "icon": "tag" }), json!({ "icon": "cart" })));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&into);
    }

    #[test]
    fn an_extra_key_yaml_cant_hold_plainly_is_refused_in_words() {
        for (header, says) in [
            ("extra.a: b", "YAML can't hold `a: b` as a plain key"),
            ("extra.yes", "YAML can't hold `yes` as a plain key"),
            ("extra.3d", "YAML can't hold `3d` as a plain key"),
            ("extra.", "names no key"),
        ] {
            let dir = scratch("extra-key");
            write_sheets(&dir, &[("entities.csv", &format!("name,\"{}\"\nOrder,x\n", header))]);
            let e = read(&dir).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(&format!("entities.csv: the column `{}`", header)) && e.contains(says) && e.to_lowercase().contains("nothing was written"), "{}: {}", header, e);
            let _ = std::fs::remove_dir_all(&dir);
        }
        // a source's `extra.` key is a column name like any other: one that names a secret is refused
        let dir = scratch("extra-secret");
        write_sheets(&dir, &[("sources.csv", "connection,kind,extra.api_key\ndb,postgres,abc\n")]);
        let e = read(&dir).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("the column `extra.api_key` names a key"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn copy_tree(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            if e.path().is_dir() {
                copy_tree(&e.path(), &dst.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), dst.join(e.file_name())).unwrap();
            }
        }
    }

    #[test]
    fn the_round_trip_keeps_a2000_the_same() {
        let made = synth::readiness(2000, 7);
        let lost = round_trip(&made.dir, "a2000", false);
        assert!(lost.is_empty(), "{:?}", lost);
    }
}
