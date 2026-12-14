//! The home page and the Map: one picture of a space (specs/2026-11-27-home-plane.md).
//!
//! `GET /api/plane` answers with everything both views draw: each entity with its traffic
//! light and the reasons for it in words, how important it is and why, a glyph guessed from
//! its name, the metrics that count it and the fields they use, the sources underneath, the
//! agents above, and the waiting proposals as ghosts. Fields stay lazy (`/api/describe`).
//!
//! Never a row value and never a metric's value: names, words and grades only.

use crate::ontology::{Listed, Ontology};
use crate::proposals::Proposal;
use crate::review::{self, words};
use crate::schema::{Grade, MetricDef, MetricSource};
use crate::trust::{self, Kind as TKind};
use crate::validate::{Diag, Level, Report};
use regex::Regex;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

/// A regex compiled once (the patterns here are fixed; compiling one per call cost more than
/// the matching).
fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

// ---------------------------------------------------------------------------
// Lights
// ---------------------------------------------------------------------------

/// A traffic light. `None` is no badge: nothing to fix, and nobody has graded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Light {
    None,
    Green,
    Amber,
    Red,
}

impl Light {
    pub fn word(self) -> &'static str {
        match self {
            Light::None => "none",
            Light::Green => "green",
            Light::Amber => "amber",
            Light::Red => "red",
        }
    }

    /// The light a word names, as the plane writes it; anything else is no badge.
    pub fn parse(s: &str) -> Light {
        match s {
            "green" => Light::Green,
            "amber" => Light::Amber,
            "red" => Light::Red,
            _ => Light::None,
        }
    }
}

/// Why something has its light, in words a person reads in the card and the list.
#[derive(Debug, Clone)]
pub struct Reason {
    pub light: Light,
    /// Where it came from when it rolled up: "metric promo_sale_revenue".
    pub from: Option<String>,
    pub code: String,
    pub text: String,
    /// The one-field fix the card offers (Decision 22), as the op the page sends.
    pub fix: Option<Json>,
    /// A waiting proposal's id, for the card's Review button.
    pub review: Option<String>,
}

impl Reason {
    fn new(light: Light, code: &str, text: impl Into<String>) -> Reason {
        Reason { light, from: None, code: code.to_string(), text: text.into(), fix: None, review: None }
    }
    fn fix(mut self, fix: Json) -> Reason {
        self.fix = Some(fix);
        self
    }
    fn to_json(&self) -> Json {
        let mut j = json!({ "light": self.light.word(), "code": self.code, "text": self.text });
        if let Some(f) = &self.from {
            j["from"] = json!(f);
        }
        if let Some(f) = &self.fix {
            j["fix"] = f.clone();
        }
        if let Some(r) = &self.review {
            j["review"] = json!(r);
        }
        j
    }
}

/// The worst light among the reasons; `base` (green or none) when there are none.
pub fn light_of(reasons: &[Reason], base: Light) -> Light {
    reasons.iter().map(|r| r.light).max().map(|l| l.max(base)).unwrap_or(base)
}

/// A message for people, without the backticks it was written with.
fn clean(msg: &str) -> String {
    msg.replace('`', "")
}

/// "ChatGPT" or "an agent", from a trust record's or a proposal's `by` / `via`.
fn agent_words(by: &str) -> String {
    let a = review::agent_name(by);
    if a == "An agent" {
        "an agent".into()
    } else {
        a
    }
}

/// The reasons a grade gives: unverified (proposed) or changed since a person graded it.
fn grade_reasons(ont: &Ontology, k: TKind, name: &str) -> Vec<Reason> {
    let st = ont.grade_of(k, name);
    let Some(r) = &st.record else { return vec![] };
    if st.changed {
        return vec![Reason::new(Light::Amber, "W113", format!("changed since {} {} it on {}", trust::who_said(&r.by), r.grade.word(), trust::short_date(&r.at)))];
    }
    if r.grade == Grade::Proposed && trust::imported_by_person(r) {
        return vec![Reason::new(Light::Amber, "proposed", format!("unverified: imported by {} on {}, not yet reviewed", trust::who_said(&r.by), trust::short_date(&r.at)))];
    }
    if r.grade == Grade::Proposed {
        return vec![Reason::new(Light::Amber, "proposed", format!("unverified: {} proposed it on {}, no person has looked", agent_words(&r.by), trust::short_date(&r.at)))];
    }
    vec![]
}

/// Accepted or checked, and not changed since: a person stands behind it.
fn stands_behind(ont: &Ontology, k: TKind, name: &str) -> bool {
    let st = ont.grade_of(k, name);
    !st.changed && matches!(st.grade, Some(Grade::Accepted) | Some(Grade::Checked))
}

/// One diagnostic as a reason, in the review screen's words where it has them.
fn diag_reason(d: &Diag, ont: &Ontology) -> Option<Reason> {
    let subj = d.subject.as_ref()?;
    if d.level == Level::Error {
        return Some(Reason::new(Light::Red, d.code, clean(&d.message)));
    }
    let n = subj.name.as_str();
    Some(match (d.code, subj.kind) {
        // W113 is said from the grade itself (who and when), not from the message
        ("W113", _) | ("W114", _) => return None,
        // spellings and areas that don't add up are tidiness, not a risk to answers: they light nothing
        ("W119", _) | ("W120", _) | ("W121", _) => return None,
        ("W109", "metric") => Reason::new(Light::Amber, "W109", "no owner. Who decides what it means?").fix(json!({ "op": "set_metric", "metric": n, "field": "owner" })),
        ("W101", "entity") => Reason::new(Light::Amber, "W101", "no description: agents have only its name to go on").fix(json!({ "op": "set_type_description", "type": n, "field": "description" })),
        ("W101", "metric") => Reason::new(Light::Amber, "W101", "no description: agents have only its name to go on").fix(json!({ "op": "set_metric", "metric": n, "field": "description" })),
        ("W103", _) => Reason::new(Light::Amber, "W103", "no field says which row is which"),
        ("W105", _) => {
            let field = d.message.split('`').nth(1).and_then(|f| f.split('.').nth(1)).unwrap_or("a field");
            Reason::new(Light::Amber, "W105", format!("{} is \"one of\" but lists no values", field))
        }
        ("W106", _) => {
            let path = d.message.rsplit(" at ").next().unwrap_or("its file");
            let file = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
            Reason::new(Light::Amber, "W106", format!("Lorefile can't find {}", file))
        }
        ("W102", _) => Reason::new(Light::Amber, "W102", "stops actions but doesn't say why"),
        // never checked: no action's check runs it (screen-gaps batch 2)
        ("W127", _) => Reason::new(Light::Amber, "W127", "no action's check runs it"),
        // said twice: a person may say the two are different on purpose, right on the card
        ("W115", _) | ("W116", _) | ("W117", _) if d.pair.is_some() => {
            let p = d.pair.as_ref().unwrap();
            Reason::new(Light::Amber, d.code, clean(&d.message)).fix(json!({ "op": "distinct", "a": p[0], "b": p[1] }))
        }
        (_, "entity") | (_, "metric") | (_, "guardrail") | (_, "source") => Reason::new(Light::Amber, d.code, clean(&d.message)),
        _ => {
            let _ = ont;
            return None;
        }
    })
}

// ---------------------------------------------------------------------------
// Icons (Part 5)
// ---------------------------------------------------------------------------

/// The glyph table, in order: the first row with a matching word wins.
const ICONS: [(&str, &[&str]); 16] = [
    ("receipt", &["order", "sale", "sales", "invoice", "payment", "transaction", "purchase", "checkout", "refund", "charge"]),
    ("person", &["customer", "user", "member", "contact", "person", "lead", "buyer", "shopper", "subscriber", "patient", "student"]),
    ("people", &["team", "employee", "staff", "agent_group", "owner_group"]),
    ("building", &["company", "organization", "organisation", "org", "account", "vendor", "supplier", "carrier", "partner", "merchant", "brand"]),
    ("box", &["product", "item", "sku", "variant", "inventory", "stock", "part", "material"]),
    ("tag", &["promo", "promotion", "coupon", "discount", "offer", "price", "pricing", "tier", "plan"]),
    ("megaphone", &["campaign", "ad", "ads", "creative", "channel", "audience"]),
    ("truck", &["shipment", "parcel", "delivery", "package", "fulfilment", "fulfillment", "route"]),
    ("pin", &["warehouse", "location", "store", "region", "site", "address", "country", "city", "zone"]),
    ("calendar", &["date", "day", "week", "month", "period", "calendar", "season", "event_date"]),
    ("bolt", &["event", "session", "visit", "click", "pageview", "impression", "signal"]),
    ("repeat", &["subscription", "renewal", "contract", "membership"]),
    ("chat", &["ticket", "case", "issue", "conversation", "message", "review", "feedback"]),
    ("chart", &["metric", "kpi", "score", "forecast", "budget", "target"]),
    ("document", &["file", "document", "report", "export", "upload", "sheet"]),
    ("link", &["relationship", "mapping", "assignment", "association"]),
];

/// An entity's glyph, guessed from the words of its name, then its source, else a cube; and why.
pub fn icon_for(name: &str, source_kind: Option<&str>) -> (&'static str, String) {
    let snake = crate::ontology::snake(name);
    let words: Vec<&str> = snake.split('_').filter(|w| !w.is_empty()).collect();
    for (icon, list) in ICONS {
        for w in list {
            let hit = if w.contains('_') {
                snake == *w || snake.starts_with(&format!("{}_", w)) || snake.ends_with(&format!("_{}", w)) || snake.contains(&format!("_{}_", w))
            } else {
                words.iter().any(|x| x == w || *x == format!("{}s", w))
            };
            if hit {
                return (icon, format!("name: {}", w));
            }
        }
    }
    match source_kind {
        Some(k) if k.eq_ignore_ascii_case("from_user") => ("document", "source: files people give agents".into()),
        _ => ("cube", "no word in its name matched".into()),
    }
}

/// A source's glyph by its kind.
pub fn source_icon(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "csv" | "parquet" => "sheet",
        "s3" => "bucket",
        "mcp" => "plug",
        "from_user" => "paperclip",
        "http" => "globe",
        _ => "cylinder",
    }
}

/// A place's icon by the kind of place it is (0.4.17), as the Sources list draws it: a place for
/// files, Markdown notes, a website, then the source's own kind.
fn place_icon(s: &crate::schema::SourceDef) -> &'static str {
    match crate::sources::place_of(s) {
        "files" => "paperclip",
        "notes" => "book",
        "websites" => "globe",
        _ => source_icon(&s.kind),
    }
}

/// What a source is, in a few words.
fn source_words(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "from_user" => "files people give agents",
        "mcp" => "agents fetch rows with tools",
        "csv" | "parquet" | "duckdb" => "readable here",
        "bigquery" | "snowflake" | "postgres" | "postgresql" => "agents fetch rows",
        "s3" => "files in a bucket",
        "http" => "an HTTP API",
        _ => "agents fetch rows",
    }
}

// ---------------------------------------------------------------------------
// Metrics and the entities they count
// ---------------------------------------------------------------------------

fn sources_of(m: &MetricDef) -> Vec<&MetricSource> {
    m.source.iter().chain(m.variants.iter().map(|v| &v.source)).collect()
}

/// The entities a metric counts: its source (and each variant's) matched on connection and
/// table (or tool) against each entity's source. SQL only, or no match: none.
pub fn metric_entities(m: &MetricDef, ont: &Ontology) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources_of(m) {
        // the entities bound to the same table (or, with no table, the same tool), in file order
        let bound: &[String] = if !s.table.is_empty() {
            ont.bound_to_table(&s.connection, &s.table)
        } else if !s.tool.is_empty() {
            ont.bound_to_tool(&s.connection, &s.tool)
        } else {
            &[]
        };
        for t in bound {
            // over Sale's table with every equality of a `where` kind in its filter: the kind's
            let name = deepest_kind_for(ont, t, &s.filter);
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// The deepest `where` kind of `entity` whose every `field = value` appears among the filter's
/// AND-ed equalities, else the entity itself.
fn deepest_kind_for(ont: &Ontology, entity: &str, filter: &str) -> String {
    let kinds = ont.all_kinds_of(entity);
    if kinds.is_empty() || filter.trim().is_empty() {
        return entity.to_string();
    }
    static EQ: OnceLock<Regex> = OnceLock::new();
    static AND: OnceLock<Regex> = OnceLock::new();
    let eq = re(&EQ, r#"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*==?\s*['"]?([^'"]*?)['"]?\s*$"#);
    let and = re(&AND, r"(?i)\s+and\s+");
    let terms: Vec<(String, String)> = and.split(filter).filter_map(|p| eq.captures(p).map(|c| (c[1].to_lowercase(), c[2].to_lowercase()))).collect();
    let mut best = entity.to_string();
    let mut depth = 0;
    for k in kinds {
        let Some(t) = ont.types.get(&k) else { continue };
        if !t.is_where_kind() || t.rows_of.as_deref() != Some(entity) {
            continue;
        }
        let all = t.where_all.iter().all(|(f, vs)| vs.len() == 1 && terms.iter().any(|(tf, tv)| *tf == f.to_lowercase() && *tv == crate::ontology::yaml_words(&vs[0]).to_lowercase()));
        let d = ont.ancestors(&k).len();
        if all && d > depth {
            best = k;
            depth = d;
        }
    }
    best
}

const SQL_WORDS: [&str; 24] = ["sum", "count", "avg", "min", "max", "distinct", "and", "or", "not", "is", "in", "like", "between", "null", "true", "false", "case", "when", "then", "else", "end", "as", "coalesce", "round"];

/// The identifiers of an expression that are not SQL words, with quoted strings left out.
fn identifiers(expr: &str) -> Vec<String> {
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    static WORD: OnceLock<Regex> = OnceLock::new();
    let unquoted = re(&QUOTED, r#"'[^']*'|"[^"]*""#).replace_all(expr, " ").to_string();
    let mut out: Vec<String> = Vec::new();
    for m in re(&WORD, r"[A-Za-z_][A-Za-z0-9_]*").find_iter(&unquoted) {
        let w = m.as_str();
        if !SQL_WORDS.contains(&w.to_ascii_lowercase().as_str()) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// The fields a metric uses, each with how: "adds up" (its measure), "leaves out" or "keeps"
/// (its filter, in `filter_words`' direction). Only fields of the entities it counts.
pub fn metric_uses(m: &MetricDef, ont: &Ontology, entities: &[String]) -> Vec<(String, &'static str)> {
    let fields: Vec<&String> = entities.iter().filter_map(|e| ont.type_(e)).flat_map(|t| t.properties.keys()).collect();
    let mut out: Vec<(String, &'static str)> = Vec::new();
    static AND: OnceLock<Regex> = OnceLock::new();
    let and = re(&AND, r"(?i)\s+and\s+");
    let mut push = |f: String, how: &'static str| {
        if fields.iter().any(|x| **x == f) && !out.iter().any(|(o, _)| *o == f) {
            out.push((f, how));
        }
    };
    for s in sources_of(m) {
        let counting = s.measure.to_ascii_lowercase().contains("count");
        for f in identifiers(&s.measure) {
            push(f, if counting { "counts" } else { "adds up" });
        }
        let parts: Vec<&str> = and.split(&s.filter).collect();
        for part in parts.into_iter().filter(|p| !p.trim().is_empty()) {
            let how = match words::filter_words(part, "rows") {
                Some(w) if w.starts_with("leaving out") => "leaves out",
                _ => "keeps",
            };
            for f in identifiers(part) {
                push(f, how);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Importance (Part 3)
// ---------------------------------------------------------------------------

pub struct Signals {
    pub metrics: usize,
    /// How many entities are kinds of this one.
    pub kinds: usize,
    pub links: usize,
    pub light: Light,
    pub waiting: bool,
    pub has_data: bool,
    pub changed: bool,
}

/// The score, and why, in the words the card shows.
pub fn importance(s: &Signals) -> (i64, Vec<String>) {
    let mut score = 0;
    let mut why = Vec::new();
    if s.metrics > 0 {
        score += 4;
        why.push("counted by a metric (+4)".to_string());
    }
    if s.links > 0 {
        let n = s.links.min(6) as i64;
        score += n;
        why.push(format!("{} (+{})", review::plural(s.links, "link"), n));
    }
    match s.light {
        Light::Red => {
            score += 6;
            why.push("something is wrong (+6)".into());
        }
        Light::Amber => {
            score += 3;
            why.push("needs a look (+3)".into());
        }
        _ => {}
    }
    if s.waiting {
        score += 4;
        why.push("a waiting proposal changes it (+4)".into());
    }
    if s.kinds > 0 {
        let n = s.kinds.min(3) as i64;
        score += n;
        why.push(format!("has {} (+{})", review::plural(s.kinds, "kind"), n));
    }
    if s.has_data {
        score += 1;
        why.push("has data (+1)".into());
    }
    if s.changed {
        score += 2;
        why.push("changed this week (+2)".into());
    }
    (score, why)
}

// ---------------------------------------------------------------------------
// Agents (Decision 16)
// ---------------------------------------------------------------------------

/// The first letter or digit of a name, in capitals; "A" when it has none.
pub fn monogram(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "A".into())
}

/// A name shown as text, cut at 40 characters.
fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>().trim_end())
    } else {
        s.to_string()
    }
}

/// An agent that wrote here without an OAuth connection, named by its channel.
fn activity_agent(via: &str) -> Option<(String, String)> {
    // one agent whatever caller a person bound to it (" as Assistant", #68)
    let v = crate::mcp::split_via(via.trim()).0;
    if !v.starts_with("agent") || v.contains("connection \"") {
        return None;
    }
    // a named token (#43): `agent via MCP (token "nightly", made 5 Dec)` is "nightly (token)"; a
    // host's sign-in (#73): `agent via MCP (host "acme-sign-in")` is "acme-sign-in (host)"
    let named = |form: &str| v.strip_prefix(&format!("{} ({} \"", crate::mcp::VIA, form)).and_then(|r| r.split('"').next()).filter(|n| !n.trim().is_empty()).map(|n| format!("{} ({})", n.trim(), form));
    let name = match named("token").or_else(|| named("host")) {
        Some(n) => n,
        None if v.contains("via API") => "the page's tool runner".to_string(),
        None => "an agent (MCP)".to_string(),
    };
    Some((format!("activity:{}", v), name))
}

fn days_ago(at: &str, today: chrono::NaiveDate) -> Option<i64> {
    let d = chrono::NaiveDate::parse_from_str(at.get(..10)?, "%Y-%m-%d").ok()?;
    Some((today - d).num_days())
}

// ---------------------------------------------------------------------------
// The whole picture
// ---------------------------------------------------------------------------

/// The space as the page knows it.
pub struct SpaceInfo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub builtin: bool,
    pub editable: bool,
}

/// Everything `plane` reads. `ghost` gives a waiting proposal's graph and changes (cached by the server).
pub struct Input<'a> {
    pub ont: &'a Ontology,
    pub report: &'a Report,
    pub space: SpaceInfo<'a>,
    pub proposals: &'a [Proposal],
    pub activity: &'a [Json],
    /// OAuth connections (`connections_json`'s list); empty when OAuth is off.
    pub connections: &'a [Json],
    /// Files committed in the last 7 days, with the day (history on); `None` with history off.
    pub git_changed: Option<&'a HashMap<String, String>>,
    pub today: chrono::NaiveDate,
    pub version: String,
}

/// Who sent a waiting proposal, as the plane names it: the agent ("ChatGPT", "An agent"), or the
/// person whose own import it is (`lorefile import … --by Priya`: "Priya", or "a person"), never
/// "An agent". Its monogram, and whether it is a person's.
fn sender(via: &str) -> (String, String, bool) {
    if review::big::is_agent(via) {
        let a = review::agent_name(via);
        let m = monogram(&a);
        (a, m, false)
    } else {
        let who = trust::who_said(via);
        let m = if who == "a person" { "P".to_string() } else { monogram(&who) };
        (who, m, true)
    }
}

/// `{agent, monogram}` of a waiting proposal, and `by_person` for a person's own import.
fn sent_by(j: &mut Json, via: &str) {
    let (who, mono, person) = sender(via);
    j["agent"] = json!(who);
    j["monogram"] = json!(mono);
    if person {
        j["by_person"] = json!(true);
    }
}

/// The ghost of a waiting proposal: `review::graph` plus the kinds and names it changes. One whose
/// files no longer load against today's space (stale, or with errors it would add) has no ghost.
pub fn ghost(ont: &Ontology, report: &Report, p: &Proposal) -> Json {
    let cant = |why: String| {
        let mut j = json!({ "id": p.id, "error": why });
        sent_by(&mut j, &p.via);
        j
    };
    // ghosts only for proposals under 50 changes (readiness WP 10): a bundle or an import is never
    // compiled to be drawn, and one that turns out larger is not drawn either
    if review::big::large_by_shape(p) {
        return cant(format!("it is too large to draw here ({}): open its review", if p.kind == crate::bundle::IMPORT { "an import" } else { "a bundle" }));
    }
    match review::prepare(ont, p) {
        review::Prepared::Stale { why } => return cant(why),
        review::Prepared::Fresh { files, .. } | review::Prepared::Replayed { files, .. } => {
            let laid: Vec<(String, Option<String>)> = files.into_iter().map(|(f, t)| (f, Some(t))).collect();
            match review::overlay(&ont.root, &laid) {
                None => return cant("its files do not load".into()),
                Some((_, after)) if after.errors().len() > report.errors().len() => return cant("its files have errors against today's space".into()),
                _ => {}
            }
        }
    }
    let mut g = review::graph(ont, p);
    if g.get("error").is_none() {
        let changes: Vec<Json> = review::own_changes(ont, p).iter().filter(|c| !matches!(c["kind"].as_str(), Some("space" | "private" | "policy" | "people" | "field_set"))).map(|c| json!({ "kind": c["kind"], "name": c["name"], "op": c["op"] })).collect();
        if changes.len() >= review::big::LARGE_CHANGES {
            return cant(format!("it is too large to draw here ({} changes): open its review", changes.len()));
        }
        g["changes"] = json!(changes);
    }
    sent_by(&mut g, &p.via);
    g
}

/// The answer of `GET /api/plane`.
pub fn plane(inp: &Input, ghost_of: &mut dyn FnMut(&Proposal) -> Json) -> Json {
    let ont = inp.ont;
    // --- diagnostics by subject ---
    let mut own: HashMap<(String, String), Vec<Reason>> = HashMap::new();
    let mut space_reasons: Vec<Reason> = Vec::new();
    for d in &inp.report.diags {
        if d.code == "E000" {
            continue; // a blank space: the page says "empty", with no error look
        }
        let known = d.subject.as_ref().map(|s| match s.kind {
            "entity" => ont.types.contains_key(&s.name),
            "metric" => ont.metrics.contains_key(&s.name),
            "source" => ont.sources.contains_key(&s.name),
            "guardrail" => ont.constraints.contains_key(&s.name),
            _ => true,
        });
        // a word that means two things shows on the entity it names first ("term:promo=PromoSale")
        let word_on = d.subject.as_ref().filter(|s| s.kind == "term").and(d.pair.as_ref()).and_then(|p| p[0].rsplit_once('=').map(|(_, e)| e.to_string())).filter(|e| ont.types.contains_key(e));
        match (known, diag_reason(d, ont)) {
            (Some(true), Some(r)) => match word_on {
                Some(entity) => own.entry(("entity".to_string(), entity)).or_default().push(r),
                None => {
                    let s = d.subject.as_ref().unwrap();
                    own.entry((s.kind.to_string(), s.name.clone())).or_default().push(r);
                }
            },
            (Some(true), None) => {}
            _ if d.level == Level::Error => space_reasons.push(Reason::new(Light::Red, d.code, clean(&d.message))),
            (None, _) => space_reasons.push(Reason::new(Light::Amber, d.code, clean(&d.message))),
            _ => {}
        }
    }
    let take = |own: &mut HashMap<(String, String), Vec<Reason>>, k: &str, n: &str| own.remove(&(k.to_string(), n.to_string())).unwrap_or_default();

    // --- waiting proposals: the 5 newest, drawn as ghosts ---
    let pending: Vec<&Proposal> = inp.proposals.iter().filter(|p| p.status == "pending" && p.check.is_none()).collect();
    let mut waiting: Vec<Json> = Vec::new();
    let mut touched: HashMap<(String, String), (String, String)> = HashMap::new(); // (kind, name) → (proposal id, agent)
    for p in pending.iter().take(5) {
        let mut g = ghost_of(p);
        let agent = sender(&p.via).0;
        if g.get("error").is_some() {
            let mut w = json!({ "id": p.id, "agent": "", "monogram": "", "drawn": false, "why": g["error"] });
            sent_by(&mut w, &p.via);
            waiting.push(w);
            continue;
        }
        for c in g["changes"].as_array().cloned().unwrap_or_default() {
            let (k, n, op) = (c["kind"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""), c["op"].as_str().unwrap_or(""));
            if op != "add" {
                touched.entry((k.to_string(), n.to_string())).or_insert((p.id.clone(), agent.clone()));
            }
        }
        g["drawn"] = json!(true);
        sent_by(&mut g, &p.via);
        waiting.push(g);
    }
    let waiting_reason = |touched: &HashMap<(String, String), (String, String)>, k: &str, n: &str| -> Option<Reason> {
        touched.get(&(k.to_string(), n.to_string())).map(|(id, agent)| Reason { review: Some(id.clone()), ..Reason::new(Light::Amber, "waiting", format!("{} wants to change it (waiting for review)", if agent == "An agent" { "an agent" } else { agent.as_str() })) })
    };

    // --- metrics ---
    let mut metric_json: Vec<Json> = Vec::new();
    let mut metric_light: HashMap<String, (Light, Vec<Reason>)> = HashMap::new();
    let mut counted_by: HashMap<String, Vec<String>> = HashMap::new();
    for m in ont.metrics.values() {
        let ents = metric_entities(m, ont);
        let uses = metric_uses(m, ont, &ents);
        for e in &ents {
            counted_by.entry(e.clone()).or_default().push(m.name.clone());
        }
        let mut rs = take(&mut own, "metric", &m.name);
        rs.extend(grade_reasons(ont, TKind::Metric, &m.name));
        rs.extend(waiting_reason(&touched, "metric", &m.name));
        let base = if stands_behind(ont, TKind::Metric, &m.name) { Light::Green } else { Light::None };
        let light = light_of(&rs, base);
        let (sentence, as_written) = words::metric_sentence(m, ont);
        metric_json.push(json!({
            "name": m.name, "label": words::label(&m.name),
            "sentence": if as_written.is_none() { json!(crate::edit::sentence(&sentence)) } else { Json::Null },
            "entities": ents, "uses": uses.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>(),
            "uses_how": uses.iter().map(|(f, h)| json!({ "field": f, "how": h })).collect::<Vec<_>>(),
            "grade": ont.grade_of(TKind::Metric, &m.name).word(), "owner": if m.owner.trim().is_empty() { Json::Null } else { json!(m.owner) },
            "caveats": m.caveats, "basis": m.basis.map(|b| b.word()),
            "light": light.word(), "reasons": rs.iter().map(Reason::to_json).collect::<Vec<_>>(),
        }));
        metric_light.insert(m.name.clone(), (light, rs));
    }

    // --- guardrails, counted on their entity ---
    let mut guard_light: HashMap<String, (Light, Vec<Reason>)> = HashMap::new();
    for c in ont.constraints.values() {
        let mut rs = take(&mut own, "guardrail", &c.id);
        if c.owner.trim().is_empty() {
            rs.push(Reason::new(Light::Amber, "no_owner", "no sign-off: nobody owns it"));
        }
        rs.extend(grade_reasons(ont, TKind::Guardrail, &c.id));
        let base = if stands_behind(ont, TKind::Guardrail, &c.id) { Light::Green } else { Light::None };
        guard_light.insert(c.id.clone(), (light_of(&rs, base), rs));
    }
    // the guardrails on an entity, or on a link that starts or ends at it, in file order: found
    // through what each guardrail applies to (not every guardrail against every link)
    let guard_ids: Vec<&String> = ont.constraints.values().map(|c| &c.id).collect();
    let mut applied: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, c) in ont.constraints.values().enumerate() {
        applied.entry(c.applies_to.as_str()).or_default().push(i);
    }
    let guards_of = |name: &str| -> Vec<String> {
        let mut at: Vec<usize> = applied.get(name).cloned().unwrap_or_default();
        for r in ont.links_at(name) {
            at.extend(applied.get(r.name.as_str()).into_iter().flatten());
            at.extend(applied.get(r.qualified().as_str()).into_iter().flatten());
        }
        at.sort_unstable();
        at.dedup();
        at.into_iter().map(|i| guard_ids[i].clone()).collect()
    };

    // the W106 of each entity, found once (not once per source and entity)
    let mut w106: HashMap<&str, Vec<&Diag>> = HashMap::new();
    for d in inp.report.diags.iter().filter(|d| d.code == "W106") {
        if let Some(sj) = d.subject.as_ref().filter(|x| x.kind == "entity") {
            w106.entry(sj.name.as_str()).or_default().push(d);
        }
    }
    // --- sources ---
    let mut source_json: Vec<Json> = Vec::new();
    let mut source_light: HashMap<String, (Light, Vec<Reason>)> = HashMap::new();
    for s in ont.sources.values() {
        let mut rs = take(&mut own, "source", &s.connection);
        let ents: Vec<String> = ont.types.values().filter(|t| t.source.as_ref().map(|b| b.connection == s.connection).unwrap_or(false)).map(|t| t.name.clone()).collect();
        for e in &ents {
            for d in w106.get(e.as_str()).cloned().unwrap_or_default() {
                if let Some(r) = diag_reason(d, ont) {
                    rs.push(Reason { text: format!("{} (for {})", r.text, words::label(e)), ..r });
                }
            }
        }
        let metrics: Vec<String> = ont.metrics.values().filter(|m| sources_of(m).iter().any(|x| x.connection == s.connection)).map(|m| m.name.clone()).collect();
        let light = light_of(&rs, Light::None);
        source_json.push(json!({
            "name": s.connection, "kind": s.kind, "words": source_words(&s.kind), "icon": place_icon(s),
            "description": s.description, "entities": ents, "metrics": metrics,
            "light": light.word(), "reasons": rs.iter().map(Reason::to_json).collect::<Vec<_>>(),
            // a place for files (0.4.17): it holds the person's files, never rows
            "holds_files": crate::references::is_store(s),
        }));
        source_light.insert(s.connection.clone(), (light, rs));
    }

    // --- what changed this week ---
    let recent_day = |at: &str| days_ago(at, inp.today).map(|d| (0..7).contains(&d)).unwrap_or(false);
    let changed_of = |t: &crate::schema::TypeDef| -> Option<String> {
        if let Some(g) = inp.git_changed {
            return g.get(&t.file).cloned();
        }
        let mut days: Vec<String> = Vec::new();
        if let Some(r) = ont.grade_of(TKind::Binding, &t.name).record {
            days.push(r.at.clone());
        }
        for p in inp.proposals.iter().filter(|p| p.status == "accepted") {
            let names_it = p.learned.as_ref().map(|l| l.entity == t.name).unwrap_or(false) || p.parts().iter().any(|(f, _, _)| *f == t.file);
            if names_it {
                days.push(p.resolved_at.get(..10).unwrap_or("").to_string());
            }
        }
        days.into_iter().filter(|d| recent_day(d)).max()
    };

    // --- entities ---
    let mut entity_json: Vec<Json> = Vec::new();
    let mut lights: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut area_of: Vec<(String, Light)> = Vec::new();
    let labels: HashMap<String, usize> = ont.types.values().fold(HashMap::new(), |mut m, t| {
        *m.entry(words::label(&t.name).to_lowercase()).or_insert(0) += 1;
        m
    });
    // each entity's area, from the manifest's lists once (not a walk of every list per entity)
    let mut listed: HashMap<&str, &str> = HashMap::new();
    for d in &ont.manifest.domains {
        for t in &d.types {
            listed.entry(t.as_str()).or_insert(d.name.as_str());
        }
    }
    // the actions that take each entity, and the words for it, gathered once (not once per entity)
    let mut action_count: HashMap<&str, usize> = HashMap::new();
    for a in ont.actions.values() {
        for ty in a.entities_taken() {
            if let Some((k, _)) = ont.types.get_key_value(&ty) {
                *action_count.entry(k.as_str()).or_insert(0) += 1;
            }
        }
    }
    let mut words_for: HashMap<&str, Vec<String>> = HashMap::new();
    for g in &ont.glossary {
        words_for.entry(g.means.as_str()).or_default().push(g.term.clone());
    }
    // links in or out of each entity, counted once (not once per entity)
    let mut link_count: HashMap<&str, usize> = HashMap::new();
    for r in &ont.relationships {
        *link_count.entry(r.from.as_str()).or_insert(0) += 1;
        if r.to != r.from {
            *link_count.entry(r.to.as_str()).or_insert(0) += 1;
        }
    }
    for t in ont.types.values() {
        let mut rs = take(&mut own, "entity", &t.name);
        // a field a kind gets from its parent is the parent's to describe
        let undescribed = t.own_properties().filter(|(_, p)| p.normalize().description.trim().is_empty()).count();
        if undescribed > 0 {
            rs.push(Reason::new(Light::Amber, "fields", format!("{} {} no plain words", review::plural(undescribed, "field"), if undescribed == 1 { "has" } else { "have" })));
        }
        if t.source.is_some() {
            rs.extend(grade_reasons(ont, TKind::Binding, &t.name).into_iter().map(|r| Reason { text: format!("its source is {}", r.text), ..r }));
        }
        rs.extend(waiting_reason(&touched, "entity", &t.name));
        let source_conn = t.source.as_ref().map(|s| s.connection.clone());
        if let Some((l, srs)) = source_conn.as_ref().and_then(|c| source_light.get(c)) {
            if *l == Light::Red {
                for r in srs.iter().filter(|r| r.light == Light::Red) {
                    rs.push(Reason { from: Some(format!("source {}", source_conn.as_deref().unwrap_or(""))), ..r.clone() });
                }
            }
        }
        let metrics = counted_by.get(&t.name).cloned().unwrap_or_default();
        for m in &metrics {
            if let Some((l, mrs)) = metric_light.get(m) {
                if *l >= Light::Amber {
                    for r in mrs.iter().filter(|r| r.light >= Light::Amber) {
                        rs.push(Reason { from: Some(format!("metric {}", m)), text: format!("{}: {}", words::label(m), r.text), ..r.clone() });
                    }
                }
            }
        }
        let guards = guards_of(&t.name);
        for g in &guards {
            if let Some((l, grs)) = guard_light.get(g) {
                if *l >= Light::Amber {
                    for r in grs.iter().filter(|r| r.light >= Light::Amber) {
                        rs.push(Reason { from: Some(format!("guardrail {}", g)), text: format!("Guardrail {}: {}", g, r.text), ..r.clone() });
                    }
                }
            }
        }
        let base = if t.source.is_some() && stands_behind(ont, TKind::Binding, &t.name) { Light::Green } else { Light::None };
        let light = light_of(&rs, base);
        *lights.entry(light.word()).or_insert(0) += 1;
        let links = link_count.get(t.name.as_str()).copied().unwrap_or(0);
        let changed = changed_of(t);
        // a kind that picks its parent's rows has data when its parent does
        let has_data = t.source.is_some() || !t.instances.is_empty() || t.rows_of.as_ref().and_then(|b| ont.types.get(b)).map(|b| b.source.is_some() || !b.instances.is_empty()).unwrap_or(false);
        let kinds = ont.kinds_of(&t.name);
        let (score, why) = importance(&Signals { metrics: metrics.len(), kinds: kinds.len(), links, light, waiting: touched.contains_key(&("entity".to_string(), t.name.clone())), has_data, changed: changed.is_some() });
        let source_kind = source_conn.as_ref().and_then(|c| ont.sources.get(c)).map(|s| s.kind.clone());
        let (icon, icon_why) = icon_for(&t.name, source_kind.as_deref());
        let units: Vec<String> = t.properties.values().filter_map(|p| p.normalize().unit.clone()).filter(|u| !u.trim().is_empty()).fold(Vec::new(), |mut v, u| {
            if !v.contains(&u) {
                v.push(u);
            }
            v
        });
        let area = t.domain.clone().or_else(|| listed.get(t.name.as_str()).map(|d| d.to_string())).unwrap_or_else(|| "Other".into());
        area_of.push((area.clone(), light));
        let src = t.source.as_ref().map(|s| {
            let st = ont.grade_of(TKind::Binding, &t.name);
            let mut j = json!({
                "name": s.connection, "kind": source_kind, "table": s.table,
                "grade": if st.changed { "changed".to_string() } else { st.word().to_string() },
            });
            if let Some(r) = &st.record {
                j["by"] = json!(trust::who_said(&r.by));
            }
            j
        });
        let label = words::label(&t.name);
        // what is empty or zero is left out: a space of thousands stays small
        let mut j = json!({
            "name": t.name, "label": label, "area": area, "icon": icon, "icon_why": icon_why,
            "fields": t.properties.len(), "described": t.properties.len() - undescribed,
            "light": light.word(), "importance": score, "importance_why": why,
        });
        let short: String = t.description.chars().take(160).collect();
        if !t.description.trim().is_empty() {
            j["description"] = json!(if short.len() < t.description.len() { format!("{}…", short.trim_end()) } else { short });
        }
        if let Some(k) = t.key_property() {
            j["key"] = json!(k);
        }
        if !units.is_empty() {
            j["units"] = json!(units);
        }
        if let Some(sv) = src {
            j["source"] = sv;
        }
        if has_data {
            j["has_data"] = json!(true);
        }
        // a kind with no area of its own follows its parent's (Part 3); its owner, for the card
        if t.domain_follows {
            j["area_follows"] = json!(true);
        }
        if !t.owner.trim().is_empty() {
            j["owner"] = json!(t.owner.trim());
        }
        if labels.get(&label.to_lowercase()).copied().unwrap_or(0) > 1 {
            j["same_label"] = json!(true);
        }
        if !metrics.is_empty() {
            j["metrics"] = json!(metrics);
        }
        if !guards.is_empty() {
            j["guardrails"] = json!(guards.len());
            j["guardrail_names"] = json!(guards.iter().take(3).collect::<Vec<_>>());
        }
        let actions = action_count.get(t.name.as_str()).copied().unwrap_or(0);
        if actions > 0 {
            j["actions"] = json!(actions);
        }
        let also: Vec<String> = words_for.get(t.name.as_str()).cloned().unwrap_or_default();
        if !also.is_empty() {
            j["also_called"] = json!(also);
        }
        if links > 0 {
            j["links"] = json!(links);
        }
        if !rs.is_empty() {
            j["reasons"] = json!(rs.iter().map(Reason::to_json).collect::<Vec<_>>());
        }
        if let Some(c) = changed {
            j["changed"] = json!(c);
        }
        if let Some((id, _)) = touched.get(&("entity".to_string(), t.name.clone())) {
            j["waiting"] = json!(id);
        }
        if let Some(p) = &t.parent {
            j["extends"] = json!(p);
            if t.is_where_kind() {
                j["where"] = json!(Ontology::where_words(&t.where_all));
            }
        }
        if !kinds.is_empty() {
            j["kinds"] = json!(kinds);
        }
        entity_json.push(j);
    }
    // highest first, ties by name: the order the layout and the levels use
    entity_json.sort_by(|a, b| b["importance"].as_i64().cmp(&a["importance"].as_i64()).then(a["name"].as_str().cmp(&b["name"].as_str())));

    // --- areas, in the manifest's order, then Other ---
    // each area with its sub-areas right after it (`Airside / Stands`, format 3)
    let mut area_names: Vec<String> = ont.area_names();
    let declared: HashSet<String> = area_names.iter().cloned().collect();
    let mut named: HashSet<String> = area_names.iter().cloned().collect();
    for (a, _) in &area_of {
        if named.insert(a.clone()) {
            area_names.push(a.clone());
        }
    }
    let mut lights_in: HashMap<&str, Vec<Light>> = HashMap::new();
    for (a, l) in &area_of {
        lights_in.entry(a.as_str()).or_default().push(*l);
    }
    // each area's review, when the space keeps grades (screen-gaps batch 4): the tiles' "0 of 412 accepted"
    let review: HashMap<String, crate::areas::Row> = if ont.graded.has_file { crate::areas::board(ont, inp.activity).into_iter().map(|r| (r.area.clone(), r)).collect() } else { HashMap::new() };
    let areas: Vec<Json> = area_names
        .iter()
        .filter_map(|a| {
            let ls: Vec<Light> = lights_in.get(a.as_str()).cloned().unwrap_or_default();
            let listed = ont.manifest.domains.iter().position(|d| &d.name == a);
            // an area ontology.yaml lists is drawn even when it is empty (decision 28): "+ New area" shows
            if ls.is_empty() && !declared.contains(a) {
                return None;
            }
            let mut counts = serde_json::Map::new();
            for l in &ls {
                let e = counts.entry(l.word()).or_insert(json!(0));
                *e = json!(e.as_u64().unwrap_or(0) + 1);
            }
            let d = listed.map(|i| &ont.manifest.domains[i]);
            // its own colour when it names one of the eight, else the colour of its position
            let color = d.and_then(|d| d.color.clone()).filter(|c| crate::schema::AREA_COLORS.iter().any(|(n, _)| n == c));
            let mut j = json!({ "name": a, "entities": ls.len(), "light": ls.iter().max().unwrap_or(&Light::None).word(), "lights": counts, "color": color, "description": d.map(|d| d.description.clone()).unwrap_or_default(), "listed": listed.is_some() });
            // a sub-area: its area's colour, its own words, and which area it sits in
            if listed.is_none() && a.contains(crate::schema::AREA_SEP) {
                j["top"] = json!(crate::ontology::area_top(a));
                j["listed"] = json!(declared.contains(a));
                j["description"] = json!(ont.area_description(a).unwrap_or(""));
            }
            // its owner and reviewer (a sub-area's own, else its area's), and how far its review has come
            crate::areas::stewards(ont, a).add_json(&mut j);
            if let Some(r) = review.get(a.as_str()) {
                j["review"] = json!({ "total": r.total(), "done": r.done(), "accepted": r.accepted, "checked": r.checked, "proposed": r.proposed, "ungraded": r.ungraded, "changed": r.changed, "take": r.take(), "left": r.left() });
            }
            Some(j)
        })
        .collect();

    // --- links, as rows: [from, to, name, cardinality, has a sentence]. From and to are places in
    // `entities`; a link to an entity that does not exist carries the missing name instead ---
    let index: HashMap<&str, usize> = entity_json.iter().enumerate().filter_map(|(i, e)| e["name"].as_str().map(|n| (n, i))).collect();
    let links: Vec<Json> = ont
        .relationships
        .iter()
        .filter_map(|r| {
            let from = *index.get(r.from.as_str())?;
            let to = index.get(r.to.as_str()).map(|i| json!(i)).unwrap_or_else(|| json!(r.to));
            Some(json!([from, to, r.name, r.cardinality, !r.description.trim().is_empty()]))
        })
        .collect();

    // --- agents ---
    let mut agents: Vec<Json> = Vec::new();
    // a sender that is an OAuth connection of this server, by its name; any other (an app's own sign-in, which
    // `agent_name` now names too, 0.4.16) is one of the agents seen in activity
    let connection = |via: &str| -> Option<String> { crate::mcp::split_via(via.trim()).0.contains("(connection \"").then(|| review::agent_name(via)) };
    let waiting_of = |name: &str, key: Option<&str>| -> usize {
        pending.iter().filter(|p| match connection(&p.via) { Some(a) => a == name, None => key == Some(&format!("activity:{}", crate::mcp::split_via(p.via.trim()).0)[..]) }).count()
    };
    let recent_of = |name: Option<&str>, via: Option<&str>| -> Vec<Json> {
        let mut out: Vec<Json> = Vec::new();
        let mut add = |entity: String, how: &str| {
            if ont.types.contains_key(&entity) && !out.iter().any(|x| x["entity"] == entity.as_str()) {
                out.push(json!({ "entity": entity, "how": how }));
            }
        };
        for p in inp.proposals.iter().filter(|p| recent_day(&p.created_at)) {
            let mine = match name {
                Some(n) => connection(&p.via).as_deref() == Some(n),
                // one agent whatever caller a person bound to it (#68)
                None => via.map(|v| crate::mcp::split_via(p.via.trim()).0 == v).unwrap_or(false),
            };
            let how = match p.status.as_str() {
                "accepted" => "saved",
                "pending" => "proposed",
                _ => continue,
            };
            if !mine {
                continue;
            }
            if let Some(l) = &p.learned {
                add(l.entity.clone(), how);
            }
            for (f, _, _) in p.parts() {
                if let Some(t) = ont.types.values().find(|t| t.file == f) {
                    add(t.name.clone(), how);
                }
            }
        }
        for a in inp.activity.iter().filter(|a| recent_day(a["at"].as_str().unwrap_or(""))) {
            let who = a["who"].as_str().unwrap_or("");
            let mine = match name {
                Some(n) => who.contains(&format!("connection \"{}\"", n)),
                None => via.map(|v| crate::mcp::split_via(who.trim()).0 == v).unwrap_or(false),
            };
            if mine {
                if let Some(t) = ont.types.values().find(|t| a["file"].as_str() == Some(t.file.as_str())) {
                    add(t.name.clone(), "saved");
                }
            }
        }
        out
    };
    let mut seen_names: Vec<String> = Vec::new();
    for c in inp.connections.iter().filter(|c| c["space"].is_null() || c["space"].as_str() == Some(inp.space.id)) {
        let name = c["name"].as_str().unwrap_or("").to_string();
        let shown = cut(&name, 40);
        let w = waiting_of(&name, None);
        seen_names.push(name.clone());
        agents.push(json!({
            "id": c["id"], "name": shown, "monogram": monogram(&name), "seen": "connection",
            "last_used": c["last_used"], "approved": c["approved"], "writes": c["writes"], "scopes": c["scopes"],
            "waiting": w, "light": if w > 0 { "amber" } else { "none" },
            "recent": recent_of(Some(&name), None),
        }));
    }
    let mut extra: Vec<(String, String, String)> = Vec::new(); // (key, name, via)
    let vias = inp.activity.iter().filter(|a| days_ago(a["at"].as_str().unwrap_or(""), inp.today).map(|d| d < 30).unwrap_or(false)).map(|a| a["who"].as_str().unwrap_or("").to_string()).chain(inp.proposals.iter().filter(|p| days_ago(&p.created_at, inp.today).map(|d| d < 30).unwrap_or(false)).map(|p| p.via.clone()));
    for via in vias {
        if connection(&via).is_some() {
            // a connection that has since gone, or one bound elsewhere, shows only in activity
            continue;
        }
        if let Some((key, name)) = activity_agent(&via) {
            if !extra.iter().any(|(k, _, _)| *k == key) {
                extra.push((key, name, crate::mcp::split_via(via.trim()).0.to_string()));
            }
        }
    }
    for (key, name, via) in extra {
        let w = waiting_of("", Some(&key));
        agents.push(json!({
            "id": key, "name": name, "monogram": "A", "seen": "activity", "last_used": Json::Null,
            "waiting": w, "light": if w > 0 { "amber" } else { "none" }, "recent": recent_of(None, Some(&via)),
        }));
    }

    // --- the space itself ---
    let empty = ont.types.is_empty();
    let mut c = serde_json::Map::new();
    for (k, v) in &lights {
        c.insert(k.to_string(), json!(v));
    }
    for k in ["red", "amber", "green", "none"] {
        c.entry(k.to_string()).or_insert(json!(0));
    }
    json!({
        "version": inp.version,
        "space": {
            "id": inp.space.id, "name": inp.space.name, "builtin": inp.space.builtin, "editable": inp.space.editable,
            "ok": inp.report.ok(), "empty": empty, "light": light_of(&space_reasons, Light::None).word(),
            "reasons": space_reasons.iter().map(Reason::to_json).collect::<Vec<_>>(),
        },
        "counts": { "entities": ont.types.len(), "metrics": ont.metrics.len(), "sources": ont.sources.len(), "agents": agents.len(), "waiting": pending.len(), "lights": c },
        "areas": areas,
        "entities": entity_json,
        "links": links,
        "kind_links": ont.types.values().filter_map(|t| t.parent.as_ref().map(|p| json!({ "kind": t.name, "of": p }))).collect::<Vec<_>>(),
        "metrics": metric_json,
        "sources": source_json,
        "agents": agents,
        "waiting": waiting,
        "waiting_more": pending.len().saturating_sub(5),
    })
}

/// What `?version=` compares: the space's files, the proposals folder, the activity log and when
/// each connection was last used (to the minute). Unchanged means nothing on the picture moved.
pub fn version(dir: &std::path::Path, fp: &impl std::fmt::Debug, connections: &[Json]) -> String {
    let mut s = format!("{:?}", fp);
    let lf = dir.join(".lorefile");
    if let Ok(rd) = std::fs::read_dir(lf.join("proposals")) {
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .map(|e| format!("{}:{:?}", e.file_name().to_string_lossy(), e.metadata().and_then(|m| m.modified()).ok()))
            .collect();
        names.sort();
        s.push_str(&names.join(","));
    }
    s.push_str(&format!("|{}", std::fs::metadata(lf.join("activity.jsonl")).map(|m| m.len()).unwrap_or(0)));
    for c in connections {
        s.push_str(&format!("|{}:{}", c["id"].as_str().unwrap_or(""), c["last_used"].as_str().unwrap_or("").get(..16).unwrap_or("")));
    }
    trust::fingerprint(&json!(s))
}

/// The files committed in the last 7 days, each with the day of its newest commit: one `git log`,
/// asked like every read-only git question (a time limit, no prompt). `None` when git did not
/// answer: the plane then says what changed from what Lorefile keeps itself, as with history off.
pub fn git_changed(dir: &std::path::Path) -> Option<HashMap<String, String>> {
    let mut out = HashMap::new();
    let ask = crate::history::LogAsk { since_days: Some(7), names: true, relative: true, ..Default::default() };
    let entries = match crate::history::current().log(dir, &ask, crate::history::How::Asked) {
        Ok(t) => t,
        Err(e) if crate::edit::is_silent(&e) => return None,
        Err(_) => return Some(out),
    };
    for e in entries {
        let day = chrono::DateTime::from_timestamp(e.time, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
        for f in e.files {
            out.entry(f).or_insert_with(|| day.clone());
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// The plane by area (readiness spec, work package 5)
// ---------------------------------------------------------------------------

/// Over this many entities the first plane carries each area's first entities only; the rest
/// come by name or by area as the drawing needs them.
pub const FAR_ABOVE: usize = crate::ontology::LARGE;

/// The entities' names, in importance order, and each one's area, from a whole plane.
fn names_and_areas(full: &Json) -> (Vec<&str>, Vec<&str>) {
    let ents = full["entities"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    (ents.iter().map(|e| e["name"].as_str().unwrap_or("")).collect(), ents.iter().map(|e| e["area"].as_str().unwrap_or("Other")).collect())
}

/// Where each entity sits in its area, as the page lays an area out: the most important first,
/// then always the best-placed neighbour of what is already placed, a parent's kinds right
/// after it. The page's `planeLayout` does the same for a space it has whole; for a large one
/// the server does it, so the drawing knows every entity's cell before it has the entity.
/// Areas in the plane's order; areas with no entities are left out.
pub fn placement(full: &Json) -> Vec<(String, Vec<String>)> {
    let (names, areas) = names_and_areas(full);
    let mut by_area: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, a) in areas.iter().enumerate() {
        by_area.entry(a).or_default().push(i);
    }
    // neighbours by name, in the order of the links, both ways
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for l in full["links"].as_array().into_iter().flatten() {
        let Some(from) = l[0].as_u64().and_then(|i| names.get(i as usize).copied()) else { continue };
        let to = match &l[1] {
            Json::Number(n) => n.as_u64().and_then(|i| names.get(i as usize).copied()).unwrap_or(""),
            Json::String(s) => s.as_str(),
            _ => "",
        };
        adj.entry(from).or_default().push(to);
        adj.entry(to).or_default().push(from);
    }
    let mut kinds_of: HashMap<&str, Vec<&str>> = HashMap::new();
    for k in full["kind_links"].as_array().into_iter().flatten() {
        if let (Some(kind), Some(of)) = (k["kind"].as_str(), k["of"].as_str()) {
            kinds_of.entry(of).or_default().push(kind);
        }
    }
    for v in kinds_of.values_mut() {
        v.sort();
    }
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for a in full["areas"].as_array().into_iter().flatten() {
        let Some(area) = a["name"].as_str() else { continue };
        let Some(list) = by_area.get(area) else { continue };
        let rank: HashMap<&str, usize> = list.iter().enumerate().map(|(r, &i)| (names[i], r)).collect();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut order: Vec<String> = Vec::with_capacity(list.len());
        fn place<'a>(x: &'a str, kinds_of: &HashMap<&'a str, Vec<&'a str>>, rank: &HashMap<&'a str, usize>, seen: &mut HashSet<&'a str>, order: &mut Vec<String>) {
            for &k in kinds_of.get(x).map(|v| v.as_slice()).unwrap_or(&[]) {
                if rank.contains_key(k) && seen.insert(k) {
                    order.push(k.to_string());
                    place(k, kinds_of, rank, seen, order);
                }
            }
        }
        for &start in list {
            let s0 = names[start];
            if !seen.insert(s0) {
                continue;
            }
            // the frontier, best rank first: the page sorts it by rank before each step
            let mut frontier: std::collections::BinaryHeap<std::cmp::Reverse<usize>> = std::collections::BinaryHeap::new();
            frontier.push(std::cmp::Reverse(rank[s0]));
            while let Some(std::cmp::Reverse(r)) = frontier.pop() {
                let n = names[list[r]];
                order.push(n.to_string());
                place(n, &kinds_of, &rank, &mut seen, &mut order);
                for &m in adj.get(n).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if let Some(&rm) = rank.get(m) {
                        if seen.insert(m) {
                            frontier.push(std::cmp::Reverse(rm));
                        }
                    }
                }
            }
        }
        out.push((area.to_string(), order));
    }
    out
}

/// How many of an area's entities the first plane carries: the page's opening view shows
/// about 120 in all, at least 3 an area and at most 72.
fn shown_of(in_area: usize, total: usize) -> usize {
    ((120.0 * in_area as f64 / total.max(1) as f64).round() as usize).clamp(3, 72)
}

/// The first plane of a large space: everything the whole plane has, but entities only for each
/// area's first places (what the opening view draws), links only between those, and `order`:
/// every area's entities in their places, so the page can lay out what it does not have yet.
pub fn far(full: &Json) -> Json {
    let order = placement(full);
    let (names, _) = names_and_areas(full);
    let total = names.len();
    let keep: HashSet<&str> = order.iter().flat_map(|(_, o)| o.iter().take(shown_of(o.len(), total)).map(|s| s.as_str())).collect();
    let ents = full["entities"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let mut at: HashMap<usize, usize> = HashMap::new();
    let mut kept: Vec<Json> = Vec::new();
    for (i, e) in ents.iter().enumerate() {
        if keep.contains(names[i]) {
            at.insert(i, kept.len());
            kept.push(e.clone());
        }
    }
    let mut links: Vec<Json> = full["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let from = *at.get(&(l[0].as_u64()? as usize))?;
            let to = match &l[1] {
                Json::Number(n) => json!(*at.get(&(n.as_u64()? as usize))?),
                other => other.clone(),
            };
            let mut row = l.as_array()?.clone();
            row[0] = json!(from);
            row[1] = to;
            Some(Json::Array(row))
        })
        .collect();
    let mut out = serde_json::Map::new();
    for (k, v) in full.as_object().into_iter().flatten() {
        match k.as_str() {
            "entities" => {
                out.insert(k.clone(), Json::Array(std::mem::take(&mut kept)));
            }
            "links" => {
                out.insert(k.clone(), Json::Array(std::mem::take(&mut links)));
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out.insert("partial".into(), json!(true));
    out.insert("order".into(), Json::Object(order.into_iter().map(|(a, o)| (a, json!(o))).collect()));
    out.insert("area_links".into(), json!(area_links(full)));
    if let Some(c) = out.get_mut("counts") {
        c["links"] = json!(full["links"].as_array().map(|v| v.len()).unwrap_or(0));
    }
    Json::Object(out)
}

/// The whole graph (0.4.14): every entity of a space as `[name, label, area, light]` and every link between
/// two of them as `[from, to, name]` (places in `entities`), in the plane's order, with the plane's areas and
/// counts. What the page needs to draw a large space at once, without each entity's card; a link to a name no
/// entity has is left out (the cards and the Graph say it is missing).
pub fn every(full: &Json) -> Json {
    let ents = full["entities"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let entities: Vec<Json> = ents.iter().map(|e| json!([e["name"], e["label"], e["area"], e["light"]])).collect();
    let links: Vec<Json> = full["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let (a, b) = (l[0].as_u64()?, l[1].as_u64()?);
            Some(json!([a, b, l[2]]))
        })
        .collect();
    let areas: Vec<Json> = full["areas"].as_array().into_iter().flatten().map(|a| a["name"].clone()).collect();
    json!({ "every": true, "version": full["version"], "areas": areas, "entities": entities, "links": links, "counts": full["counts"] })
}

/// The links between two areas, counted each way and added up, the most first: the far view
/// draws one line per pair of areas instead of a line per link (decision 12). `[a, b, n]`, with
/// `a` before `b` in the plane's order of areas.
pub fn area_links(full: &Json) -> Vec<Json> {
    let (_, areas) = names_and_areas(full);
    let place: HashMap<&str, usize> = full["areas"].as_array().into_iter().flatten().enumerate().filter_map(|(i, a)| Some((a["name"].as_str()?, i))).collect();
    let mut n: HashMap<(&str, &str), usize> = HashMap::new();
    for l in full["links"].as_array().into_iter().flatten() {
        let (Some(a), Some(b)) = (l[0].as_u64().and_then(|i| areas.get(i as usize).copied()), l[1].as_u64().and_then(|i| areas.get(i as usize).copied())) else { continue };
        if a == b {
            continue;
        }
        let pair = if place.get(a).unwrap_or(&usize::MAX) <= place.get(b).unwrap_or(&usize::MAX) { (a, b) } else { (b, a) };
        *n.entry(pair).or_insert(0) += 1;
    }
    let mut v: Vec<((&str, &str), usize)> = n.into_iter().collect();
    v.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    v.into_iter().map(|((a, b), c)| json!([a, b, c])).collect()
}

/// Some entities of a whole plane, by name, with every link that touches one of them (links as
/// objects by name: the page merges them into what it has).
pub fn slice(full: &Json, wanted: &HashSet<String>) -> Json {
    let (names, _) = names_and_areas(full);
    let ents = full["entities"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let entities: Vec<Json> = ents.iter().enumerate().filter(|(i, _)| wanted.contains(names[*i])).map(|(_, e)| e.clone()).collect();
    let links: Vec<Json> = full["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let from = names.get(l[0].as_u64()? as usize).copied()?;
            let (to, missing) = match &l[1] {
                Json::Number(n) => (names.get(n.as_u64()? as usize).copied()?, false),
                Json::String(s) => (s.as_str(), true),
                _ => return None,
            };
            (wanted.contains(from) || wanted.contains(to)).then(|| json!({ "from": from, "to": to, "missing": missing, "name": l[2], "cardinality": l[3], "described": l[4].as_bool().unwrap_or(false) }))
        })
        .collect();
    json!({ "version": full["version"], "entities": entities, "links": links })
}

// ---------------------------------------------------------------------------
// The layers (readiness spec, Part 5 and work package 6)
// ---------------------------------------------------------------------------

/// What only the plane knows about each thing, for the page's Layers: its light, the reasons
/// for a guardrail's or a link's light (the plane sends neither), and whether it changed this
/// week. Worked out from the plane the page already asked for, so a filter by light says what
/// the drawing shows.
#[derive(Debug, Default)]
pub struct Marks {
    light: HashMap<(Listed, String), Light>,
    reasons: HashMap<(Listed, String), Vec<Json>>,
    changed: HashSet<(Listed, String)>,
}

impl Marks {
    /// The kinds that have a light: entities, metrics and sources (as drawn), guardrails, links.
    pub fn has_light(kind: Listed) -> bool {
        matches!(kind, Listed::Entity | Listed::Metric | Listed::Source | Listed::Guardrail | Listed::Link)
    }
    pub fn light(&self, kind: Listed, name: &str) -> Light {
        self.light.get(&(kind, name.to_string())).copied().unwrap_or(Light::None)
    }
    /// `look` is red or amber (it needs a look); else one light by its word.
    pub fn light_is(&self, kind: Listed, name: &str, want: &str) -> bool {
        let l = self.light(kind, name);
        match want {
            "look" => l >= Light::Amber,
            w => l.word() == w,
        }
    }
    pub fn reasons(&self, kind: Listed, name: &str) -> Json {
        json!(self.reasons.get(&(kind, name.to_string())).cloned().unwrap_or_default())
    }
    pub fn changed(&self, kind: Listed, name: &str) -> bool {
        self.changed.contains(&(kind, name.to_string()))
    }
}

/// What changed this week, for things other than entities (the plane says that for entities):
/// the files committed in the last 7 days when git answers, else the files of proposals
/// accepted in the last 7 days; and graded things whose grade is from this week.
pub struct Recent<'a> {
    pub git: Option<&'a HashMap<String, String>>,
    pub proposals: &'a [Proposal],
    pub today: chrono::NaiveDate,
}

/// The marks of a whole plane (see `Marks`). `recent` only when "changed this week" is asked.
pub fn marks(full: &Json, ont: &Ontology, report: &Report, recent: Option<&Recent>) -> Marks {
    let mut m = Marks::default();
    for e in full["entities"].as_array().into_iter().flatten() {
        let Some(n) = e["name"].as_str() else { continue };
        m.light.insert((Listed::Entity, n.to_string()), Light::parse(e["light"].as_str().unwrap_or("")));
        if e.get("changed").is_some() {
            m.changed.insert((Listed::Entity, n.to_string()));
        }
    }
    for (key, kind) in [("metrics", Listed::Metric), ("sources", Listed::Source)] {
        for x in full[key].as_array().into_iter().flatten() {
            if let Some(n) = x["name"].as_str() {
                m.light.insert((kind, n.to_string()), Light::parse(x["light"].as_str().unwrap_or("")));
            }
        }
    }
    // a guardrail's light, as the plane works it out for the entities it is counted on
    let mut on_guard: HashMap<&str, Vec<Reason>> = HashMap::new();
    for d in report.diags.iter().filter(|d| d.code != "E000") {
        if let Some(sj) = d.subject.as_ref().filter(|s| s.kind == "guardrail" && ont.constraints.contains_key(&s.name)) {
            if let Some(r) = diag_reason(d, ont) {
                on_guard.entry(sj.name.as_str()).or_default().push(r);
            }
        }
    }
    for c in ont.constraints.values() {
        let mut rs = on_guard.remove(c.id.as_str()).unwrap_or_default();
        if c.owner.trim().is_empty() {
            rs.push(Reason::new(Light::Amber, "no_owner", "no sign-off: nobody owns it"));
        }
        rs.extend(grade_reasons(ont, TKind::Guardrail, &c.id));
        let base = if stands_behind(ont, TKind::Guardrail, &c.id) { Light::Green } else { Light::None };
        m.light.insert((Listed::Guardrail, c.id.clone()), light_of(&rs, base));
        m.reasons.insert((Listed::Guardrail, c.id.clone()), rs.iter().map(Reason::to_json).collect());
    }
    // a link: wrong when it points at no entity, to look at when it has no sentence
    for r in &ont.relationships {
        let mut rs: Vec<Reason> = Vec::new();
        if !ont.types.contains_key(&r.to) {
            rs.push(Reason::new(Light::Red, "E003", format!("points at {}, and no entity has that name", r.to)));
        }
        if r.description.trim().is_empty() {
            rs.push(Reason::new(Light::Amber, "no_sentence", "no sentence: what does it mean?"));
        }
        m.light.insert((Listed::Link, r.qualified()), light_of(&rs, Light::None));
        m.reasons.insert((Listed::Link, r.qualified()), rs.iter().map(Reason::to_json).collect());
    }
    if let Some(rc) = recent {
        let mut files: HashSet<String> = HashSet::new();
        match rc.git {
            Some(g) => files.extend(g.keys().cloned()),
            None => {
                for p in rc.proposals.iter().filter(|p| p.status == "accepted" && days_ago(&p.resolved_at, rc.today).map(|d| (0..7).contains(&d)).unwrap_or(false)) {
                    files.extend(p.parts().into_iter().map(|(f, _, _)| f.to_string()));
                }
            }
        }
        let graded_now = |k: TKind, n: &str| ont.grade_of(k, n).record.map(|r| days_ago(&r.at, rc.today).map(|d| (0..7).contains(&d)).unwrap_or(false)).unwrap_or(false);
        let mut add = |kind: Listed, name: &str, yes: bool| {
            if yes {
                m.changed.insert((kind, name.to_string()));
            }
        };
        for c in ont.constraints.values() {
            add(Listed::Guardrail, &c.id, files.contains(&c.file) || graded_now(TKind::Guardrail, &c.id));
        }
        for a in ont.actions.values() {
            add(Listed::Action, &a.name, files.contains(&a.file));
        }
        for x in ont.metrics.values() {
            add(Listed::Metric, &x.name, files.contains(&x.file) || graded_now(TKind::Metric, &x.name));
        }
        for f in ont.functions.values() {
            add(Listed::Function, &f.name, files.contains(&f.file));
        }
        for s in ont.sources.values() {
            add(Listed::Source, &s.connection, files.contains(&s.file));
        }
        for (g, key) in ont.glossary.iter().zip(ont.word_keys()) {
            add(Listed::Word, &key, graded_now(TKind::Term, &g.term));
        }
        // a link is written with the entity it starts at
        let entity_changed: HashSet<String> = m.changed.iter().filter(|(k, _)| *k == Listed::Entity).map(|(_, n)| n.clone()).collect();
        for r in &ont.relationships {
            if entity_changed.contains(&r.from) {
                m.changed.insert((Listed::Link, r.qualified()));
            }
        }
    }
    m
}

/// The List view's rows from a whole plane, one page at a time: entities, metrics, sources and
/// agents with their lights and the reasons, and (readiness WP 6) guardrails, actions and
/// links, each kind only when the Layers show it (`show`; without it, as before: entities,
/// metrics, sources and agents). `narrow` is the Layers' filter, the same names `/api/list`
/// and MCP's `list` give (`page::narrowed`); `q` words in a row's name. Sorted here (`sort`:
/// light, name, kind or area).
#[allow(clippy::too_many_arguments)]
pub fn list_rows(full: &Json, ont: &Ontology, marks: Option<&Marks>, show: Option<&[String]>, narrow: &crate::page::Narrow, q: Option<&str>, sort: &str, offset: usize, limit: usize) -> Json {
    let shown = |k: &str| show.map(|s| s.iter().any(|x| x == k)).unwrap_or(matches!(k, "entity" | "metric" | "source" | "agent"));
    // the names a kind's narrowing lets through; None when nothing narrows (every one)
    let narrowing = narrow.is_set();
    let pass = |k: Listed| -> Option<HashSet<String>> { narrowing.then(|| crate::page::narrowed(ont, k, narrow, marks).unwrap_or_default().into_iter().collect()) };
    let ents = full["entities"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let area_of: HashMap<&str, &str> = ents.iter().filter_map(|e| Some((e["name"].as_str()?, e["area"].as_str().unwrap_or("")))).collect();
    let mut rows: Vec<Json> = Vec::new();
    let space = &full["space"];
    // the space's own reasons: a light can narrow them, nothing else
    if !narrow.narrows_more_than_light() {
        for r in space["reasons"].as_array().into_iter().flatten().rev() {
            rows.push(json!({ "key": "", "name": format!("{} (the space)", space["name"].as_str().unwrap_or("")), "kind": "space", "area": "", "light": r["light"], "reasons": [r] }));
        }
    }
    if shown("entity") {
        let ok = pass(Listed::Entity);
        for e in ents {
            if ok.as_ref().map(|s| !s.contains(e["name"].as_str().unwrap_or(""))).unwrap_or(false) {
                continue;
            }
            let label = e["label"].as_str().unwrap_or("");
            let name = if e["same_label"].as_bool().unwrap_or(false) { format!("{} ({})", label, e["name"].as_str().unwrap_or("")) } else { label.to_string() };
            let mut j = json!({ "key": format!("e:{}", e["name"].as_str().unwrap_or("")), "name": name, "kind": "entity", "area": e["area"], "light": e["light"], "reasons": e.get("reasons").cloned().unwrap_or(json!([])) });
            if let Some(w) = e.get("waiting") {
                j["waiting"] = w.clone();
            }
            // rows read here open in Data & SQL from the List (screen-gaps batch 3)
            if let Some(q) = e["name"].as_str().and_then(|n| crate::data::query_for(ont, n)) {
                j["query"] = q;
            }
            rows.push(j);
        }
    }
    if shown("metric") {
        let ok = pass(Listed::Metric);
        for m in full["metrics"].as_array().into_iter().flatten() {
            if ok.as_ref().map(|s| !s.contains(m["name"].as_str().unwrap_or(""))).unwrap_or(false) {
                continue;
            }
            let area = m["entities"].as_array().into_iter().flatten().filter_map(|n| area_of.get(n.as_str().unwrap_or("")).copied()).next().unwrap_or("");
            rows.push(json!({ "key": format!("m:{}", m["name"].as_str().unwrap_or("")), "name": m["label"], "kind": "metric", "area": area, "light": m["light"], "reasons": m.get("reasons").cloned().unwrap_or(json!([])) }));
        }
    }
    if shown("source") {
        let ok = pass(Listed::Source);
        for s in full["sources"].as_array().into_iter().flatten() {
            if ok.as_ref().map(|x| !x.contains(s["name"].as_str().unwrap_or(""))).unwrap_or(false) {
                continue;
            }
            rows.push(json!({ "key": format!("s:{}", s["name"].as_str().unwrap_or("")), "name": s["name"], "kind": "source", "area": "", "light": s["light"], "reasons": s.get("reasons").cloned().unwrap_or(json!([])) }));
        }
    }
    // agents carry a light and a name, nothing an area, owner or grade could narrow
    if shown("agent") && !narrow.narrows_more_than_light() {
        for a in full["agents"].as_array().into_iter().flatten() {
            if narrow.light.as_deref().map(|l| !(if l == "look" { matches!(a["light"].as_str(), Some("red") | Some("amber")) } else { a["light"] == l })).unwrap_or(false) {
                continue;
            }
            let w = a["waiting"].as_u64().unwrap_or(0);
            let name = format!("{}{}", a["name"].as_str().unwrap_or(""), if a["seen"] == "connection" { " (connection)" } else { "" });
            let reasons = if w > 0 { json!([{ "text": review::plural(w as usize, "proposal") + " waiting" }]) } else { json!([]) };
            rows.push(json!({ "key": format!("a:{}", a["id"].as_str().map(|s| s.to_string()).unwrap_or_else(|| a["id"].to_string())), "name": name, "kind": "agent", "area": "", "light": a["light"], "reasons": reasons }));
        }
    }
    let first_area = |k: Listed, n: &str| ont.entities_of(k, n).first().map(|e| ont.area_word(e)).unwrap_or_default();
    let names_of = |k: Listed, all: Vec<String>| -> Vec<String> { if narrowing { crate::page::narrowed(ont, k, narrow, marks).unwrap_or_default() } else { all } };
    let mark_light = |k: Listed, n: &str| marks.map(|m| m.light(k, n)).unwrap_or(Light::None).word();
    let mark_reasons = |k: Listed, n: &str| marks.map(|m| m.reasons(k, n)).unwrap_or(json!([]));
    if shown("guardrail") {
        for id in names_of(Listed::Guardrail, ont.constraints.keys().cloned().collect()) {
            let Some(c) = ont.constraints.get(&id) else { continue };
            let name = if c.name.trim().is_empty() { c.id.clone() } else { format!("{} {}", c.id, c.name) };
            rows.push(json!({ "key": format!("c:{}", c.id), "name": name, "kind": "guardrail", "area": first_area(Listed::Guardrail, &c.id), "light": mark_light(Listed::Guardrail, &c.id), "reasons": mark_reasons(Listed::Guardrail, &c.id), "severity": c.severity.to_string() }));
        }
    }
    if shown("action") {
        for n in names_of(Listed::Action, ont.actions.keys().cloned().collect()) {
            rows.push(json!({ "key": format!("x:{}", n), "name": words::label(&n), "kind": "action", "area": first_area(Listed::Action, &n), "light": "none", "reasons": [] }));
        }
    }
    if shown("link") {
        for n in names_of(Listed::Link, ont.relationships.iter().map(|r| r.qualified()).collect()) {
            let Some(r) = ont.relationship(&n).into_iter().next() else { continue };
            rows.push(json!({ "key": format!("l:{}", n), "name": format!("{} {} {}", r.from, r.name, r.to), "kind": "link", "area": ont.area_word(&r.from), "light": mark_light(Listed::Link, &n), "reasons": mark_reasons(Listed::Link, &n) }));
        }
    }
    let q = q.map(|q| q.to_lowercase());
    // as before, the light narrows every row when nothing else is asked for (the space's own too)
    let light = narrow.light.as_deref();
    rows.retain(|r| (narrowing || light.map(|l| r["light"] == l).unwrap_or(true)) && q.as_ref().map(|q| r["name"].as_str().unwrap_or("").to_lowercase().contains(q)).unwrap_or(true));
    if narrowing {
        // the space's own reasons, kept above, narrowed by the light like the rest
        rows.retain(|r| r["kind"] != "space" || light.map(|l| if l == "look" { matches!(r["light"].as_str(), Some("red") | Some("amber")) } else { r["light"] == l }).unwrap_or(true));
    }
    let rank = |l: &Json| match l.as_str() {
        Some("red") => 0,
        Some("amber") => 1,
        Some("green") => 2,
        _ => 3,
    };
    let s = |r: &Json, k: &str| crate::page::collate(r[k].as_str().unwrap_or(""));
    match sort {
        "name" => rows.sort_by_cached_key(|r| s(r, "name")),
        "kind" => rows.sort_by_cached_key(|r| (s(r, "kind"), s(r, "name"))),
        "area" => rows.sort_by_cached_key(|r| (s(r, "area"), s(r, "name"))),
        _ => rows.sort_by_cached_key(|r| (rank(&r["light"]), s(r, "name"))),
    }
    let total = rows.len();
    let page: Vec<Json> = rows.into_iter().skip(offset).take(limit).collect();
    json!({ "version": full["version"], "total": total, "offset": offset, "rows": page })
}

/// The List's rows for a search (screen-gaps batch 5, Find #4, "See all N"): one row per hit of
/// `page::found`, the jump list's own hits, in its order (`sort=found`) or sorted by name, kind,
/// area or light. Entities, guardrails, links, metrics, actions and sources carry the key the
/// List selects and opens them by, with their light; words, functions, fields, areas, field
/// sets and owners carry `hit` (kind and name), which the page opens as the jump list does.
pub fn found_rows(full: &Json, ont: &Ontology, marks: Option<&Marks>, hits: Vec<Json>, sort: &str, offset: usize, limit: usize) -> Json {
    let by_name = |k: &str| -> HashMap<String, &Json> { full[k].as_array().into_iter().flatten().filter_map(|e| Some((e["name"].as_str()?.to_string(), e))).collect() };
    let (ents, mets, srcs) = (by_name("entities"), by_name("metrics"), by_name("sources"));
    let first_area = |k: Listed, n: &str| ont.entities_of(k, n).first().map(|e| ont.area_word(e)).unwrap_or_default();
    let mark_light = |k: Listed, n: &str| marks.map(|m| m.light(k, n)).unwrap_or(Light::None).word();
    let mark_reasons = |k: Listed, n: &str| marks.map(|m| m.reasons(k, n)).unwrap_or(json!([]));
    let mut rows: Vec<Json> = Vec::new();
    for (i, h) in hits.iter().enumerate() {
        let name = h["name"].as_str().unwrap_or("").to_string();
        let snippet = h["snippet"].clone();
        let hit = |kind: &str| json!({ "kind": kind, "name": name, "entity": h.get("entity"), "property": h.get("property") });
        let mut row = match h["kind"].as_str().unwrap_or("") {
            "type" => {
                let e = ents.get(&name);
                let label = e.and_then(|e| e["label"].as_str()).unwrap_or(&name);
                let shown = if e.map(|e| e["same_label"].as_bool().unwrap_or(false)).unwrap_or(false) { format!("{} ({})", label, name) } else { label.to_string() };
                let mut j = json!({ "key": format!("e:{}", name), "name": shown, "kind": "entity", "area": ont.area_word(&name), "light": e.map(|e| e["light"].clone()).unwrap_or(json!("none")), "reasons": e.and_then(|e| e.get("reasons").cloned()).unwrap_or(json!([])) });
                if let Some(q) = crate::data::query_for(ont, &name) {
                    j["query"] = q;
                }
                j
            }
            "constraint" => {
                let Some(c) = ont.constraints.get(&name) else { continue };
                let shown = if c.name.trim().is_empty() { c.id.clone() } else { format!("{} {}", c.id, c.name) };
                json!({ "key": format!("c:{}", c.id), "name": shown, "kind": "guardrail", "area": first_area(Listed::Guardrail, &c.id), "light": mark_light(Listed::Guardrail, &c.id), "reasons": mark_reasons(Listed::Guardrail, &c.id), "severity": c.severity.to_string() })
            }
            "relationship" => {
                let Some(r) = ont.relationship(&name).into_iter().next() else { continue };
                json!({ "key": format!("l:{}", name), "name": format!("{} {} {}", r.from, r.name, r.to), "kind": "link", "area": ont.area_word(&r.from), "light": mark_light(Listed::Link, &name), "reasons": mark_reasons(Listed::Link, &name) })
            }
            "metric" => {
                let m = mets.get(&name);
                json!({ "key": format!("m:{}", name), "name": m.map(|m| m["label"].clone()).unwrap_or(json!(words::label(&name))), "kind": "metric", "area": first_area(Listed::Metric, &name), "light": m.map(|m| m["light"].clone()).unwrap_or(json!("none")), "reasons": m.and_then(|m| m.get("reasons").cloned()).unwrap_or(json!([])) })
            }
            "action" => json!({ "key": format!("x:{}", name), "name": words::label(&name), "kind": "action", "area": first_area(Listed::Action, &name), "light": "none", "reasons": [] }),
            "source" => {
                let x = srcs.get(&name);
                json!({ "key": format!("s:{}", name), "name": name, "kind": "source", "area": "", "light": x.map(|x| x["light"].clone()).unwrap_or(json!("none")), "reasons": x.and_then(|x| x.get("reasons").cloned()).unwrap_or(json!([])) })
            }
            "term" => json!({ "key": "", "hit": hit("term"), "name": format!("“{}” → {}", name, h["means"].as_str().unwrap_or("")), "kind": "word", "area": h["area"].as_str().unwrap_or(""), "light": "none", "reasons": [] }),
            "function" => json!({ "key": "", "hit": hit("function"), "name": words::label(&name), "kind": "function", "area": first_area(Listed::Function, &name), "light": "none", "reasons": [] }),
            "field" => json!({ "key": "", "hit": hit("field"), "name": name, "kind": "field", "area": h["area"].as_str().unwrap_or(""), "light": "none", "reasons": [] }),
            "area" => json!({ "key": "", "hit": hit("area"), "name": name, "kind": "area", "area": name, "light": "none", "reasons": [] }),
            "field_set" => json!({ "key": "", "hit": hit("field_set"), "name": name, "kind": "field set", "area": "", "light": "none", "reasons": [] }),
            "owner" => json!({ "key": "", "hit": hit("owner"), "name": name, "kind": "owner", "area": "", "light": "none", "reasons": [] }),
            _ => continue,
        };
        row["snippet"] = snippet;
        row["at"] = json!(i);
        rows.push(row);
    }
    let rank = |l: &Json| match l.as_str() {
        Some("red") => 0,
        Some("amber") => 1,
        Some("green") => 2,
        _ => 3,
    };
    let s = |r: &Json, k: &str| crate::page::collate(r[k].as_str().unwrap_or(""));
    match sort {
        "name" => rows.sort_by_cached_key(|r| s(r, "name")),
        "kind" => rows.sort_by_cached_key(|r| (s(r, "kind"), r["at"].as_u64())),
        "area" => rows.sort_by_cached_key(|r| (s(r, "area"), r["at"].as_u64())),
        "light" => rows.sort_by_cached_key(|r| (rank(&r["light"]), r["at"].as_u64())),
        _ => {}
    }
    let total = rows.len();
    let page: Vec<Json> = rows.into_iter().skip(offset).take(limit).collect();
    json!({ "version": full["version"], "total": total, "offset": offset, "rows": page, "found": true })
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_named_tokens_activity_is_named_by_its_token() {
        assert_eq!(super::activity_agent("agent via MCP (token \"nightly\", made 5 Dec)").map(|(_, n)| n).as_deref(), Some("nightly (token)"));
        assert_eq!(super::activity_agent("agent via MCP (Claude Code)").map(|(_, n)| n).as_deref(), Some("an agent (MCP)"));
        assert_eq!(super::activity_agent("agent via MCP (connection \"ChatGPT\", approved 27 Nov)"), None);
        // a bound caller's tail (#68) is the same agent, not a second card
        assert_eq!(super::activity_agent("agent via MCP (token \"nightly\", made 5 Dec) as Restock bot"), super::activity_agent("agent via MCP (token \"nightly\", made 5 Dec)"));
        assert_eq!(super::activity_agent("agent via MCP (Claude Code) as Assistant"), super::activity_agent("agent via MCP (Claude Code)"));
        assert_eq!(super::activity_agent("agent via MCP (connection \"ChatGPT\", approved 27 Nov) as support-agent"), None);
        // a host's sign-in (#73): one card per sign-in, whoever it verified
        assert_eq!(super::activity_agent("agent via MCP (host \"acme-sign-in\") as support-agent").map(|(_, n)| n).as_deref(), Some("acme-sign-in (host)"));
        assert_eq!(super::activity_agent("agent via MCP (host \"acme-sign-in\") as sam"), super::activity_agent("agent via MCP (host \"acme-sign-in\")"));
    }

    #[test]
    fn each_area_is_placed_from_its_most_important_entity_out_along_its_links() {
        // A (most important) links to C; B is alone; K is a kind of A; D is in another area
        let full = json!({
            "areas": [{ "name": "One" }, { "name": "Two" }],
            "entities": [
                { "name": "A", "area": "One" }, { "name": "B", "area": "One" }, { "name": "C", "area": "One" },
                { "name": "K", "area": "One" }, { "name": "D", "area": "Two" },
            ],
            "links": [[0, 2, "to_c", "many-to-one", true], [2, 4, "to_d", "many-to-one", true], [1, "Gone", "x", "many-to-one", false]],
            "kind_links": [{ "kind": "K", "of": "A" }],
        });
        let p = placement(&full);
        assert_eq!(p, vec![("One".to_string(), vec!["A".into(), "K".into(), "C".into(), "B".into()]), ("Two".to_string(), vec!["D".into()])]);
        let far = far(&full);
        assert_eq!(far["partial"], true);
        assert_eq!(far["area_links"], json!([["One", "Two", 1]]));
        assert_eq!(far["entities"].as_array().unwrap().len(), 5, "small areas are sent whole (at least 3 a place)");
        let s = slice(&full, &HashSet::from(["C".to_string()]));
        assert_eq!(s["links"].as_array().unwrap().len(), 2, "both links touching C");
    }

    use super::*;

    #[test]
    fn icons_come_from_the_first_word_that_matches() {
        assert_eq!(icon_for("PromoSale", None), ("receipt", "name: sale".to_string()));
        assert_eq!(icon_for("Customer", None).0, "person");
        assert_eq!(icon_for("Warehouse", None).0, "pin");
        assert_eq!(icon_for("Carrier", None).0, "building");
        assert_eq!(icon_for("Thing", None).0, "cube");
        assert_eq!(icon_for("CampaignOrder", None).0, "receipt", "the table's order decides, not the name's");
        assert_eq!(icon_for("Widget", Some("from_user")), ("document", "source: files people give agents".to_string()));
        assert_eq!(icon_for("Orders", None).0, "receipt", "a plural counts");
        assert_eq!(source_icon("from_user"), "paperclip");
        assert_eq!(source_icon("bigquery"), "cylinder");
    }

    #[test]
    fn identifiers_leave_out_sql_words_and_strings() {
        assert_eq!(identifiers("count(distinct order_id)"), vec!["order_id"]);
        assert_eq!(identifiers("status = 'paid' and refunded = false"), vec!["status", "refunded"]);
    }

    #[test]
    fn importance_adds_up_with_reasons() {
        let (score, why) = importance(&Signals { metrics: 1, kinds: 0, links: 0, light: Light::Amber, waiting: false, has_data: true, changed: true });
        assert_eq!(score, 10);
        assert_eq!(why, vec!["counted by a metric (+4)", "needs a look (+3)", "has data (+1)", "changed this week (+2)"]);
        assert_eq!(importance(&Signals { metrics: 0, kinds: 0, links: 9, light: Light::None, waiting: false, has_data: false, changed: false }).0, 6, "links count up to 6");
    }

    #[test]
    fn monograms_are_a_letter_never_a_logo() {
        assert_eq!(monogram("ChatGPT"), "C");
        assert_eq!(monogram("  9lives"), "9");
        assert_eq!(monogram("—"), "A");
    }

    fn space(tag: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, Ontology) {
        let d = std::env::temp_dir().join(format!("lorefile-plane-unit-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        (d, ont)
    }

    const TWO: [(&str, &str); 4] = [
        ("ontology.yaml", "name: t\nformat: 5\n"),
        ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: x\n"),
        ("types/order.yaml", "entity: Order\ndescription: o\nproperties: { order_id: { type: string, key: true, description: id }, total: { type: number, description: t }, channel: { type: string, description: c } }\nsource: { connection: wh, table: orders, key: order_id }\n"),
        ("types/payout.yaml", "entity: Payout\ndescription: p\nproperties: { payout_id: { type: string, key: true, description: id }, commission: { type: number, description: c } }\nsource: { connection: wh, table: payouts, key: payout_id }\n"),
    ];

    #[test]
    fn metrics_count_the_entities_their_sources_bind() {
        let mut files = TWO.to_vec();
        files.push(("logic/m.yaml", "metrics:\n  - metric: orders\n    description: o\n    owner: x\n    source: { connection: wh, table: orders, measure: count(distinct order_id) }\n  - metric: earned\n    description: e\n    owner: x\n    variants:\n      - { when: channel = 'shop', source: { connection: wh, table: orders, measure: sum(total) } }\n      - { when: channel = 'affiliate', source: { connection: wh, table: payouts, measure: sum(commission) } }\n  - metric: margin\n    description: m\n    owner: x\n    sql: select 1\n"));
        let (d, ont) = space("metrics", &files);
        let m = |n: &str| ont.metrics.get(n).unwrap();
        assert_eq!(metric_entities(m("orders"), &ont), vec!["Order"]);
        assert_eq!(metric_uses(m("orders"), &ont, &["Order".to_string()]), vec![("order_id".to_string(), "counts")]);
        assert_eq!(metric_entities(m("earned"), &ont), vec!["Order", "Payout"], "a variant on each source: both");
        assert!(metric_entities(m("margin"), &ont).is_empty(), "SQL only: tied to no entity");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_metric_over_a_kinds_slice_belongs_to_the_deepest_kind_it_filters_to() {
        let mut files = TWO.to_vec();
        files[0] = ("ontology.yaml", "name: t\nformat: 5\n");
        files.push(("types/shop_order.yaml", "entity: ShopOrder\ndescription: s\nextends: Order\nwhere: { channel: shop }\n"));
        files.push(("types/wholesale_order.yaml", "entity: WholesaleOrder\ndescription: w\nextends: Order\nsource: { connection: wh, table: wholesale, key: order_id }\n"));
        files.push(("types/big_shop_order.yaml", "entity: BigShopOrder\ndescription: b\nextends: ShopOrder\nproperties: { total: { type: number, description: big } }\nwhere: { total: 100 }\n"));
        files.push(("logic/m.yaml", "metrics:\n  - metric: shop\n    description: s\n    owner: x\n    source: { connection: wh, table: orders, measure: sum(total), filter: \"channel = 'shop' and refunded = false\" }\n  - metric: all\n    description: a\n    owner: x\n    source: { connection: wh, table: orders, measure: sum(total) }\n  - metric: other\n    description: o\n    owner: x\n    source: { connection: wh, table: orders, measure: sum(total), filter: \"channel = 'affiliate'\" }\n  - metric: big\n    description: b\n    owner: x\n    source: { connection: wh, table: orders, measure: sum(total), filter: \"total = 100 AND channel = 'shop'\" }\n"));
        let (d, ont) = space("kinds", &files);
        let m = |n: &str| ont.metrics.get(n).unwrap();
        assert_eq!(metric_entities(m("shop"), &ont), vec!["ShopOrder"], "every equality of the kind is in the filter");
        assert_eq!(metric_entities(m("all"), &ont), vec!["Order"], "no filter: the parent");
        assert_eq!(metric_entities(m("other"), &ont), vec!["Order"], "another value: the parent");
        assert_eq!(metric_entities(m("big"), &ont), vec!["BigShopOrder"], "the deepest kind wins");
        // describe of the metric says which kinds its number already includes (decision 11)
        let all = ont.metric_kinds_note(m("all")).unwrap();
        assert!(all.starts_with("Counts Order's rows, so it includes ShopOrders (where channel is shop) and BigShopOrders"), "{}", all);
        assert!(all.ends_with("It does not include WholesaleOrder's separate rows: never add the two."), "{}", all);
        assert!(ont.metric_kinds_note(m("big")).is_none(), "BigShopOrder has no kinds");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn agents_are_the_connections_that_reach_this_space_and_channels_seen_in_activity() {
        let (d, ont) = space("agents", &TWO);
        let report = crate::validate::validate(&ont);
        let conns = vec![
            json!({ "id": "c1", "name": "ChatGPT", "space": null, "last_used": "2026-11-27T10:00:00Z", "writes": "wait", "scopes": ["lorefile:read"] }),
            json!({ "id": "c2", "name": "Codex", "space": "here", "last_used": null, "writes": "wait" }),
            json!({ "id": "c3", "name": "Elsewhere", "space": "other", "last_used": null, "writes": "wait" }),
            json!({ "id": "c4", "name": "<img src=x onerror=alert(1)>", "space": null }),
        ];
        let activity = vec![
            json!({ "at": "2026-11-27T09:00:00Z", "who": "agent via MCP (connection \"ChatGPT\", approved 27 Nov)", "text": "saved", "file": "types/order.yaml" }),
            json!({ "at": "2026-11-26T09:00:00Z", "who": "agent via MCP", "text": "saved", "file": "types/payout.yaml" }),
            json!({ "at": "2026-11-26T09:00:00Z", "who": "Vinay via page", "text": "accepted", "file": "trust.yaml" }),
        ];
        let inp = Input {
            ont: &ont, report: &report, space: SpaceInfo { id: "here", name: "here", builtin: false, editable: true },
            proposals: &[], activity: &activity, connections: &conns, git_changed: None,
            today: chrono::NaiveDate::from_ymd_opt(2026, 11, 27).unwrap(), version: "v".into(),
        };
        let p = plane(&inp, &mut |_| json!({}));
        let names: Vec<&str> = p["agents"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["ChatGPT", "Codex", "<img src=x onerror=alert(1)>", "an agent (MCP)"], "bound elsewhere: not shown; a person: never an agent");
        let chat = &p["agents"][0];
        assert_eq!((chat["monogram"].as_str(), chat["seen"].as_str()), (Some("C"), Some("connection")));
        assert_eq!(chat["recent"], json!([{ "entity": "Order", "how": "saved" }]));
        let stdio = &p["agents"][3];
        assert_eq!((stdio["seen"].as_str(), stdio["recent"][0]["entity"].as_str()), (Some("activity"), Some("Payout")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_worst_light_wins() {
        assert_eq!(light_of(&[], Light::Green), Light::Green);
        assert_eq!(light_of(&[Reason::new(Light::Amber, "W109", "x")], Light::Green), Light::Amber);
        assert_eq!(light_of(&[Reason::new(Light::Amber, "a", "x"), Reason::new(Light::Red, "E", "y")], Light::None), Light::Red);
    }
}
