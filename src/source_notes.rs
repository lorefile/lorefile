//! W199 (0.4.38, item 6): where a business's data lives, written as a note. An AI that is told "their ads are in
//! BigQuery and revenue is in a sheet" often saves an entity called `SourceAudit` whose row lists the connections and
//! the dataset as text. The space then has no source at all, nothing can be connected, and no check says so. The same
//! facts belong in sources (`add_source`) and bindings (`set_source`), which every other part of Lorefile reads.
//!
//! It goes by evidence, not by one field name: a row that names a data store or writes a table's path, fields named for
//! where data lives, a name that says it is a list of sources. An ordinary business entity has one of these at most (a
//! trip's destination, a study's dataset, a lead's source, the tools a company pays for), so one alone never speaks.

use crate::ontology::Ontology;
use crate::schema::TypeDef;
use std::sync::OnceLock;

/// What an entity keeps as a note.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub entity: String,
    pub file: String,
    /// The data stores it names, as a source's `kind` says each: `bigquery`, `google_sheets`.
    pub stores: Vec<&'static str>,
    /// The tables it writes out: `globex_dw.ads_insights`.
    pub tables: Vec<String>,
    /// Its fields named for where data lives.
    pub fields: Vec<String>,
    /// Only its description says so: its own rows' table, most likely, and not a list of sources.
    pub in_words: bool,
    /// The space's sources say it already: each store it names has a source, or each table it writes out is connected. A
    /// second copy is then something to take out (a next step), never a warning.
    pub covered: bool,
}

/// The most rows of an entity that are read, and the most tables a note quotes.
const ROWS: usize = 200;
const TABLES: usize = 5;
/// How much evidence makes a note of sources, and what each piece is worth.
const ENOUGH: usize = 5;

/// Fields that say where data lives and nothing else (2 points each), and ones that say it beside another (1).
const STRONG: &[&str] = &[
    "dataset", "datasets", "destination_dataset", "destination_table", "destination_tables", "target_dataset", "target_table", "connections", "connection_name", "connection_id", "data_source", "data_sources", "source_system", "source_systems", "source_table", "source_tables", "table_name", "table_names", "full_table_name", "schema_name", "database_name",
    "spreadsheet", "spreadsheets", "spreadsheet_id", "spreadsheet_url", "sheet_id", "sheet_url", "sheet_name", "bigquery_project", "gcp_project", "sync_frequency", "sync_schedule", "warehouse_tables", "bigquery_dataset", "bigquery_table",
];
const WEAK: &[&str] = &["source", "sources", "system", "systems", "table", "tables", "schema", "connection", "connector", "connectors", "warehouse", "database", "destination", "platform", "platforms", "sheet", "tab", "project", "pipeline", "etl", "refresh", "refresh_frequency", "last_synced", "last_sync", "sync_status", "freshness"];

/// Two words of an entity's name, side by side, that say it lists sources (2 points).
const NAMES: &[(&str, &str)] = &[
    ("source", "audit"), ("source", "inventory"), ("source", "catalog"), ("source", "catalogue"), ("source", "list"), ("source", "map"), ("source", "mapping"), ("source", "register"), ("source", "registry"), ("source", "summary"), ("source", "status"), ("source", "system"), ("source", "note"), ("source", "overview"),
    ("data", "source"), ("data", "audit"), ("data", "connection"), ("data", "connector"), ("data", "inventory"), ("data", "pipeline"), ("data", "location"), ("data", "destination"), ("connection", "audit"), ("connector", "audit"), ("connection", "inventory"), ("connector", "inventory"), ("integration", "audit"), ("table", "mapping"), ("table", "inventory"), ("table", "catalog"), ("warehouse", "table"), ("dataset", "audit"),
];

/// A data store by the words a person uses, with the `kind` a source takes. Only where rows are kept or copied from, never
/// an ad platform or an app a business sells through: those are ordinary values of ordinary rows.
const STORES: &[(&str, &str)] = &[
    ("bigquery", "bigquery"), ("big query", "bigquery"), ("snowflake", "snowflake"), ("redshift", "redshift"), ("databricks", "databricks"), ("postgres", "postgres"), ("postgresql", "postgres"), ("mysql", "mysql"),
    ("google sheet", "google_sheets"), ("google sheets", "google_sheets"), ("gsheet", "google_sheets"), ("gsheets", "google_sheets"), ("spreadsheet", "google_sheets"), ("fivetran", "fivetran"), ("airbyte", "airbyte"),
];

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

/// The data stores a text names.
pub(crate) fn stores_in(text: &str) -> Vec<&'static str> {
    let t = format!(" {} ", text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let mut out: Vec<&'static str> = Vec::new();
    for (w, kind) in STORES {
        if t.contains(&format!(" {} ", w)) && !out.contains(kind) {
            out.push(kind);
        }
    }
    out
}

/// The tables a text writes out: `globex-data.ads.insights`, `globex_dw.ads_insights`. Two or three parts, at least one
/// with an underscore or three in all, never a website, a file or a version.
fn tables_in(text: &str) -> Vec<String> {
    dotted(text, |parts| parts.len() == 3 || parts.iter().any(|p| p.contains('_')))
}

fn dotted(text: &str, reads: impl Fn(&[&str]) -> bool) -> Vec<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"[A-Za-z][A-Za-z0-9_-]*(?:\.[A-Za-z_][A-Za-z0-9_]*){1,2}").unwrap());
    const NOT: &[&str] = &["com", "org", "net", "io", "dev", "co", "ai", "app", "example", "csv", "xlsx", "xls", "pdf", "json", "yaml", "yml", "md", "txt", "html", "js", "py", "sql", "parquet", "png", "jpg", "doc", "docx", "test", "uk", "eu", "us"];
    let mut out: Vec<String> = Vec::new();
    for m in re.find_iter(text) {
        // part of an address, an email or a longer path
        let before = text[..m.start()].chars().next_back();
        let after = text[m.end()..].chars().next();
        if before.is_some_and(|c| matches!(c, '@' | '/' | '.' | ':' | '{')) || after.is_some_and(|c| matches!(c, '@' | '/' | '}')) {
            continue;
        }
        let parts: Vec<&str> = m.as_str().split('.').collect();
        let last = parts[parts.len() - 1].to_lowercase();
        if NOT.contains(&last.as_str()) || !reads(&parts) {
            continue;
        }
        let t = m.as_str().to_string();
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// The tables a description says its rows are in: one that follows a word which says so ("the BigQuery table `a.b_c`",
/// "from a.b_c"), and the ones listed right after it. A list of an app's events (`invoice.payment_failed`) follows none.
fn tables_said_in(text: &str) -> Vec<String> {
    const LEADS: &[&str] = &["in", "from", "table", "tables", "dataset", "view", "is", "are", "to", "called", "named", "bigquery", "snowflake", "redshift", "databricks", "postgres", "postgresql", "mysql"];
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    for t in tables_in(text) {
        let Some(i) = text[at..].find(&t).map(|i| at + i) else { continue };
        let before = text[..i].trim_end_matches(['`', '"', '\'', ' ', ':', '\n']);
        let word = before.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
        // directly after the last one taken: "a.b_c, a.d_e and a.f_g"
        let next = !out.is_empty() && text[at..i].split(|c: char| !c.is_alphanumeric()).all(|w| w.is_empty() || w == "and" || w == "or");
        if next || (LEADS.contains(&word.as_str()) && before.ends_with(|c: char| c.is_alphanumeric())) {
            at = i + t.len();
            out.push(t);
        }
    }
    out
}

/// The tables a source's own description names, as a person writes them there: `ads.meta_insights`, "tab promos".
pub(crate) fn tables_named(text: &str) -> Vec<String> {
    static TAB: OnceLock<regex::Regex> = OnceLock::new();
    let tab = TAB.get_or_init(|| regex::Regex::new(r#"(?i)\b(?:tab|table)\s+["'`“]?([A-Za-z][A-Za-z0-9_]*)\b"#).unwrap());
    const NOT: &[&str] = &["is", "are", "was", "of", "for", "that", "which", "with", "in", "on", "and", "or", "per", "holds", "called", "named", "names", "name", "has", "each", "to", "by", "from", "we", "they", "it", "a", "the", "one", "not", "yet"];
    // a source's own words are about its tables, so `shop.orders` is one there
    let mut out: Vec<(usize, String)> = dotted(text, |parts| parts.iter().all(|p| p.len() > 2)).into_iter().map(|t| (text.find(&t).unwrap_or(0), t)).collect();
    for c in tab.captures_iter(text) {
        let Some(m) = c.get(1).filter(|m| !NOT.contains(&m.as_str().to_lowercase().as_str())) else { continue };
        // the first part of a longer name is that name's; a full stop only ends the sentence
        let longer = text[m.end()..].strip_prefix('.').and_then(|r| r.chars().next()).is_some_and(|c| c.is_alphanumeric() || c == '_');
        if !longer && !out.iter().any(|(_, t)| t == m.as_str()) {
            out.push((m.start(), m.as_str().to_string()));
        }
    }
    out.sort();
    out.into_iter().map(|(_, t)| t).collect()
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

/// The note one entity keeps, when it keeps one. `known`: the tables the space's own entities are bound to, lower case.
fn note_of(ont: &Ontology, t: &TypeDef, known: &std::collections::HashSet<String>) -> Option<Note> {
    let mut n = Note { entity: t.name.clone(), file: t.file.clone(), ..Default::default() };
    let mut points = 0;
    let mut strong = 0;
    for (f, _) in t.local_properties() {
        let low = f.to_lowercase();
        if STRONG.contains(&low.as_str()) {
            strong += 1;
            points += 2;
            n.fields.push(f.clone());
        } else if WEAK.contains(&low.as_str()) {
            points += 1;
            n.fields.push(f.clone());
        }
    }
    let ws = words(&t.name);
    let named = ws.windows(2).any(|w| NAMES.iter().any(|(a, b)| *a == w[0] && *b == w[1]));
    if named {
        points += 2;
    }
    // a personal or restricted field's value is quoted nowhere
    let masked: Vec<String> = t.masked_fields().iter().map(|f| f.to_lowercase()).collect();
    let mut said: Vec<String> = Vec::new();
    for row in t.instances.iter().take(ROWS) {
        row.iter().filter(|(f, _)| !masked.contains(&f.to_lowercase()) && f.as_str() != "decided").for_each(|(_, v)| texts(v, &mut said));
    }
    for s in &said {
        for k in stores_in(s) {
            if !n.stores.contains(&k) {
                n.stores.push(k);
            }
        }
        for x in tables_in(s) {
            if !n.tables.contains(&x) {
                n.tables.push(x);
            }
        }
    }
    if !n.stores.is_empty() {
        points += 3;
    }
    if !n.tables.is_empty() {
        points += 4;
    }
    let evidence = named || !n.stores.is_empty() || !n.tables.is_empty() || strong >= 3;
    if evidence && points >= ENOUGH && (!n.fields.is_empty() || named) {
        n.covered = !ont.sources.is_empty() && if n.stores.is_empty() { !n.tables.is_empty() && n.tables.iter().all(|x| known.contains(&x.to_lowercase())) } else { n.missing(ont).is_empty() };
        n.tables.truncate(TABLES);
        return Some(n);
    }
    // its description names the table its rows are in, and no binding does
    if t.instances.is_empty() {
        let about = t.description.clone();
        let tables: Vec<String> = tables_said_in(&about).into_iter().filter(|x| !ont.types.contains_key(x.split('.').next().unwrap_or("")) && !known.contains(&x.to_lowercase())).collect();
        let stores = stores_in(&about);
        let low = about.to_lowercase();
        if !tables.is_empty() && (!stores.is_empty() || low.contains("table") || low.contains("dataset")) {
            return Some(Note { tables: tables.into_iter().take(TABLES).collect(), stores, fields: Vec::new(), in_words: true, ..n });
        }
    }
    None
}

/// Every entity of the space's own, in use and not private, that keeps where data lives as a note.
pub fn all(ont: &Ontology) -> Vec<Note> {
    let set = crate::private::PrivateSet::of(ont);
    let known: std::collections::HashSet<String> = ont.types.values().filter_map(|t| t.source.as_ref()).map(|s| s.table.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
    ont.types.values().filter(|t| crate::validate::live(t) && !t.file.starts_with("uses/") && unbound(t) && !set.is_private(crate::private::Kind::Entity, &t.name)).filter_map(|t| note_of(ont, t, &known)).collect()
}

impl Note {
    /// The stores it names that the space has no source of, as `add_source` takes each.
    pub fn missing(&self, ont: &Ontology) -> Vec<&'static str> {
        self.stores.iter().copied().filter(|k| !ont.sources.values().any(|s| s.kind.trim().replace([' ', '-'], "_").eq_ignore_ascii_case(k))).collect()
    }

    /// W199's words, for a person too: what was saved as a note, and that nothing reads it. The exact calls are its fix
    /// (`validate::fix_for`) and the save's next step (`advice`).
    pub fn words(&self, ont: &Ontology) -> String {
        let stores = self.stores.iter().map(|k| crate::changelist::system_words(k)).collect::<Vec<_>>();
        let quoted = self.tables.iter().take(3).map(|t| format!("`{}`", t)).collect::<Vec<_>>();
        if self.in_words {
            return format!("{}'s description says its rows are in {}, and it is not connected to that table, so nothing here can find them", self.entity, quoted.join(", "));
        }
        let what = match (stores.is_empty(), quoted.is_empty()) {
            (false, false) => format!(" ({}; {})", stores.join(", "), quoted.join(", ")),
            (false, true) => format!(" ({})", stores.join(", ")),
            (true, false) => format!(" ({})", quoted.join(", ")),
            (true, true) => format!(" ({})", self.fields.iter().map(|f| format!("`{}`", f)).collect::<Vec<_>>().join(", ")),
        };
        let have = if ont.sources.is_empty() { "this space has no source".to_string() } else { format!("this space has {}", crate::review::plural(ont.sources.len(), "source")) };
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
        assert_eq!(w[0].message, "SourceAudit keeps where data lives as a note (BigQuery, Google Sheets), and no check, search or query reads a note: this space has no source. Each system belongs in a source, and each entity is connected to its table there");
        assert!(crate::validate::fix_for(&w[0]).unwrap().contains("add_source"));
        assert!(crate::validate::agent_fixes(&w[0]));
    }

    #[test]
    fn tables_written_in_rows_or_in_a_description_are_caught() {
        let n = notes(&[("types/a.yaml", "entity: TableNote\nproperties: { id: { type: string, key: true }, tables: string }\ninstances:\n  - { id: x, tables: \"globex-data.ads.insights and globex_dw.daily_orders\" }\n")]);
        assert_eq!((n.len(), n[0].tables.clone()), (1, vec!["globex-data.ads.insights".to_string(), "globex_dw.daily_orders".to_string()]));
        let n = notes(&[("types/o.yaml", "entity: Order\ndescription: One order, from the BigQuery table globex_dw.orders.\nproperties: { id: { type: string, key: true }, total: number }\n")]);
        assert!(n.len() == 1 && n[0].in_words, "{:?}", n);
    }

    /// Tables as a person writes them in a source's description.
    #[test]
    fn tables_a_description_names() {
        assert_eq!(tables_named("Globex's warehouse: ads.meta_insights (one row per ad per day) and shop.orders. No access yet."), ["ads.meta_insights", "shop.orders"]);
        assert_eq!(tables_named("The promo calendar sheet, tab \"promos\"; each tab is one month"), ["promos"]);
        assert_eq!(tables_named("One table per market, from the shop"), Vec::<String>::new());
    }

    /// Ordinary business entities, each with one such word or two, say nothing.
    #[test]
    fn ordinary_entities_are_left_alone() {
        for (what, text) in [
            ("a trip", "entity: Trip\nproperties: { id: { type: string, key: true }, source: string, destination: string, connections: string }\ninstances:\n  - { id: t1, source: Reno, destination: Austin, connections: Denver }\n"),
            ("a lead", "entity: Lead\nproperties: { email: { type: string, key: true }, source: string, platform: string }\ninstances:\n  - { email: a, source: google, platform: Meta }\n"),
            ("a study", "entity: ResearchStudy\nproperties: { id: { type: string, key: true }, dataset: string, source: string }\ninstances:\n  - { id: s1, dataset: NHANES, source: CDC }\n"),
            ("a paid tool", "entity: SoftwareTool\nproperties: { name: { type: string, key: true }, monthly_cost: number, owner: string }\ninstances:\n  - { name: BigQuery, monthly_cost: 40, owner: Data }\n  - { name: Snowflake, monthly_cost: 90, owner: Data }\n"),
            ("a stock room", "entity: WarehouseInventory\nproperties: { sku: { type: string, key: true }, warehouse: string, quantity: integer }\ninstances:\n  - { sku: A1, warehouse: Reno, quantity: 4 }\n"),
            ("an app's events", "entity: SubscriptionMirror\ndescription: >\n  Your app's own copy of a subscription, kept in its database by webhooks (customer.subscription.created, invoice.paid,\n  invoice.payment_failed). Add a `source:` naming your table and its columns.\nproperties: { id: { type: string, key: true } }\n"),
            ("a website", "entity: Website\ndescription: A shop's address, like shop.globex_store.com or docs.example.com\nproperties: { url: { type: string, key: true } }\n"),
            ("a connector the business sells", "entity: Connector\nproperties: { name: { type: string, key: true }, status: string }\ninstances:\n  - { name: BigQuery, status: live }\n"),
            ("a restaurant", "entity: Booking\nproperties: { id: { type: string, key: true }, table: string, platform: string }\n"),
        ] {
            assert!(notes(&[("types/x.yaml", text)]).is_empty(), "{} was called a note of sources: {:?}", what, notes(&[("types/x.yaml", text)]));
        }
        // a bound entity says where its rows live already
        assert!(notes(&[("sources/w.yaml", "connection: wh\nkind: bigquery\n"), ("types/a.yaml", "entity: SourceAudit\nproperties: { id: { type: string, key: true }, dataset: string, connections: string, source_system: string }\nsource: { connection: wh, table: ops.source_audit }\n")]).is_empty());
    }
}
