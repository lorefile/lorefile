//! W199 (0.4.38, item 6): where a business's data lives, written as a note. An AI that is told "their ads are in
//! BigQuery and revenue is in a sheet" often saves an entity called `SourceAudit` whose row lists the connections and
//! the dataset as text. The space then has no source at all, nothing can be connected, and no check says so. The same
//! facts belong in sources (`add_source`) and bindings (`set_source`), which every other part of Lorefile reads.
//!
//! It takes two signs. The entity's own name says it is a list of sources (`SourceAudit`), and any field of one of its rows
//! names a data store or writes out a table. Or its description says so ("Where the client's data lives"), and in one of
//! its rows two fields named for where data lives (`system`, `dataset`, `table`…) hold something, one of them a data
//! store, a table or a connected system. Ordinary rows name systems for a hundred reasons (a service's database, an
//! exhibit, a control), so nothing else speaks: when it can't tell, it is silent.
//!
//! Also here, for the steps after a save (`advice`): the systems a text names (`systems_in`) and the tables it writes
//! out (`tables_named`). Neither ever makes a name of an ordinary word.

use crate::ontology::Ontology;
use crate::schema::{SourceDef, TypeDef};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// What an entity keeps as a note.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub entity: String,
    pub file: String,
    /// The data stores it names, as a source's `kind` says each: `bigquery`, `google_sheets`. When it names none, the
    /// other systems it lists (`shopify`, `mcp`), which take a source too.
    pub stores: Vec<&'static str>,
    /// The tables it writes out: `globex_dw.ads_insights`, or `WorkOrders` in a field called `table`.
    pub tables: Vec<String>,
    /// The other places it writes out (a dataset, a database, a folder): never a table, so never offered as one.
    pub places: Vec<String>,
    /// The apps its fields for where data lives name beside its stores, in a person's words: `Shopify`, `Meta Ads`.
    pub apps: Vec<String>,
    /// Its fields named for where data lives that hold something.
    pub fields: Vec<String>,
    /// Only its description says so: its own rows' table, most likely, and not a list of sources.
    pub in_words: bool,
    /// Every store and every table it names is in a source or a binding (`recorded`). A second copy is then something to
    /// take out (a next step), never a warning.
    pub covered: bool,
    /// The stores it names that the space has no source of, as `add_source` takes each (`mcp` needs a `server` too).
    pub missing: Vec<&'static str>,
    /// Everything it names, in two lists: what a source or a binding says already, and what nothing else says yet. Each
    /// store ("BigQuery"), table, dataset or folder and app is in one of them, so a note is only a repeat when the second
    /// is empty. W199 is over sooner, with every store and table recorded (`covered`): the rest is for a person to read.
    pub recorded: Vec<String>,
    pub left: Vec<String>,
}

/// The rows of an entity that are read to tell whether it is a note. Once it is one, every row is read.
const ROWS: usize = 200;

/// What a system is to a business's data: rows are kept or copied there, or it is an app the business works in.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
    Rows,
    Apps,
}

/// How a system's name is read in a sentence: in any case; written as a name and not a part of a longer one ("Oracle",
/// never "Oracle Park", nor "we excel at it"); or only where it stands alone or after "in", "from", "use" ("athena").
#[derive(Clone, Copy, PartialEq)]
enum Read {
    Any,
    Name,
    Alone,
}

/// The systems people keep data in, once for all of Lorefile: the words a person uses (lower case, `_` and `-` as
/// spaces), the name as its maker writes it, the `kind` a source takes, and the two above. The longest words win.
const SYSTEMS: &[(&str, &str, &str, Holds, Read)] = &{
    use Holds::{Apps, Rows};
    use Read::{Alone, Any, Name};
    [
        ("bigquery", "BigQuery", "bigquery", Rows, Any), ("big query", "BigQuery", "bigquery", Rows, Any), ("google bigquery", "BigQuery", "bigquery", Rows, Any),
        ("snowflake", "Snowflake", "snowflake", Rows, Name), ("redshift", "Redshift", "redshift", Rows, Name), ("amazon redshift", "Redshift", "redshift", Rows, Any), ("databricks", "Databricks", "databricks", Rows, Any),
        ("postgres", "Postgres", "postgres", Rows, Any), ("postgresql", "PostgreSQL", "postgres", Rows, Any), ("mysql", "MySQL", "mysql", Rows, Any), ("mariadb", "MariaDB", "mariadb", Rows, Any),
        ("sqlserver", "SQL Server", "sqlserver", Rows, Any), ("sql server", "SQL Server", "sqlserver", Rows, Any), ("microsoft sql server", "SQL Server", "sqlserver", Rows, Any), ("ms sql server", "SQL Server", "sqlserver", Rows, Any), ("ms sql", "SQL Server", "sqlserver", Rows, Any), ("mssql", "SQL Server", "sqlserver", Rows, Any),
        ("oracle", "Oracle", "oracle", Rows, Name), ("oracle database", "Oracle", "oracle", Rows, Any), ("oracle db", "Oracle", "oracle", Rows, Any), ("clickhouse", "ClickHouse", "clickhouse", Rows, Any),
        ("synapse", "Azure Synapse", "synapse", Rows, Alone), ("azure synapse", "Azure Synapse", "synapse", Rows, Any), ("azure synapse analytics", "Azure Synapse", "synapse", Rows, Any),
        ("athena", "Athena", "athena", Rows, Alone), ("amazon athena", "Athena", "athena", Rows, Any), ("aws athena", "Athena", "athena", Rows, Any),
        ("mongodb", "MongoDB", "mongodb", Rows, Any), ("mongodb atlas", "MongoDB", "mongodb", Rows, Any), ("mongo db", "MongoDB", "mongodb", Rows, Any), ("mongo", "MongoDB", "mongodb", Rows, Alone),
        ("sap", "SAP", "sap", Rows, Name), ("sap s4hana", "SAP", "sap", Rows, Any), ("sap hana", "SAP", "sap", Rows, Any), ("sap erp", "SAP", "sap", Rows, Any), ("s4hana", "SAP", "sap", Rows, Any),
        ("duckdb", "DuckDB", "duckdb", Rows, Any), ("sqlite", "SQLite", "sqlite", Rows, Any), ("firestore", "Firestore", "firestore", Rows, Any), ("dynamodb", "DynamoDB", "dynamodb", Rows, Any), ("elasticsearch", "Elasticsearch", "elasticsearch", Rows, Any),
        ("google sheets", "Google Sheets", "google_sheets", Rows, Any), ("google sheet", "Google Sheets", "google_sheets", Rows, Any), ("googlesheets", "Google Sheets", "google_sheets", Rows, Any), ("gsheets", "Google Sheets", "google_sheets", Rows, Any), ("gsheet", "Google Sheets", "google_sheets", Rows, Any), ("google spreadsheet", "Google Sheets", "google_sheets", Rows, Any), ("google spreadsheets", "Google Sheets", "google_sheets", Rows, Any),
        ("excel", "Excel", "excel", Rows, Name), ("microsoft excel", "Excel", "excel", Rows, Any), ("ms excel", "Excel", "excel", Rows, Any), ("excel on onedrive", "Excel on OneDrive", "excel", Rows, Any), ("excel in onedrive", "Excel on OneDrive", "excel", Rows, Any), ("excel on sharepoint", "Excel on SharePoint", "excel", Rows, Any), ("excel in sharepoint", "Excel on SharePoint", "excel", Rows, Any),
        ("sharepoint", "SharePoint", "sharepoint", Rows, Any), ("sharepoint online", "SharePoint", "sharepoint", Rows, Any), ("onedrive", "OneDrive", "onedrive", Rows, Any), ("google drive", "Google Drive", "google_drive", Rows, Any), ("gdrive", "Google Drive", "google_drive", Rows, Any), ("dropbox", "Dropbox", "dropbox", Rows, Any),
        ("airtable", "Airtable", "airtable", Rows, Any), ("notion", "Notion", "notion", Rows, Name),
        ("salesforce", "Salesforce", "salesforce", Apps, Any), ("hubspot", "HubSpot", "hubspot", Apps, Any), ("shopify", "Shopify", "shopify", Apps, Any), ("stripe", "Stripe", "stripe", Apps, Name), ("netsuite", "NetSuite", "netsuite", Apps, Any), ("oracle netsuite", "NetSuite", "netsuite", Apps, Any), ("quickbooks", "QuickBooks", "quickbooks", Apps, Any),
        ("google analytics", "Google Analytics", "google_analytics", Apps, Any), ("google analytics 4", "Google Analytics", "google_analytics", Apps, Any), ("ga4", "Google Analytics", "google_analytics", Apps, Any), ("google ads", "Google Ads", "google_ads", Apps, Any), ("google adwords", "Google Ads", "google_ads", Apps, Any),
        ("meta ads", "Meta Ads", "meta_ads", Apps, Any), ("facebook ads", "Meta Ads", "meta_ads", Apps, Any), ("tiktok ads", "TikTok Ads", "tiktok_ads", Apps, Any), ("klaviyo", "Klaviyo", "klaviyo", Apps, Any),
    ]
};

/// A source's `kind` as its maker writes it, when it is one of these: `sqlserver` and `mssql` are "SQL Server".
pub(crate) fn system_name(kind: &str) -> Option<&'static str> {
    let k = kind.trim().to_lowercase().replace(['_', '-'], " ");
    SYSTEMS.iter().find(|s| s.0 == k).or_else(|| SYSTEMS.iter().find(|s| s.2.replace('_', " ") == k)).map(|s| s.1)
}

/// The one word for a kind that has several: `postgresql` is `postgres`, `gsheets` `google_sheets`.
fn one_kind(kind: &str) -> String {
    let k = kind.trim().to_lowercase().replace(['_', '-'], " ");
    match k.as_str() {
        "sheets" => "google_sheets".into(),
        _ => SYSTEMS.iter().find(|s| s.0 == k).map(|s| s.2.to_string()).unwrap_or_else(|| k.replace(' ', "_")),
    }
}

/// The words of a camel-case or snake-case name, lower case and singular: `SourceAudits` → source, audit.
pub(crate) fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut lower_before = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            lower_before = false;
            out.push(String::new());
            continue;
        }
        if (c.is_uppercase() && lower_before) || out.is_empty() {
            out.push(String::new());
        }
        lower_before = c.is_lowercase() || c.is_ascii_digit();
        if let Some(w) = out.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    out.into_iter().filter(|w| !w.is_empty()).map(|w| if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") { w[..w.len() - 1].to_string() } else { w }).collect()
}

// ---------------------------------------------------------------------------
// The systems a text names
// ---------------------------------------------------------------------------

/// One word of a text, with the part of the sentence it is in: a comma, a bracket, "and" or "or" starts another.
struct Word<'t> {
    text: &'t str,
    low: String,
    part: usize,
    /// Only a space or a hyphen before it, so the two may be one name.
    joined: bool,
}

fn split_words(text: &str) -> Vec<Word<'_>> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    // a name with a dot or an underscore in it is one word: `stripe.charges` is a table, and names no app
    let re = RE.get_or_init(|| regex::Regex::new(r"[\p{L}\p{N}]+(?:[_.][\p{L}\p{N}_]+)*").unwrap());
    let mut out: Vec<Word> = Vec::new();
    let (mut part, mut end) = (0, 0);
    for m in re.find_iter(text) {
        let gap = &text[end..m.start()];
        let low = m.as_str().to_lowercase();
        let own = matches!(low.as_str(), "and" | "or" | "plus" | "but" | "then");
        if own || gap.contains([',', ';', '.', ':', '(', ')', '[', ']', '/', '+', '&', '\n', '|', '→', '–', '—', '!', '?']) {
            part += 1;
        }
        if !own {
            let joined = !out.is_empty() && matches!(gap, " " | "-") && out.last().is_some_and(|w| w.part == part);
            // `google_sheets`, written as a source's kind is
            out.push(Word { text: m.as_str(), low: if low.contains('.') { low } else { low.replace('_', " ") }, part, joined });
        } else {
            part += 1;
        }
        end = m.end();
    }
    out
}

/// The systems a text names, in its order: (the name, its kind, whether rows are kept there).
fn systems(text: &str) -> Vec<(String, &'static str, Holds)> {
    // "SAP S/4HANA" is one name
    let text = text.replace("S/4", "S4").replace("s/4", "s4");
    let w = split_words(&text);
    let mut out: Vec<(String, &'static str, Holds)> = Vec::new();
    let mut add = |name: String, kind: &'static str, holds: Holds| {
        if !out.iter().any(|(n, k, _)| *k == kind && (kind != "mcp" || n.eq_ignore_ascii_case(&name))) {
            out.push((name, kind, holds));
        }
    };
    let mut i = 0;
    while i < w.len() {
        let found = (1..=4usize).rev().filter(|n| i + n <= w.len() && w[i + 1..i + n].iter().all(|x| x.joined)).find_map(|n| {
            let said = w[i..i + n].iter().map(|x| x.low.as_str()).collect::<Vec<_>>().join(" ");
            SYSTEMS.iter().find(|s| s.0 == said).map(|s| (n, s))
        });
        let (n, name) = match found {
            Some((n, s)) if reads_as(&w, i, n, s.4) => (n, Some(s)),
            Some((n, _)) => (n, None),
            None => (1, None),
        };
        let mcp = |at: usize| w.get(at).is_some_and(|x| x.joined && matches!(x.low.as_str(), "mcp" | "mcps"));
        if let Some(s) = name.filter(|_| !denied(&w, i)) {
            // "the Shopify MCP" is that server, not the app beside it
            if mcp(i + n) {
                add(format!("{} MCP", s.1), "mcp", Holds::Apps);
                i += n + 1;
                continue;
            }
            add(s.1.to_string(), s.2, s.3);
        } else if name.is_none() && w[i].low == "mcp" && !denied(&w, i) {
            // "the numbers MCP", "an MCP server"; "another MCP" names none
            const NO_NAME: &[&str] = &["a", "an", "the", "another", "other", "any", "our", "their", "some", "each", "every", "this", "that", "one", "of", "for", "new", "no", "own", "by", "via", "through", "from", "in", "with", "use", "using", "to", "is", "lorefile"];
            match w[..i].last().filter(|x| w[i].joined && x.part == w[i].part && !NO_NAME.contains(&x.low.as_str())) {
                Some(x) => add(format!("{} MCP", x.text), "mcp", Holds::Apps),
                None if w.get(i + 1).is_some_and(|x| x.joined && x.low.starts_with("server")) => add("MCP server".into(), "mcp", Holds::Apps),
                None => {}
            }
        }
        i += n;
    }
    out
}

/// Whether the words `i..i+n` are the system's name here, and not an ordinary word or a part of a longer name.
fn reads_as(w: &[Word], i: usize, n: usize, how: Read) -> bool {
    if how == Read::Any {
        return true;
    }
    /// What a person writes after a system's name and still means the system.
    const GOES_ON: &[&str] = &["database", "databases", "db", "cloud", "erp", "fusion", "ebs", "warehouse", "warehouses", "server", "online", "billing", "payments", "sheet", "sheets", "file", "files", "workbook", "workbooks", "table", "tables", "account", "accounts", "workspace", "workspaces", "crm", "export", "exports", "instance", "project", "schema", "dataset", "data", "mcp", "api", "spreadsheet", "spreadsheets"];
    let after = w.get(i + n).filter(|x| x.joined);
    let goes_on = after.is_none_or(|x| GOES_ON.contains(&x.low.as_str()) || matches!(x.low.as_str(), "for" | "as" | "with" | "via" | "through" | "by" | "since" | "where" | "which" | "while" | "every" | "now" | "today" | "yet" | "too"));
    let capital = w[i].text.starts_with(|c: char| c.is_uppercase()) && (w[i].low != "sap" || w[i].text == "SAP");
    if how == Read::Name && capital {
        // "Oracle Park", "Excel Fitness", "Excel at", "Notion of" are none; "Snowflake BOOKINGS.APPOINTMENTS" is
        return goes_on || after.is_some_and(|x| if x.text.starts_with(|c: char| c.is_uppercase()) { x.text.contains(['.', '_']) } else { !matches!(x.low.as_str(), "at" | "of" | "that") });
    }
    let lead = |x: &Word| matches!(x.low.as_str(), "in" | "from" | "into" | "to" | "on" | "via" | "use" | "uses" | "using" | "with" | "through" | "is" | "are");
    let small = |x: &Word| lead(x) || matches!(x.low.as_str(), "a" | "an" | "the" | "our" | "their" | "we" | "they" | "also" | "mostly" | "just" | "only" | "have" | "has");
    let alone = w[..i].iter().rev().take_while(|x| x.part == w[i].part).all(small);
    goes_on && (alone || w[..i].last().is_some_and(|x| x.part == w[i].part && lead(x)))
}

/// "not in Snowflake", "we don't use Salesforce", "moved off Redshift": the system is named, and holds nothing.
fn denied(w: &[Word], i: usize) -> bool {
    let mut before = w[..i].iter().rev().take_while(|x| x.part == w[i].part).map(|x| x.low.as_str()).skip_while(|x| matches!(*x, "the" | "a" | "an" | "any" | "our" | "their" | "use" | "using" | "in" | "on" | "yet"));
    match before.next() {
        // "don't" is two words here
        Some("no" | "not" | "without" | "never" | "longer" | "t" | "dont" | "off") => true,
        Some("of") => before.next() == Some("instead"),
        Some("than") => before.next() == Some("rather"),
        Some("from") => matches!(before.next(), Some("away" | "moved" | "migrated")),
        _ => false,
    }
}

/// The systems a text names, each as a person says it and with the `kind` `add_source` takes, in the text's order:
/// "SAP and a SQL Server database" → SAP (`sap`), SQL Server (`sqlserver`). Whole names only, each once. A source of kind
/// `mcp` also needs its `server`.
pub fn systems_in(text: &str) -> Vec<(String, String)> {
    systems(text).into_iter().map(|(name, kind, _)| (name, kind.to_string())).collect()
}

/// The data stores among them: where rows are kept, never an app a business works in or sells through.
pub(crate) fn stores_in(text: &str) -> Vec<&'static str> {
    systems(text).into_iter().filter(|s| s.2 == Holds::Rows).map(|s| s.1).collect()
}

// ---------------------------------------------------------------------------
// The tables a text writes out
// ---------------------------------------------------------------------------

/// How far a dotted name reads as a table's: not at all, as one only beside a word that says so, or by its own look
/// (`globex_dw.orders`, `BOOKINGS.APPOINTMENTS`, `dbo.WorkOrders`, `globex-data.ads.insights`).
#[derive(Clone, Copy, PartialEq)]
enum Looks {
    No,
    Plain,
    Sure,
}

fn looks(name: &str) -> Looks {
    const FILE: &[&str] = &["csv", "tsv", "xlsx", "xls", "xlsm", "xlsb", "pdf", "json", "jsonl", "yaml", "yml", "md", "txt", "rtf", "html", "htm", "js", "ts", "jsx", "tsx", "py", "rb", "php", "sh", "css", "sql", "parquet", "avro", "orc", "png", "jpg", "jpeg", "gif", "svg", "webp", "heic", "tif", "tiff", "bmp", "psd", "eps", "indd", "doc", "docx", "ppt", "pptx", "odt", "ods", "mp3", "mp4", "m4a", "m4v", "wav", "mov", "avi", "mkv", "webm", "zip", "gz", "tar", "rar", "dwg", "dxf", "stp", "step", "stl", "obj", "skp", "rvt", "dcm", "xml", "log", "ini", "cfg", "bak", "tmp", "ics", "vcf", "eml", "msg", "ipynb", "exe", "dmg", "apk"];
    const WEB: &[&str] = &["com", "org", "net", "io", "dev", "co", "ai", "app", "uk", "eu", "us", "de", "fr", "es", "it", "nl", "be", "ch", "at", "se", "no", "dk", "fi", "pl", "pt", "ie", "cz", "ca", "au", "nz", "jp", "cn", "in", "br", "mx", "za", "ru", "tv", "me", "to", "is", "ly", "gg", "info", "biz", "shop", "store", "online", "site", "cloud", "tech", "agency", "studio", "health", "clinic", "school", "edu", "gov", "mil", "xyz", "blog", "link", "page", "test", "example", "local", "localhost", "invalid"];
    const SHORT: &[&str] = &["www", "information_schema", "st", "dr", "mr", "mrs", "ms", "prof", "no", "nr", "vs", "inc", "ltd", "corp", "co", "jr", "sr", "ave", "rd", "blvd", "fig", "approx", "dept", "est", "vol", "ed", "pp", "sec", "ch", "art", "eg", "ie", "etc", "al", "node", "next", "vue", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec"];
    let parts: Vec<&str> = name.split('.').collect();
    let low: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
    let (first, last) = (low[0].as_str(), low[low.len() - 1].as_str());
    let snake = parts.iter().any(|p| p.trim_matches('_').contains('_'));
    if parts.len() > 3 || parts.iter().any(|p| p.len() < 2 || p.ends_with(['_', '-'])) || FILE.contains(&last) || (WEB.contains(&last) && !snake) || SHORT.contains(&first) {
        return Looks::No;
    }
    // a warehouse's project and its dataset, and no table yet
    if parts.len() == 2 && parts[0].contains('-') {
        return Looks::No;
    }
    let caps = parts.iter().all(|p| p.len() > 2 && !p.contains(|c: char| c.is_lowercase()));
    let inner = parts[parts.len() - 1].char_indices().any(|(i, c)| i > 0 && c.is_uppercase()) && parts[parts.len() - 1].contains(|c: char| c.is_lowercase());
    if parts.len() == 3 || snake || caps || inner { Looks::Sure } else { Looks::Plain }
}

/// `order.total_price`, `customer.id`, `invoice.payment_failed`: a field of a row, or something that happened.
fn a_field_or_an_event(name: &str) -> bool {
    const LAST: &[&str] = &["id", "at", "date", "price", "amount", "total", "name", "status", "email", "type", "count", "key", "created", "updated", "deleted", "paid", "failed", "canceled", "cancelled", "completed", "succeeded", "refunded", "opened", "closed", "sent", "received", "started", "ended", "changed", "up", "micros", "cents", "usd", "eur", "gbp", "seconds", "rate", "percent", "url", "code", "value", "flag"];
    name.rsplit(['.', '_']).next().is_some_and(|l| LAST.contains(&l.to_lowercase().as_str()))
}

/// What stands right before a name, and lets it be read as a table's.
#[derive(Clone, Copy, PartialEq)]
enum Lead {
    None,
    /// "from", "in": a dotted name alone, since so much else follows them (`in placed_at`).
    From,
    /// A warehouse, by its name or that word, "dataset", "schema": a dotted name.
    Place,
    /// "table", "tab", "view", "sheet", "collection".
    Table,
}

fn lead(before: &str) -> Lead {
    let before = before.trim_end_matches([' ', '\n', ':', '(', '`', '"', '\'', '“', '‘']);
    let mut said = before.rsplit(|c: char| !c.is_alphanumeric()).map(|w| w.to_lowercase());
    // a full stop or a comma before it ends what was said
    let Some(mut word) = said.next().filter(|w| !w.is_empty()) else { return Lead::None };
    let named = matches!(word.as_str(), "called" | "named");
    if named {
        word = said.next().unwrap_or_default();
    }
    let prev = said.next().unwrap_or_default();
    match word.as_str() {
        // "to view order_totals"
        "view" if matches!(prev.as_str(), "" | "to" | "can" | "may" | "must" | "you" | "they" | "and" | "or" | "will") => Lead::None,
        "table" | "tables" | "tab" | "tabs" | "view" | "views" | "sheet" | "sheets" | "worksheet" | "worksheets" | "collection" | "collections" => Lead::Table,
        _ if named => Lead::None,
        "dataset" | "datasets" | "schema" | "schemas" | "warehouse" | "warehouses" => Lead::Place,
        // "access from priya.kit" is a person
        "from" if matches!(prev.as_str(), "access" | "approval" | "ask" | "asked" | "word" | "email" | "emails" | "message" | "messages" | "note" | "request" | "hear" | "heard" | "permission" | "login" | "key" | "quote" | "reply" | "answer") => Lead::None,
        "from" | "in" | "into" => Lead::From,
        _ => {
            let low = before.to_lowercase();
            let ends = |s: &str| low.strip_suffix(s).is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric()));
            if SYSTEMS.iter().any(|s| s.3 == Holds::Rows && ends(s.0)) { Lead::Place } else { Lead::None }
        }
    }
}

/// The names a text writes out that could be tables: (where it starts, where it ends, the name, whether it is quoted).
fn names_written(text: &str) -> Vec<(usize, usize, String, bool)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"["“`'‘][^"“”`'‘’\n]{1,60}["”`'’]|[A-Za-z_][A-Za-z0-9-]*(?:[._]+[A-Za-z0-9-]+)+_*|[A-Za-z][A-Za-z0-9]*_+"#).unwrap());
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    let one = NAME.get_or_init(|| regex::Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]*(\.[A-Za-z_][A-Za-z0-9_]*)*$").unwrap());
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(m) = re.find_at(text, at) {
        let (before, after) = (text[..m.start()].chars().next_back(), text[m.end()..].chars().next());
        let first = m.as_str().chars().next().unwrap_or(' ');
        if !first.is_ascii_alphabetic() && first != '_' {
            let inner = &m.as_str()[first.len_utf8()..m.as_str().len() - m.as_str().chars().next_back().map_or(0, char::len_utf8)];
            // a possessive is no quote: "Globex's orders and Initech's"
            if before.is_some_and(char::is_alphanumeric) || after.is_some_and(char::is_alphanumeric) || inner.trim() != inner {
                at = m.start() + first.len_utf8();
                continue;
            }
            out.push((m.start(), m.end(), inner.to_string(), true));
        } else if !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '@' | '/' | '.' | '{' | '$' | '\\' | '-' | '_')) && !after.is_some_and(|c| matches!(c, '@' | '/' | '}' | '(' | '*' | '\\')) && one.is_match(m.as_str()) {
            out.push((m.start(), m.end(), m.as_str().to_string(), false));
        }
        at = m.end();
    }
    out
}

/// The tables a text says rows are in, as it writes them: a dotted name (`shop.orders`) after "from", "in", a warehouse's
/// name or a word such as "table"; one with an underscore, or a quoted one, right after "table", "tab", "view" or "sheet";
/// and the ones listed right after it. Never an ordinary word ("table stakes", "in progress"), a file or a website: a
/// table nobody named is worse than none.
pub(crate) fn tables_named(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // where the last one taken ended, and whether it was dotted, had an underscore, or was a quoted word
    let mut last: Option<(usize, u8)> = None;
    for (start, end, name, quoted) in names_written(text) {
        let dotted = name.contains('.') && !name.contains(' ');
        let snake = !dotted && name.contains('_') && !name.contains(' ');
        let form = if dotted { 0 } else if snake { 1 } else { 2 };
        let follows = last.is_some_and(|(e, f)| f == form && only_lists(&text[e..start]));
        let from = lead(&text[..start]);
        let look = if dotted { looks(&name) } else { Looks::No };
        let takes = if dotted {
            look != Looks::No
                && match from {
                    Lead::Table => true,
                    Lead::Place => !a_field_or_an_event(&name),
                    // a missed space after a full stop ("in progress.Later"), a place ("in St.Louis")
                    Lead::From => !a_field_or_an_event(&name) && (look == Looks::Sure || !name.contains(|c: char| c.is_uppercase())),
                    Lead::None => follows && !a_field_or_an_event(&name),
                }
        } else if snake {
            !name.starts_with('_') && !name.ends_with('_') && !name.contains('-') && (from == Lead::Table || follows) && !a_field_or_an_event(&name)
        } else {
            quoted && (from == Lead::Table || follows) && name.chars().filter(|c| c.is_alphabetic()).count() > 1
        };
        if takes {
            last = Some((end, form));
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Whether a name of `tables_named` is the spreadsheet itself and not a tab of it: `Google Sheet "Daily revenue", tab
/// daily_revenue`. Said only of a text that names a tab after it.
pub(crate) fn the_file_itself(text: &str, name: &str) -> bool {
    static SHEET: OnceLock<regex::Regex> = OnceLock::new();
    static TAB: OnceLock<regex::Regex> = OnceLock::new();
    let sheet = SHEET.get_or_init(|| regex::Regex::new(r#"(?i)\b(sheets?|spreadsheets?|workbooks?|files?)\s*[:,]?\s*["“'‘`]?$"#).unwrap());
    let tab = TAB.get_or_init(|| regex::Regex::new(r"(?i)\btabs?\b").unwrap());
    text.find(name).is_some_and(|i| sheet.is_match(&text[..i]) && tab.is_match(&text[i + name.len()..]))
}

/// Whether only a list's own words stand between two names: ", ", " and ", or what one holds in brackets.
fn only_lists(between: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"(?i)^["”`'’]?\s*(\([^()]*\))?\s*(,|;|&|\+|,?\s*\b(and|or|plus)\b)\s*$"#).unwrap());
    re.is_match(between)
}

/// The table a text writes out under the entity's own name (`BOOKINGS.APPOINTMENTS` for Appointment), wherever in the
/// sentence it stands, when there is only one.
pub(crate) fn own_table_in(text: &str, entity: &str) -> Option<String> {
    let own = words(entity);
    let mut found: Vec<String> = names_written(text).into_iter().map(|n| n.2).filter(|n| n.contains('.') && !n.contains(' ') && looks(n) != Looks::No && words(n.rsplit('.').next().unwrap_or(n)).last() == own.last()).collect();
    found.dedup();
    if found.len() == 1 { found.pop() } else { None }
}

// ---------------------------------------------------------------------------
// The note itself
// ---------------------------------------------------------------------------

/// What a field named for where data lives says: which system, which place inside one (a dataset, a table), or where in
/// looser words that ordinary rows use too (a location, a platform, a lead's source).
#[derive(Clone, Copy, PartialEq)]
enum Says {
    System,
    /// A dataset, a database, a schema.
    Place,
    Table,
    Loose,
}

fn says(field: &str) -> Option<Says> {
    let ws = words(field);
    let mut last = ws.last()?.as_str();
    // `table_name`, `sheet_url`, `connection_id`
    if matches!(last, "name" | "id" | "url" | "names") && ws.len() > 1 {
        last = ws[ws.len() - 2].as_str();
    }
    Some(match last {
        "connection" | "connector" | "system" | "warehouse" | "server" | "storage" => Says::System,
        "dataset" | "database" | "schema" | "db" => Says::Place,
        "table" | "collection" | "sheet" | "spreadsheet" | "tab" | "worksheet" | "workbook" => Says::Table,
        "location" | "where" | "platform" | "path" | "folder" | "source" | "destination" => Says::Loose,
        "in" if ws.len() > 1 => Says::Loose,
        _ => return None,
    })
}

/// What a list of sources is a list of, and what such a list is called.
const LISTED: &[&str] = &["source", "system", "connection", "connector", "table", "dataset", "database", "warehouse", "mcp", "integration"];
const LISTS: &[&str] = &["audit", "inventory", "catalog", "catalogue", "list", "map", "mapping", "register", "registry", "overview", "index", "landscape"];

/// Whether an entity says it is a list of sources: by its name (`SourceAudit`, `DataInventory`, `Systems`,
/// `WhereDataLives`: `Some(true)`), or by the first sentence of its description ("Where the client's data lives", "A list
/// of the connections we use": `Some(false)`).
fn lists_sources(t: &TypeDef) -> Option<bool> {
    let pair = |a: &str, b: &str| match a {
        "source" | "data" | "dataset" | "connection" | "connector" | "mcp" => LISTS.contains(&b) || matches!(b, "source" | "location" | "connection" | "connector" | "system" | "note" | "setup"),
        "system" | "integration" | "database" | "table" | "storage" => LISTS.contains(&b) || (b == "location" || b == "note") && a != "system",
        "of" => b == "truth",
        _ => false,
    };
    // the list is what the name ends with: `DataSourceIncident` is an incident
    let ends = |ws: &[String]| matches!(ws, [.., a, b] if pair(a, b));
    let mut name = words(&t.name);
    if name.len() > 2 && name.last().is_some_and(|l| matches!(l.as_str(), "row" | "entry" | "item" | "line" | "record" | "note")) {
        name.pop();
    }
    let alone = |w: &str| matches!(w, "source" | "datasource" | "connection") || (t.name.ends_with('s') && LISTED.contains(&w));
    if ends(&name) || (name.len() > 1 && name[0] == "where") || matches!(name.as_slice(), [w] if alone(w)) {
        return Some(true);
    }
    let first = t.description.split(['.', ':', ';', '\n']).next().unwrap_or_default();
    let said: Vec<String> = words(first).into_iter().filter(|w| !matches!(w.as_str(), "a" | "an" | "the" | "one" | "each" | "every" | "our" | "their" | "this" | "all" | "s")).take(10).collect();
    // "Where Globex's data lives"
    if said.first().is_some_and(|w| w == "where") {
        return said.iter().any(|w| matches!(w.as_str(), "data" | "number" | "table")).then_some(false);
    }
    // what it is, before anything is said about it: "Data source the client uses", never "Pipeline that loads a data source"
    let about = said.iter().position(|w| matches!(w.as_str(), "that" | "which" | "where" | "of" | "from" | "to" | "in" | "into" | "for" | "with" | "by" | "between" | "on" | "at" | "we" | "they" | "who" | "whose" | "is" | "are")).unwrap_or(said.len());
    let list_of = said[..about].last().is_some_and(|w| LISTS.contains(&w.as_str())) && said.get(about).is_some_and(|w| w == "of") && LISTED.iter().any(|w| first.to_lowercase().contains(&format!("{}s", w)));
    (ends(&said[..about]) || list_of).then_some(false)
}

fn texts(v: &serde_yaml::Value, out: &mut Vec<String>) {
    match v {
        serde_yaml::Value::String(s) => out.push(s.clone()),
        serde_yaml::Value::Sequence(a) => a.iter().for_each(|x| texts(x, out)),
        serde_yaml::Value::Mapping(m) => m.values().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// Whether nothing says where an entity's rows live yet.
fn unbound(t: &TypeDef) -> bool {
    t.source.is_none() && t.sample.is_none() && t.rows_of.is_none() && !t.rows_are_kinds()
}

/// What a field holds that isn't a place: "none", "TBD", a table's number in a restaurant.
fn holds_nothing(v: &str) -> bool {
    let t = v.trim().to_lowercase();
    t.chars().filter(|c| c.is_alphabetic()).count() < 3 || matches!(t.as_str(), "none" | "n/a" | "tbd" | "tbc" | "todo" | "unknown" | "not known" | "various" | "several" | "many" | "all" | "other" | "nothing" | "not yet" | "yes" | "true" | "false")
}

/// The dotted names in a row of a list of sources, by their own look or after a word that says so.
fn tables_in_row(v: &str) -> Vec<String> {
    let mut out: Vec<String> = names_written(v).into_iter().map(|n| n.2).filter(|n| n.contains('.') && !n.contains(' ') && looks(n) == Looks::Sure && !a_field_or_an_event(n)).collect();
    out.extend(tables_named(v));
    out
}

/// The names a field called `table`, `dataset` and the like lists: "VBAK, VBAP", "globex_dw in BigQuery".
fn listed(v: &str, says: Says) -> Vec<String> {
    let mut out = Vec::new();
    for piece in v.split([',', ';', '\n', '|']).flat_map(|p| p.split(" and ")).map(|p| p.trim().trim_matches(['`', '"', '\'', '.'])).filter(|p| !holds_nothing(p)) {
        if !piece.contains(char::is_whitespace) {
            let file = piece.contains('.') && looks(piece) == Looks::No && !piece.split('.').next().is_some_and(|f| f.contains('-'));
            if !file && !piece.contains(['/', '\\', '@', ':']) && system_name(piece).is_none() {
                out.push(piece.to_string());
            }
        } else if says == Says::Table {
            out.extend(tables_in_row(piece));
        } else {
            // "globex-data.marketing in BigQuery"
            out.extend(names_written(piece).into_iter().map(|n| n.2).filter(|n| !n.contains(' ')));
        }
    }
    out
}

/// Whether two of a row's fields for where data lives say it: one names a store, a table or a connected system, and
/// another holds something beside it; or each names a place.
fn row_says(row: &[(String, Says, String)]) -> bool {
    let held: Vec<&(String, Says, String)> = row.iter().filter(|(_, _, v)| !holds_nothing(v)).collect();
    let two = |which: &dyn Fn(Says, &str) -> bool, beside: &dyn Fn(Says, &str) -> bool| held.iter().any(|(f, s, v)| which(*s, v) && held.iter().any(|(g, s2, v2)| g != f && beside(*s2, v2)));
    let place = |s: Says, v: &str| matches!(s, Says::Place | Says::Table) && !listed(v, s).is_empty();
    let table = |s: Says, v: &str| if matches!(s, Says::Place | Says::Table) { listed(v, s).iter().any(|n| n.contains(['.', '_'])) } else { !tables_in_row(v).is_empty() };
    two(&|s, v| !stores_in(v).is_empty() || table(s, v) || (s == Says::System && !systems(v).is_empty()), &|_, _| true) || two(&place, &place)
}

/// The note one entity keeps, when it keeps one.
fn note_of<'a>(ont: &'a Ontology, t: &TypeDef, known: &Known<'a>) -> Option<Note> {
    let mut n = Note { entity: t.name.clone(), file: t.file.clone(), ..Default::default() };
    // a personal or restricted field's value is quoted nowhere
    let masked: Vec<String> = crate::data::masked_in(ont, &t.name).iter().map(|f| f.to_lowercase()).collect();
    let fields: Vec<(&String, Says)> = t.local_properties().filter(|(f, _)| !masked.contains(&f.to_lowercase())).filter_map(|(f, _)| says(f).map(|s| (f, s))).collect();
    if let Some(named) = (!t.instances.is_empty()).then(|| lists_sources(t)).flatten() {
        let held = |row: &indexmap::IndexMap<String, serde_yaml::Value>| -> Vec<(String, Says, String)> {
            let mut out = Vec::new();
            for (f, s) in &fields {
                let mut said = Vec::new();
                row.get(*f).into_iter().for_each(|v| texts(v, &mut said));
                out.extend(said.into_iter().map(|v| ((*f).clone(), *s, v)));
            }
            out
        };
        // in a list known by its name, one field that names a data store or writes out a table is enough (0.4.38 reviews)
        let one = |row: &indexmap::IndexMap<String, serde_yaml::Value>| {
            row.iter().filter(|(f, _)| !masked.contains(&f.to_lowercase()) && f.as_str() != "decided").any(|(_, v)| {
                let mut said = Vec::new();
                texts(v, &mut said);
                said.iter().any(|v| !stores_in(v).is_empty() || !tables_in_row(v).is_empty())
            })
        };
        if t.instances.iter().take(ROWS).any(|row| row_says(&held(row)) || named && one(row)) {
            let push = |list: &mut Vec<String>, x: String| if !list.iter().any(|y| y.eq_ignore_ascii_case(&x)) { list.push(x) };
            let mut apps: Vec<(String, &'static str)> = Vec::new();
            for row in &t.instances {
                for (f, s, v) in held(row).into_iter().filter(|(_, _, v)| !holds_nothing(v)) {
                    if !n.fields.contains(&f) {
                        n.fields.push(f);
                    }
                    for (name, kind, _) in systems(&v).into_iter().filter(|x| x.2 == Holds::Apps) {
                        if !apps.iter().any(|(x, _)| *x == name) {
                            apps.push((name, kind));
                        }
                    }
                    match s {
                        Says::Table => listed(&v, s).into_iter().for_each(|x| push(&mut n.tables, x)),
                        // `acme_prod.marketing` in a field called `dataset` is one; with three parts it is a table
                        Says::Place => listed(&v, s).into_iter().for_each(|x| if x.matches('.').count() > 1 { push(&mut n.tables, x) } else { push(&mut n.places, x) }),
                        Says::Loose if stores_in(&v).is_empty() && reads_as_place(&v) => push(&mut n.places, v.trim().to_string()),
                        _ => {}
                    }
                }
                // the rest of the row is about the same thing
                for (f, v) in row.iter().filter(|(f, _)| !masked.contains(&f.to_lowercase()) && f.as_str() != "decided") {
                    let mut said: Vec<String> = Vec::new();
                    texts(v, &mut said);
                    for v in &said {
                        stores_in(v).into_iter().for_each(|k| if !n.stores.contains(&k) { n.stores.push(k) });
                        if says(f) != Some(Says::Place) {
                            tables_in_row(v).into_iter().for_each(|x| push(&mut n.tables, x));
                        }
                    }
                }
            }
            if n.stores.is_empty() {
                apps.iter().for_each(|(_, k)| if !n.stores.contains(k) { n.stores.push(k) });
            }
            n.apps = apps.into_iter().map(|a| a.0).collect();
            n.covered = !ont.sources.is_empty() && n.stores.iter().all(|k| known.store(k)) && n.tables.iter().all(|x| known.table(x));
            return Some(n);
        }
    }
    // its description names the table its rows are in, and no binding does
    if t.instances.is_empty() {
        let about = &t.description;
        let mut tables = tables_named(about);
        tables.extend(own_table_in(about, &t.name).filter(|x| !tables.contains(x)));
        // `order.total_price`: an entity here and its field
        let ours = |x: &str| x.split_once('.').is_some_and(|(first, field)| known.called(ont, first).iter().any(|k| k.properties.keys().any(|p| p.eq_ignore_ascii_case(field))));
        tables.retain(|x| !ours(x) && !known.table(x));
        let low = about.to_lowercase();
        if !tables.is_empty() && (low.contains("table") || low.contains("dataset") || !stores_in(about).is_empty()) {
            return Some(Note { tables, stores: stores_in(about), in_words: true, ..n });
        }
    }
    None
}

/// Whether a value in looser words (`location`) is a place in a system: a folder, a file, a list on a site.
fn reads_as_place(v: &str) -> bool {
    v.contains(['/', '\\']) || (!v.contains(' ') && v.contains('.'))
}

/// Every entity of the space's own, in use and not private, that keeps where data lives as a note.
pub fn all(ont: &Ontology) -> Vec<Note> {
    let set = crate::private::PrivateSet::of(ont);
    let known = Known::of(ont, &set);
    ont.types.values().filter(|t| crate::validate::live(t) && !t.file.starts_with("uses/") && unbound(t) && !set.is_private(crate::private::Kind::Entity, &t.name)).filter_map(|t| note_of(ont, t, &known).map(|n| known.sorted(n))).collect()
}

// ---------------------------------------------------------------------------
// What the sources and the bindings say already
// ---------------------------------------------------------------------------

/// Where rows live as the space says it properly: its sources, and the tables its entities and metrics read. What is
/// retired or private counts for nothing: a note is only over when everybody who reads it can find the same elsewhere.
struct Known<'a> {
    sources: Vec<&'a SourceDef>,
    /// Each table something reads, lower case, with the source it is on.
    tables: Vec<(String, &'a str)>,
    /// Those tables again, and every last part of one, so a name is found at once.
    names: HashSet<String>,
    /// The space's entities by the words of their names, made when first asked for: reading every name again for each note
    /// takes minutes in a space of 2,500 entities.
    called: OnceCell<HashMap<Vec<String>, Vec<&'a TypeDef>>>,
}

impl<'a> Known<'a> {
    fn of(ont: &'a Ontology, set: &crate::private::PrivateSet) -> Known<'a> {
        use crate::private::Kind;
        let mut tables: Vec<(String, &str)> = Vec::new();
        for t in ont.types.values().filter(|t| crate::validate::live(t) && !set.is_private(Kind::Entity, &t.name)) {
            tables.extend(t.source.iter().map(|s| (s.table.trim().to_lowercase(), s.connection.as_str())));
            tables.extend(t.copies.iter().map(|c| (c.table.trim().to_lowercase(), c.connection.as_str())));
        }
        tables.extend(ont.metrics.values().filter(|m| m.retired.is_none() && !set.is_private(Kind::Metric, &m.name)).filter_map(|m| m.source.as_ref()).map(|s| (s.table.trim().to_lowercase(), s.connection.as_str())));
        tables.retain(|(t, _)| !t.is_empty());
        let names = tables.iter().flat_map(|(t, _)| t.match_indices('.').map(|(i, _)| t[i + 1..].to_string()).chain([t.clone()])).collect();
        Known { sources: ont.sources.values().filter(|s| s.retired.is_none() && !set.is_private(Kind::Source, &s.connection)).collect(), tables, names, called: OnceCell::new() }
    }

    /// The entities a name's words are the name of: `order` in `order.total_price` is Order.
    fn called(&self, ont: &'a Ontology, name: &str) -> &[&'a TypeDef] {
        let by_name = self.called.get_or_init(|| {
            let mut all: HashMap<Vec<String>, Vec<&TypeDef>> = HashMap::new();
            ont.types.values().for_each(|t| all.entry(words(&t.name)).or_default().push(t));
            all
        });
        by_name.get(&words(name)).map_or(&[], |l| l.as_slice())
    }

    /// The note, with what it names sorted into what is recorded and what is only there (`Note::left`).
    fn sorted(&self, mut n: Note) -> Note {
        n.missing = n.stores.iter().copied().filter(|k| !self.store(k)).collect();
        // named as an app already
        let stores = n.stores.iter().filter(|k| !n.apps.iter().any(|a| system_name(k) == Some(a.as_str()) || (**k == "mcp" && a.contains("MCP"))));
        let all = stores.map(|k| (crate::changelist::system_words(k), self.store(k))).chain(n.tables.iter().map(|t| (t.clone(), self.table(t)))).chain(n.places.iter().map(|p| (p.clone(), self.place(p)))).chain(n.apps.iter().map(|a| (a.clone(), self.app(a))));
        let (yes, no): (Vec<_>, Vec<_>) = all.partition(|x| x.1);
        let names = |l: Vec<(String, bool)>| l.into_iter().map(|x| x.0).collect();
        (n.recorded, n.left) = (names(yes), names(no));
        n
    }

    /// A store has a source of its kind, or one whose name or description says it.
    fn store(&self, kind: &str) -> bool {
        self.sources.iter().any(|s| one_kind(&s.kind) == kind || systems_in(&format!("{}; {}", s.connection.replace('_', " "), s.description)).iter().any(|x| x.1 == kind))
    }

    /// An app or an MCP server, by its name: "Shopify", "numbers MCP".
    fn app(&self, name: &str) -> bool {
        let bare = name.strip_suffix(" MCP").unwrap_or(name);
        if bare == "MCP server" {
            return self.store("mcp");
        }
        self.sources.iter().any(|s| system_name(&s.kind) == Some(bare) || mentions(&format!("{} ; {} ; {}", s.connection.replace('_', " "), s.server.as_deref().unwrap_or("").replace(['_', '-'], " "), s.description), bare))
    }

    /// A table something reads, by its whole name or the part after its dataset; or one a source's description writes out.
    fn table(&self, name: &str) -> bool {
        let n = name.trim().to_lowercase();
        if self.names.contains(&n) {
            return true;
        }
        // `globex_dw.orders` beside a binding that says `orders`, on a source of that dataset or of none it names
        let by_tail = n.rsplit_once('.').is_some_and(|(before, last)| {
            let dataset = before.rsplit('.').next().unwrap_or(before);
            self.names.contains(last) && self.tables.iter().filter(|(t, _)| t == last).any(|(_, c)| {
                let said: Vec<String> = self.sources.iter().filter(|s| s.connection == *c).flat_map(|s| ["dataset", "schema"].iter().filter_map(|k| s.config.get(*k)).filter_map(|v| v.as_str())).map(|v| v.to_lowercase()).collect();
                said.is_empty() || said.iter().any(|v| v.rsplit('.').next() == Some(dataset))
            })
        });
        by_tail || self.sources.iter().any(|s| if n.contains(['.', '_']) { mentions(&s.description, name) } else { tables_named(&s.description).iter().any(|x| x.eq_ignore_ascii_case(name)) })
    }

    /// A dataset, a database or a folder: in a source's settings or its description, or before a table something reads.
    fn place(&self, name: &str) -> bool {
        let n = name.trim().to_lowercase();
        self.sources.iter().any(|s| {
            let set: Vec<String> = s.config.values().filter_map(|v| v.as_str()).chain(s.path.as_deref()).map(|v| v.trim().to_lowercase()).collect();
            // `globex-data.marketing`: the project in one setting, the dataset in another
            set.contains(&n) || (n.contains('.') && n.split('.').all(|p| set.iter().any(|v| v == p))) || mentions(&s.description, name)
        }) || self.table(name) || self.tables.iter().any(|(t, _)| t.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('.')))
    }
}

/// Whether a text says a name, whole and in any case.
fn mentions(text: &str, name: &str) -> bool {
    let (t, n) = (text.to_lowercase(), name.trim().to_lowercase());
    let part = |c: char| c.is_alphanumeric() || c == '_';
    !n.is_empty() && t.match_indices(&n).any(|(i, _)| {
        let mut after = t[i + n.len()..].chars();
        let next = after.next();
        let more = next.is_some_and(part) || (next == Some('.') && after.next().is_some_and(part));
        !more && !t[..i].ends_with(|c: char| part(c) || c == '.' || c == '-')
    })
}

impl Note {
    /// The tables only the note names: the ones `set_source` can still take.
    pub fn tables_left(&self) -> Vec<String> {
        self.tables.iter().filter(|t| self.left.contains(t)).cloned().collect()
    }

    /// W199's words, for a person too: what was saved as a note, and that nothing reads it. The exact calls are its fix
    /// (`validate::fix_for`) and the save's next step (`advice`).
    pub fn words(&self, ont: &Ontology) -> String {
        let stores = self.stores.iter().map(|k| crate::changelist::system_words(k)).collect::<Vec<_>>();
        // the ones nothing reads yet, first
        let left = self.tables_left();
        let written = if self.tables.is_empty() { &self.places } else if left.is_empty() { &self.tables } else { &left };
        let quoted = written.iter().take(3).map(|t| format!("`{}`", t.replace('`', ""))).collect::<Vec<_>>();
        if self.in_words {
            return format!("{}'s description says its rows are in {}, and it is not connected to that table, so nothing here can find them", self.entity, quoted.join(", "));
        }
        let what = match (stores.is_empty(), quoted.is_empty()) {
            (false, false) => format!(" ({}; {})", stores.join(", "), quoted.join(", ")),
            (false, true) => format!(" ({})", stores.join(", ")),
            (true, false) => format!(" ({})", quoted.join(", ")),
            (true, true) => format!(" ({})", self.fields.iter().map(|f| format!("`{}`", f)).collect::<Vec<_>>().join(", ")),
        };
        let have = if ont.sources.is_empty() {
            "this space has no source".to_string()
        } else {
            // which of it is still only here: a source without its tables doesn't end the note
            let left = &self.left;
            let names = left.iter().take(3).map(|x| format!("`{}`", x.replace('`', ""))).collect::<Vec<_>>().join(", ");
            let more = if left.len() > 3 { format!(" and {} more", left.len() - 3) } else { String::new() };
            let have = format!("this space has {}", crate::review::plural(ont.sources.len(), "source"));
            if left.is_empty() { have } else { format!("{}, and no source or connected entity says {}{}", have, names, more) }
        };
        format!("{} keeps where data lives as a note{}, and no check, search or query reads a note: {}. Each system belongs in a source, and each entity is connected to its table there", self.entity, what, have)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::ontology_of;

    const TOP: (&str, &str) = ("ontology.yaml", "name: globex\nformat: 5\n");

    fn notes(files: &[(&str, &str)]) -> Vec<Note> {
        let mut f = vec![TOP];
        f.extend_from_slice(files);
        all(&ontology_of(&f))
    }

    /// Item 6's case: a source audit saved as one row, with no source in the space. The words name the exact calls and
    /// never a table nobody named.
    #[test]
    fn a_source_audit_saved_as_a_row_is_caught() {
        let audit = "entity: SourceAudit\ndescription: What was connected when we set up\nproperties:\n  audit_id: { type: string, key: true }\n  connections: string\n  destination_dataset: string\n  note: string\ninstances:\n  - { audit_id: a1, connections: \"Shopify, Meta Ads, Google Ads\", destination_dataset: globex_dw, note: Synced to BigQuery every morning and to two Google Sheets }\n";
        let ont = ontology_of(&[TOP, ("types/a.yaml", audit)]);
        let n = all(&ont);
        assert_eq!(n.len(), 1, "{:?}", n);
        assert_eq!(n[0].stores, ["bigquery"].into_iter().chain(["google_sheets"]).collect::<Vec<_>>());
        let w = crate::validate::validate(&ont).diags.into_iter().filter(|d| d.code == "W199").collect::<Vec<_>>();
        assert_eq!(w.len(), 1, "{:?}", w);
        assert_eq!(w[0].message, "SourceAudit keeps where data lives as a note (BigQuery, Google Sheets; `globex_dw`), and no check, search or query reads a note: this space has no source. Each system belongs in a source, and each entity is connected to its table there");
        assert!(crate::validate::fix_for(&w[0]).unwrap().contains("add_source"));
        assert!(crate::validate::agent_fixes(&w[0]));
    }

    #[test]
    fn tables_written_in_rows_or_in_a_description_are_caught() {
        let n = notes(&[("types/a.yaml", "entity: TableNote\nproperties: { id: { type: string, key: true }, tables: string, warehouse: string }\ninstances:\n  - { id: x, warehouse: theirs, tables: \"globex-data.ads.insights and globex_dw.daily_orders\" }\n")]);
        assert_eq!((n.len(), n[0].tables.clone()), (1, vec!["globex-data.ads.insights".to_string(), "globex_dw.daily_orders".to_string()]));
        let n = notes(&[("types/o.yaml", "entity: Order\ndescription: One order, from the BigQuery table globex_dw.orders.\nproperties: { id: { type: string, key: true }, total: number }\n")]);
        assert!(n.len() == 1 && n[0].in_words, "{:?}", n);
        // its fix connects the entity, and never takes it out as it does a list of sources
        let w = crate::validate::validate(&ontology_of(&[TOP, ("types/o.yaml", "entity: Order\ndescription: One order, from the BigQuery table globex_dw.orders.\nproperties: { id: { type: string, key: true }, total: number }\n")])).diags.into_iter().find(|d| d.code == "W199").unwrap();
        let fix = crate::validate::fix_for(&w).unwrap();
        assert!(fix.starts_with("Connect it: propose_patch `set_source {type: Order, connection, table}`") && !fix.contains("set_retired"), "{}", fix);
    }

    /// One row saved in one entity: its name, its fields (the first is the key) and what they hold.
    fn one(entity: &str, row: &[(&str, &str)]) -> Vec<Note> {
        let fields = row.iter().enumerate().map(|(i, (f, _))| format!("  {}: {{ type: string{} }}\n", f, if i == 0 { ", key: true" } else { "" })).collect::<String>();
        let held = row.iter().map(|(f, v)| format!("{}: {}", f, serde_json::to_string(v).unwrap())).collect::<Vec<_>>().join(", ");
        notes(&[("types/x.yaml", &format!("entity: {}\nproperties:\n{}instances:\n  - {{ {} }}\n", entity, fields, held))])
    }

    /// The reviewers' ordinary rows, each chosen to be hard (0.4.38, ontology review S3): none is a list of sources. A
    /// customer's own stack, an app's event and a file are facts of a business, not where its rows live.
    #[test]
    fn ordinary_rows_that_mention_a_system_are_left_alone() {
        for (entity, row) in [
            ("SupportTicket", &[("ticket_id", "T1"), ("source", "email"), ("platform", "iOS"), ("description", "Cannot export the report to a spreadsheet")][..]),
            ("Service", &[("service_id", "checkout"), ("owner", "Dana"), ("database", "Postgres"), ("platform", "Kubernetes")]),
            ("Webhook", &[("webhook_id", "w1"), ("event", "invoice.payment_failed"), ("source", "Stripe"), ("destination", "billing")]),
            ("Candidate", &[("candidate_id", "c1"), ("source", "referral"), ("platform", "LinkedIn"), ("skills", "Postgres, Python, Snowflake")]),
            ("Exhibit", &[("exhibit_id", "x1"), ("source", "Deposition"), ("file", "sam_depo.mp4")]),
            ("CollectionSource", &[("custodian_id", "c1"), ("system", "Laptop"), ("source", "Priya"), ("notes", "Kept client lists in a spreadsheet")]),
            ("Booking", &[("booking_id", "b1"), ("table", "12"), ("source", "phone"), ("notes", "Guest list sent as a spreadsheet")]),
            ("Shipment", &[("shipment_id", "s1"), ("source", "Reno"), ("destination", "Austin"), ("warehouse", "R2"), ("connection", "DEN")]),
            ("Engagement", &[("engagement_id", "e1"), ("platform", "Azure"), ("project", "Migration"), ("scope", "Move Globex from Redshift to Snowflake")]),
            ("Account", &[("account_id", "a1"), ("source", "inbound"), ("warehouse", "Snowflake"), ("crm", "HubSpot")]),
            ("Incident", &[("incident_id", "i1"), ("system", "ERP"), ("source", "monitoring"), ("summary", "MySQL ran out of disk")]),
            ("Integration", &[("integration_id", "i1"), ("source", "Shopify"), ("destination", "BigQuery"), ("status", "live")]),
            ("CustomerPipeline", &[("pipeline_id", "i1"), ("source", "Shopify"), ("destination", "Snowflake"), ("refresh_frequency", "hourly")]),
            // and more of the same kind
            ("Incident", &[("incident_id", "i1"), ("system", "MySQL"), ("database", "orders"), ("status", "open")]),
            ("Contract", &[("contract_id", "c1"), ("system", "SharePoint"), ("path", "/Matters/2041/lease.docx")]),
            ("ClientStack", &[("client_id", "c1"), ("warehouse", "Snowflake"), ("database", "PROD")]),
            ("Reservation", &[("reservation_id", "r1"), ("source", "Google Sheets"), ("table", "Patio")]),
            ("SeatingTableMap", &[("table", "T12"), ("location", "Patio")]),
            ("Venue", &[("venue_id", "v1"), ("system", "Oracle Park"), ("database", "seats")]),
            // the re-check's, each with a system and a place inside it
            ("Component", &[("c_id", "billing-api"), ("database", "Postgres"), ("schema", "billing")]),
            ("Microservice", &[("m_id", "visits"), ("database", "MongoDB"), ("collection", "visits")]),
            ("Module", &[("m_id", "Ledger"), ("storage", "Postgres"), ("table", "ledger_entries")]),
            ("DatasetOffer", &[("o_id", "o1"), ("dataset", "weather_daily"), ("warehouse", "Snowflake")]),
            ("Custodian", &[("c_id", "J. Smith"), ("system", "SharePoint"), ("database", "hr_share")]),
            ("Lesson", &[("l_id", "Joins"), ("system", "MySQL"), ("database", "sakila")]),
            ("Application", &[("a_id", "Payroll"), ("server", "Oracle"), ("database", "PAYDB")]),
            ("Control", &[("c_id", "ITGC-4"), ("system", "SAP"), ("schema", "user_access")]),
            ("Walkthrough", &[("w_id", "Revenue"), ("system", "Oracle"), ("table", "GL_JE_LINES")]),
            ("SyncedTable", &[("s_id", "s1"), ("destination", "Snowflake"), ("table", "orders_raw")]),
            ("DataSourceIncident", &[("i_id", "i1"), ("system", "BigQuery"), ("dataset", "globex_dw")]),
            ("System", &[("s_id", "s1"), ("system", "SAP"), ("database", "ERP_PROD")]),
        ] {
            assert!(one(entity, row).is_empty(), "{} was called a note of sources: {:?}", entity, one(entity, row));
        }
    }

    /// The reviewers' real notes of where data lives: the ones it says, with what it reads in each, and the ones it leaves
    /// alone on purpose (nothing says it is a list of sources, or nothing in it says where data lives).
    #[test]
    fn real_lists_of_sources_are_caught_whatever_the_system() {
        for (entity, row, stores, tables, places) in [
            ("SourceAudit", &[("audit_id", "a"), ("connections", "Shopify, Meta"), ("destination_dataset", "globex_dw"), ("note", "to BigQuery and Google Sheets")][..], &["bigquery", "google_sheets"][..], &[][..], &["globex_dw"][..]),
            ("DataLocation", &[("id", "a"), ("system", "MongoDB"), ("collection", "patients.visits"), ("note", "Read replica")], &["mongodb"], &["patients.visits"], &[]),
            ("DataSetup", &[("id", "a"), ("system", "MongoDB Atlas"), ("collection", "visits")], &["mongodb"], &["visits"], &[]),
            ("ConnectionOverview", &[("id", "a"), ("system", "SharePoint"), ("location", "Matters / Shared Documents")], &["sharepoint"], &[], &["Matters / Shared Documents"]),
            ("SystemList", &[("id", "a"), ("system", "SharePoint"), ("connection", "Matters site, list Open matters")], &["sharepoint"], &[], &[]),
            ("SystemInventory", &[("id", "a"), ("system", "SAP S/4HANA"), ("tables", "VBAK, VBAP")], &["sap"], &["VBAK", "VBAP"], &[]),
            ("Systems", &[("id", "a"), ("system", "SQL Server"), ("database", "MES"), ("table", "WorkOrders")], &["sqlserver"], &["WorkOrders"], &["MES"]),
            ("WhereDataLives", &[("id", "a"), ("system", "Excel on OneDrive"), ("location", "Enrolment.xlsx")], &["excel"], &[], &["Enrolment.xlsx"]),
            ("Systems", &[("id", "a"), ("system", "Airtable"), ("table", "Bookings")], &["airtable"], &["Bookings"], &[]),
            ("SystemMap", &[("id", "a"), ("system", "Oracle"), ("schema", "TMS"), ("table", "SHIPMENTS")], &["oracle"], &["SHIPMENTS"], &["TMS"]),
            ("DataNotes", &[("id", "a"), ("system", "Postgres"), ("where", "schema public, table orders")], &["postgres"], &[], &[]),
            ("McpSources", &[("id", "a"), ("server", "analytics MCP"), ("destination", "the weekly report")], &["mcp"], &[], &[]),
            ("DataSource", &[("id", "a"), ("system", "Azure Synapse"), ("table", "dbo.WorkOrders")], &["synapse"], &["dbo.WorkOrders"], &[]),
            ("DataMap", &[("id", "a"), ("table", "dbo.WorkOrders"), ("database", "MES")], &[], &["dbo.WorkOrders"], &["MES"]),
            ("DataCatalog", &[("id", "a"), ("warehouse", "ClickHouse"), ("tables", "events")], &["clickhouse"], &["events"], &[]),
            // a list by its name: one field is enough, whatever it is called
            ("SourceSystem", &[("id", "a"), ("system", "BigQuery"), ("name", "the warehouse")], &["bigquery"], &[], &[]),
            ("SourceAudit", &[("id", "a"), ("connected", "Meta Ads and Shopify in BigQuery"), ("missing", "Klaviyo")], &["bigquery"], &[], &[]),
            ("SourceMap", &[("id", "a"), ("metric", "Revenue"), ("read_from", "globex_dw.orders")], &[], &["globex_dw.orders"], &[]),
        ] {
            let n = one(entity, row);
            assert_eq!(n.len(), 1, "{} says nothing", entity);
            assert_eq!((n[0].stores.as_slice(), n[0].tables.as_slice(), n[0].places.as_slice()), (stores, tables.iter().map(|t| t.to_string()).collect::<Vec<_>>().as_slice(), places.iter().map(|t| t.to_string()).collect::<Vec<_>>().as_slice()), "{}", entity);
            assert!(!n[0].in_words && !n[0].covered);
        }
        for (entity, row) in [
            ("ClientNote", &[("id", "a"), ("topic", "Data"), ("text", "Snowflake: BOOKINGS.APPOINTMENTS and FINANCE.PAYMENTS")][..]),
            ("SetupNote", &[("id", "a"), ("text", "Their orders are in BigQuery globex_dw.orders and a Google Sheet for promos")]),
            ("IntegrationStatus", &[("id", "a"), ("connected", "Shopify and Meta Ads into BigQuery"), ("not_connected", "Klaviyo")]),
            ("ClinicData", &[("id", "a"), ("system", "MongoDB Atlas"), ("collection", "visits")]),
            ("TechStack", &[("id", "a"), ("warehouse", "BigQuery"), ("dataset", "globex_dw")]),
            // its name says it is a list, and nothing in it names a data store or a table
            ("SourceSystem", &[("id", "a"), ("system", "Shopify"), ("name", "the shop")]),
            ("DataMap", &[("id", "a"), ("region", "North"), ("notes", "Drawn by hand")]),
        ] {
            assert!(one(entity, row).is_empty(), "{}", entity);
        }
        // the same rows, when the description says what they are, and when it says something else
        let about = |d: &str| notes(&[("types/x.yaml", &format!("entity: ClinicData\ndescription: {}\nproperties: {{ id: {{ type: string, key: true }}, system: string, collection: string }}\ninstances:\n  - {{ id: a, system: MongoDB Atlas, collection: visits }}\n", d))]).len();
        for d in ["Where the clinic's data lives", "A list of the systems we read", "One data source of the clinic, and what is in it", "An inventory of connected databases"] {
            assert_eq!(about(d), 1, "{}", d);
        }
        for d in ["One service of ours, and its database", "A pipeline that loads one data source every night", "Where a sample is kept", "One audit of a system a client runs", "A map of the ward"] {
            assert_eq!(about(d), 0, "{}", d);
        }
        let described = |entity: &str, about: &str| notes(&[("types/x.yaml", &format!("entity: {}\ndescription: {}\nproperties: {{ row_id: {{ type: string, key: true }}, day: string }}\n", entity, about))]).into_iter().flat_map(|n| n.tables).collect::<Vec<_>>();
        assert_eq!(described("Appointment", "One appointment, from Snowflake BOOKINGS.APPOINTMENTS."), ["BOOKINGS.APPOINTMENTS"]);
        assert_eq!(described("WorkOrder", "One work order, from the SQL Server table dbo.WorkOrders."), ["dbo.WorkOrders"]);
        assert!(described("SalesOrder", "One sales order, from the SAP table VBAK.").is_empty());
    }

    /// Tables as a person writes them in a source's description.
    #[test]
    fn tables_a_description_names() {
        assert_eq!(tables_named("Globex's warehouse: ads.meta_insights (one row per ad per day) and shop.orders. No access yet."), ["ads.meta_insights", "shop.orders"]);
        assert_eq!(tables_named("The promo calendar sheet, tab \"promos\"; each tab is one month"), ["promos"]);
        for (text, tables) in [
            ("Snowflake: BOOKINGS.APPOINTMENTS and FINANCE.PAYMENTS", &["BOOKINGS.APPOINTMENTS", "FINANCE.PAYMENTS"][..]),
            ("Oracle, tables TMS.SHIPMENTS and TMS.LOADS", &["TMS.SHIPMENTS", "TMS.LOADS"]),
            ("One sale, from shop.orders", &["shop.orders"]),
            ("Rows from `globex-data.ads.insights`.", &["globex-data.ads.insights"]),
            ("The table raw_orders, one row a sale; order_id is its key", &["raw_orders"]),
            ("Tables ads_daily, stock_counts and orders", &["ads_daily", "stock_counts"]),
            ("The sheet 'Q3 Promo Plan', tabs \"July\" and \"August\"", &["Q3 Promo Plan", "July", "August"]),
        ] {
            assert_eq!(tables_named(text), tables, "{}", text);
        }
        for (text, name, file) in [("Google Sheet \"Daily revenue\", tab daily_revenue. Finance types it in.", "Daily revenue", true), ("The sheet 'Q3 Promo Plan', tabs \"July\" and \"August\"", "July", false), ("Google Sheet \"Daily revenue\"", "Daily revenue", false), ("The promo calendar sheet, tab \"promos\"", "promos", false)] {
            assert_eq!(the_file_itself(text, name), file, "{}", text);
        }
    }

    /// An ordinary word after "table" or "from", a person, a file, a website, an event, a field: a table is never made of
    /// one (0.4.38, ontology review S2). The last two are what the packs say of their warehouses.
    #[test]
    fn no_table_is_made_of_ordinary_words() {
        for text in [
            "One table per market, from the shop",
            "Each tab covers one clinic, and the first tab shows totals",
            "One table where every shipment is a row",
            "In progress, from refunds, and table stakes in the past",
            "The promo calendar, tab promos",
            "Ask priya.kit, or access from priya.kit",
            "The shop's own site, globex.store, from shop.globex.de and in www.globex.fr",
            "Typed in from summer_hook_v3.mp4 and in Enrolment.xlsx",
            "Fires in customer.subscription.created, and from invoice.payment_failed",
            "Summed from order.total_price in placed_at order; the text is in call_notes",
            "In St.Louis and in progress.Later in e.g. Reno",
            "Lands in globex-data.marketing, dataset globex_dw",
            "To view order_totals, open the tab 'n' page of the shop's list and Initech's",
            "Every table carries _airbyte_raw_id, _airbyte_extracted_at and _airbyte_meta. Legacy raw tables, when switched on, sit in airbyte_internal.",
            "Loaded into a schema in the same warehouse (fivetran_metadata, called fivetran_log in older set-ups). INCREMENTAL_MAR holds the MAR per table per day. Every table carries _fivetran_synced.",
        ] {
            assert_eq!(tables_named(text), Vec::<String>::new(), "{}", text);
        }
    }

    /// Every description in every pack, example and template: no pack names a table there, so none is offered, and no
    /// entity of theirs is called a list of sources. `cargo test … -- --nocapture` shows what it reads.
    #[test]
    fn the_packs_examples_and_templates_give_no_table_and_no_w199() {
        fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    files(&p, out);
                } else if p.extension().is_some_and(|x| x == "yaml") {
                    out.push(p);
                }
            }
        }
        fn described(v: &serde_yaml::Value, out: &mut Vec<String>) {
            match v {
                serde_yaml::Value::Mapping(m) => {
                    for (k, x) in m {
                        match (k.as_str(), x.as_str()) {
                            (Some("description" | "means" | "rationale" | "reason" | "note"), Some(t)) => out.push(t.to_string()),
                            _ => described(x, out),
                        }
                    }
                }
                serde_yaml::Value::Sequence(a) => a.iter().for_each(|x| described(x, out)),
                _ => {}
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let (mut read, mut taken) = (0, Vec::new());
        for top in ["packs", "examples", "templates"] {
            let mut found = Vec::new();
            files(&root.join(top), &mut found);
            for f in found {
                let Ok(v) = serde_yaml::from_str::<serde_yaml::Value>(&std::fs::read_to_string(&f).unwrap()) else { continue };
                let mut said = Vec::new();
                described(&v, &mut said);
                read += said.len();
                taken.extend(said.iter().flat_map(|t| tables_named(t)).map(|t| format!("{}: {}", f.strip_prefix(root).unwrap().display(), t)));
            }
            for d in std::fs::read_dir(root.join(top)).unwrap().flatten().filter(|d| d.path().join("ontology.yaml").exists()) {
                let (ont, _) = crate::load_ontology(&d.path()).unwrap();
                assert!(all(&ont).is_empty(), "{}: {:?}", d.path().display(), all(&ont));
            }
        }
        println!("{} descriptions; tables read: {:#?}", read, taken);
        assert!(read > 500, "{}", read);
        assert_eq!(taken, Vec::<String>::new());
    }

    /// The systems a person's answer names, as `add_source` takes each.
    #[test]
    fn systems_a_person_names() {
        let said = |t: &str| systems_in(t).into_iter().map(|(n, k)| format!("{}={}", n, k)).collect::<Vec<_>>().join(" ");
        for (text, systems) in [
            ("SAP and a SQL Server database", "SAP=sap SQL Server=sqlserver"),
            ("MongoDB and SharePoint", "MongoDB=mongodb SharePoint=sharepoint"),
            ("Oracle, tables TMS.SHIPMENTS and TMS.LOADS", "Oracle=oracle"),
            ("Snowflake and a Google Sheet", "Snowflake=snowflake Google Sheets=google_sheets"),
            ("our orders are in postgres, budgets in excel, and we use snowflake for ads", "Postgres=postgres Excel=excel Snowflake=snowflake"),
            ("Excel on OneDrive; SAP S/4HANA; MongoDB Atlas; Azure Synapse; PostgreSQL 15", "Excel on OneDrive=excel SAP=sap MongoDB=mongodb Azure Synapse=synapse PostgreSQL=postgres"),
            ("Shopify, Meta Ads, Google Ads, GA4, Klaviyo and HubSpot", "Shopify=shopify Meta Ads=meta_ads Google Ads=google_ads Google Analytics=google_analytics Klaviyo=klaviyo HubSpot=hubspot"),
            ("The numbers MCP, the Shopify MCP and Stripe", "numbers MCP=mcp Shopify MCP=mcp Stripe=stripe"),
            ("An MCP server of theirs", "MCP server=mcp"),
            ("BigQuery, BigQuery and big query", "BigQuery=bigquery"),
            // nothing named
            ("An app, or another MCP", ""),
            ("Games at Oracle Park, and members of Excel Fitness", ""),
            ("We excel at service. The notion of value. A red stripe. Dr. Athena Kit", ""),
            ("Not in Snowflake; we don't use Salesforce, and moved off Redshift", ""),
            ("Tables stripe.charges and shopify_orders", ""),
            ("Nothing yet", ""),
        ] {
            assert_eq!(said(text), systems, "{}", text);
        }
    }

    /// A7: a list of sources can go only once every store and every table it names is recorded. Everything it names is in
    /// one of the two lists, never in neither.
    #[test]
    fn what_a_note_says_that_nothing_else_does() {
        let audit = ("types/a.yaml", "entity: SourceAudit\nproperties: { audit_id: { type: string, key: true }, connections: string, destination_dataset: string, tables: string }\ninstances:\n  - { audit_id: a1, connections: \"Shopify, into BigQuery\", destination_dataset: globex_dw, tables: \"globex_dw.orders, globex_dw.ads_daily, stock_counts\" }\n");
        let of = |more: &[(&str, &str)]| {
            let mut f = vec![TOP, audit];
            f.extend_from_slice(more);
            let ont = ontology_of(&f);
            let n = all(&ont).remove(0);
            let warned = crate::validate::validate(&ont).diags.iter().any(|d| d.code == "W199");
            assert_ne!(warned, n.covered);
            let (yes, no) = (&n.recorded, &n.left);
            assert_eq!(yes.len() + no.len(), 6, "{:?} {:?}", yes, no);
            (n.covered, yes.join(", "), no.join(", "), n.tables_left().join(", "))
        };
        let t = |a: bool, b: &str, c: &str, d: &str| (a, b.to_string(), c.to_string(), d.to_string());
        assert_eq!(of(&[]), t(false, "", "BigQuery, globex_dw.orders, globex_dw.ads_daily, stock_counts, globex_dw, Shopify", "globex_dw.orders, globex_dw.ads_daily, stock_counts"));
        // a bare source holds none of the tables: the note is not over (the review's case), and says what is left
        let wh = ("sources/w.yaml", "connection: globex_warehouse\nkind: bigquery\n");
        let bare = ontology_of(&[TOP, audit, wh]);
        assert!(all(&bare)[0].words(&bare).contains(": this space has 1 source, and no source or connected entity says `globex_dw.orders`, `globex_dw.ads_daily`, `stock_counts` and 2 more. Each system"), "{}", all(&bare)[0].words(&bare));
        assert_eq!(of(&[wh]), t(false, "BigQuery", "globex_dw.orders, globex_dw.ads_daily, stock_counts, globex_dw, Shopify", "globex_dw.orders, globex_dw.ads_daily, stock_counts"));
        // a binding, by its whole name in any case or the part after the dataset, or a source's own words
        let bind = |n: &str, t: &str| format!("entity: {}\nproperties: {{ id: {{ type: string, key: true }} }}\nsource: {{ connection: globex_warehouse, table: {} }}\n", n, t);
        let (o, s) = (bind("Order", "GLOBEX_DW.Orders"), bind("StockCount", "globex_dw.stock_counts"));
        let two = [wh, ("types/o.yaml", o.as_str()), ("types/s.yaml", s.as_str())];
        assert_eq!(of(&two), t(false, "BigQuery, globex_dw.orders, stock_counts, globex_dw", "globex_dw.ads_daily, Shopify", "globex_dw.ads_daily"));
        let ads = ("sources/w.yaml", "connection: globex_warehouse\nkind: bigquery\ndescription: Shopify lands here every night; the ads are in globex_dw.ads_daily, not connected yet.\n");
        assert_eq!(of(&[ads, two[1], two[2]]), t(true, "BigQuery, globex_dw.orders, globex_dw.ads_daily, stock_counts, globex_dw, Shopify", "", ""));
        // a table of another dataset is another table, and a retired or private entity's binding is none anybody reads
        let other = bind("Order", "old_dw.orders");
        assert!(of(&[wh, ("types/o.yaml", &other)]).3.starts_with("globex_dw.orders"));
        let short = bind("Order", "orders");
        assert!(!of(&[("sources/w.yaml", "connection: globex_warehouse\nkind: bigquery\ndataset: globex_dw\n"), ("types/o.yaml", &short)]).3.contains("globex_dw.orders"));
        assert!(of(&[("sources/w.yaml", "connection: globex_warehouse\nkind: bigquery\ndataset: old_dw\n"), ("types/o.yaml", &short)]).3.contains("globex_dw.orders"));
        for hidden in ["private: true\n", "retired: { since: 2026-12-01 }\n"] {
            assert!(of(&[wh, ("types/o.yaml", &format!("{}{}", o, hidden))]).3.contains("globex_dw.orders"), "{}", hidden);
        }
    }

    /// The table an entity's own description writes out under the entity's name, with no word before it that says table.
    #[test]
    fn an_entitys_own_table() {
        assert_eq!(own_table_in("One booked visit (BOOKINGS.APPOINTMENTS), kept for ACME.OTHER_THINGS too.", "Appointment").as_deref(), Some("BOOKINGS.APPOINTMENTS"));
        assert_eq!(own_table_in("One shop, on globex.store", "Store"), None);
        assert_eq!(own_table_in("One order (shop.orders or old.orders)", "Order"), None);
    }

    /// Ordinary business entities, each with one such word or two, say nothing.
    #[test]
    fn ordinary_entities_are_left_alone() {
        for (what, text) in [
            ("a trip", "entity: Trip\nproperties: { id: { type: string, key: true }, source: string, destination: string, connections: string }\ninstances:\n  - { id: t1, source: Reno, destination: Austin, connections: Denver }\n"),
            ("a paid tool", "entity: SoftwareTool\nproperties: { name: { type: string, key: true }, monthly_cost: number, owner: string }\ninstances:\n  - { name: BigQuery, monthly_cost: 40, owner: Data }\n  - { name: Snowflake, monthly_cost: 90, owner: Data }\n"),
            ("an app's events", "entity: SubscriptionMirror\ndescription: >\n  Your app's own copy of a subscription, kept in its database by webhooks (customer.subscription.created, invoice.paid,\n  invoice.payment_failed). Add a `source:` naming your table and its columns.\nproperties: { id: { type: string, key: true } }\n"),
            ("a website", "entity: Website\ndescription: A shop's address, like shop.globex_store.com or docs.example.com\nproperties: { url: { type: string, key: true } }\n"),
            ("a connector the business sells", "entity: Connector\nproperties: { name: { type: string, key: true }, status: string }\ninstances:\n  - { name: BigQuery, status: live }\n"),
        ] {
            assert!(notes(&[("types/x.yaml", text)]).is_empty(), "{} was called a note of sources: {:?}", what, notes(&[("types/x.yaml", text)]));
        }
        // a bound entity says where its rows live already
        assert!(notes(&[("sources/w.yaml", "connection: wh\nkind: bigquery\n"), ("types/a.yaml", "entity: SourceAudit\nproperties: { id: { type: string, key: true }, dataset: string, connections: string, source_system: string }\nsource: { connection: wh, table: ops.source_audit }\n")]).is_empty());
    }
}
