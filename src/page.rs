//! What the page loads (readiness spec, Part 3 and work package 5).
//!
//! A space of more than `ontology::LARGE` entities gets a small first answer from
//! `/api/summary`: the counts, the areas, the numbers the contents and "What to do next" show,
//! a few examples, and no lists. Every list then comes from `GET /api/list`, filtered, sorted
//! and paged here with the same filters MCP's `list` takes (`Ontology::select`), 100 rows at a
//! time. A small space keeps the whole answer it always had, and its lists come from the same
//! `/api/list`, so both sizes draw a list the same way.
//!
//! Never a row value: names, words and grades only, as everywhere else.

use crate::ontology::{Filter, Listed, Ontology};
use crate::schema::TypeDef;
use crate::spaces::Loaded;
use crate::trust::Kind as TKind;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};

/// Rows in one page of a list, unless the page asks for another number.
pub const PAGE: usize = 100;
/// The most rows one answer carries.
pub const MOST: usize = 500;
/// The diagnostics a large space's first answer carries (errors first); the rest are a list.
const FIRST_DIAGS: usize = 200;

/// A space the page loads in pages: the same line as MCP's map (readiness spec, decision 4).
pub fn paged(ont: &Ontology) -> bool {
    ont.is_large()
}

/// One entity as the page shows it in a list: exactly what `/api/summary` has always sent for
/// each entity.
pub fn type_row(ont: &Ontology, t: &TypeDef) -> Json {
    let fields = t.properties.len();
    // a field a kind gets from its parent is the parent's to describe
    let described = fields - t.own_properties().filter(|(_, p)| p.normalize().description.trim().is_empty()).count();
    json!({
        "name": t.name, "domain": ont.domain_of(&t.name), "description": t.description, "file": t.file, "key": t.key_property(),
        "fields": fields, "described": described, "has_source": has_source(ont, t),
        "source_kind": t.source.as_ref().and_then(|s| ont.sources.get(&s.connection)).map(|s| s.kind.clone()),
        "source_connection": t.source.as_ref().map(|s| s.connection.clone()),
        "source_table": t.source.as_ref().map(|s| s.table.clone()),
        "owner": t.owner, "tags": t.tags, "iri": ont.iri_type(&t.name),
        "extends": t.parent, "kinds": ont.kinds_of(&t.name), "where": t.is_where_kind().then(|| crate::ontology::Ontology::where_words(&t.where_all)),
    })
}

/// Rows behind it: its own source or inline rows, or its parent's when it picks the parent's rows.
fn has_source(ont: &Ontology, t: &TypeDef) -> bool {
    t.source.is_some() || !t.instances.is_empty() || t.rows_of.as_ref().and_then(|b| ont.types.get(b)).map(|b| b.source.is_some() || !b.instances.is_empty()).unwrap_or(false)
}

/// How many of an entity's fields have plain words, of how many.
fn described(t: &TypeDef) -> (usize, usize) {
    let fields = t.properties.len();
    (fields - t.own_properties().filter(|(_, p)| p.normalize().description.trim().is_empty()).count(), fields)
}

/// One graded thing as `GET /api/trust` lists it: the grade, who and when, its kind and name.
fn grade(ont: &Ontology, k: TKind, name: &str) -> Json {
    let mut j = ont.graded.get(k, name).to_json(k);
    j["kind"] = json!(k);
    j["name"] = json!(name);
    j
}

/// "refund_order" → "Refund order", as the page writes an action's name.
fn human(s: &str) -> String {
    let s = s.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The areas as the contents list them: the ones ontology.yaml names, in its order, then
/// "Other" for entities in none of them ("Types" when it names none). Each entity's place.
struct Areas {
    names: Vec<String>,
    of: HashMap<String, usize>,
}

impl Areas {
    fn of(ont: &Ontology) -> Areas {
        let mut names: Vec<String> = ont.manifest.domains.iter().map(|d| d.name.clone()).collect();
        let at: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let rest = names.len();
        let mut of = HashMap::new();
        let mut any_rest = false;
        for t in ont.types.values() {
            let i = ont.domain_of(&t.name).and_then(|d| at.get(d.as_str()).copied()).unwrap_or(rest);
            any_rest |= i == rest;
            of.insert(t.name.clone(), i);
        }
        if any_rest {
            names.push(if rest == 0 { "Types".into() } else { "Other".into() });
        }
        Areas { names, of }
    }
    fn place(&self, entity: &str) -> usize {
        self.of.get(entity).copied().unwrap_or(self.names.len())
    }
    fn word(&self, entity: &str) -> &str {
        self.names.get(self.place(entity)).map(|s| s.as_str()).unwrap_or("Other")
    }
}

/// An entity's line of parents, the oldest first and itself last (at most 8), as the Entities
/// index sorts and indents it.
fn chain(ont: &Ontology, name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    let mut cur = ont.types.get(name).and_then(|t| t.parent.clone());
    while let Some(p) = cur {
        if out.len() >= 8 || out.contains(&p) {
            break;
        }
        cur = ont.types.get(&p).and_then(|t| t.parent.clone());
        out.insert(0, p);
    }
    out
}

/// A sort key close to the browser's `localeCompare` (Unicode's root collation) for names and
/// paths like these, so a list sorted here reads as the page sorted it before: case-blind,
/// punctuation before digits before letters, `_` before `-` before `.` before `/`.
pub fn collate(s: &str) -> (Vec<(u8, u32)>, String) {
    const PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    let key = s
        .chars()
        .map(|c| {
            if c.is_whitespace() {
                (0, 0)
            } else if let Some(i) = PUNCT.find(c) {
                (1, i as u32)
            } else if c.is_ascii_digit() {
                (2, c as u32)
            } else if c.is_alphabetic() {
                (3, c.to_lowercase().next().unwrap_or(c) as u32)
            } else {
                (4, c as u32)
            }
        })
        .collect();
    (key, s.to_string())
}

fn fold(s: &str) -> (Vec<(u8, u32)>, String) {
    collate(s)
}

// ---------------------------------------------------------------------------
// The first answer
// ---------------------------------------------------------------------------

/// What "What to do next", the contents and the plate's caption count: the page's `facts()`,
/// worked out here for a large space, with a few of each to name.
fn facts(ont: &Ontology) -> Json {
    let (mut gap, mut gap_sample, mut unbound, mut unbound_sample) = (0usize, Vec::new(), 0usize, Vec::new());
    let (mut total_fields, mut total_described) = (0usize, 0usize);
    for t in ont.types.values() {
        let (d, f) = described(t);
        total_fields += f;
        total_described += d;
        if d < f {
            gap += 1;
            if gap_sample.len() < 5 {
                gap_sample.push(type_row(ont, t));
            }
        }
        if !has_source(ont, t) {
            unbound += 1;
            if unbound_sample.len() < 5 {
                unbound_sample.push(type_row(ont, t));
            }
        }
    }
    let links = ont.relationships.len();
    let no_sentence = ont.relationships.iter().filter(|r| r.description.trim().is_empty()).count();
    let unowned: Vec<&crate::schema::Constraint> = ont.constraints.values().filter(|c| c.owner.is_empty()).collect();
    let metrics_unowned: Vec<&crate::schema::MetricDef> = ont.metrics.values().filter(|m| m.owner.is_empty()).collect();
    let types = ont.types.len();
    // the page's meter, the same sum: words on fields, sentences on links, data behind entities
    let tf = total_fields.max(1) as f64;
    let ready = if types == 0 {
        0
    } else {
        let links_part = if links > 0 { (links - no_sentence) as f64 / links as f64 } else { 1.0 };
        let data_part = (types - unbound) as f64 / types as f64;
        (100.0 * ((total_described as f64 / tf) * 0.5 + links_part * 0.3 + data_part * 0.2)).round() as i64
    };
    json!({
        "gap_types": gap, "gap_sample": gap_sample,
        "unbound": unbound, "unbound_sample": unbound_sample,
        "links_without_sentence": no_sentence,
        "guardrails_without_owner": unowned.len(),
        "guardrails_without_owner_sample": unowned.iter().take(8).map(|c| json!(c)).collect::<Vec<_>>(),
        "metrics_without_owner": metrics_unowned.len(),
        "metrics_without_owner_sample": metrics_unowned.iter().take(5).map(|m| crate::serve::metric_json(m, ont)).collect::<Vec<_>>(),
        "ready": ready,
    })
}

/// A large space's first answer (`/api/summary`), without the space's own keys (the server
/// adds those): the same keys as the whole answer, the long lists left empty, and `paged` with
/// the counts, the facts and a few examples. Kept under 300 KB at 5,000 entities.
pub fn first_answer(st: &Loaded, pending: usize) -> Json {
    let ont = &st.ont;
    let areas = Areas::of(ont);
    let mut counts = vec![0usize; areas.names.len()];
    for t in ont.types.values() {
        if let Some(c) = counts.get_mut(areas.place(&t.name)) {
            *c += 1;
        }
    }
    let mut domains: Vec<Json> = ont
        .manifest
        .domains
        .iter()
        .enumerate()
        .map(|(i, d)| json!({ "name": d.name, "description": d.description, "types": [], "color": d.color, "count": counts.get(i).copied().unwrap_or(0) }))
        .collect();
    if areas.names.len() > ont.manifest.domains.len() {
        domains.push(json!({ "name": areas.names.last(), "description": "", "types": [], "count": counts.last().copied().unwrap_or(0) }));
    }
    // ontology.yaml's lists of entities per area are long and the page reads none of them
    let mut manifest = serde_json::to_value(&ont.manifest).unwrap_or(json!({}));
    if let Some(ds) = manifest.get_mut("domains").and_then(|d| d.as_array_mut()) {
        for d in ds {
            if let Some(o) = d.as_object_mut() {
                o.remove("types");
            }
        }
    }
    let orphans: Vec<Json> = ont.graded.orphans.iter().take(50).map(|(k, n, r)| json!({ "kind": k, "name": n, "grade": r.grade.word() })).collect();
    let trust = json!({ "file": ont.graded.has_file, "counts": ont.graded.counts(), "items": [], "orphans": orphans, "paged": true });
    let diags = &st.report.diags;
    let errors = diags.iter().filter(|d| d.level == crate::validate::Level::Error).count();
    let mut first: Vec<&crate::validate::Diag> = diags.iter().filter(|d| d.level == crate::validate::Level::Error).collect();
    first.extend(diags.iter().filter(|d| d.level != crate::validate::Level::Error));
    first.truncate(FIRST_DIAGS);
    let mut constraint_files: Vec<&str> = ont.constraints.values().map(|c| c.file.as_str()).collect();
    constraint_files.sort();
    constraint_files.dedup();
    let advice = crate::validate::advise(ont);
    let advice_n = advice.len();
    let first_type = ont.types.values().next();
    let bound = ont.types.values().find(|t| has_source(ont, t));
    json!({
        "trust": trust,
        "manifest": manifest,
        "stats": ont.stats(),
        "types": [],
        "proposals_pending": pending,
        "domains": domains,
        "relationships": [],
        "constraints": [],
        "constraint_files": constraint_files.iter().take(300).collect::<Vec<_>>(),
        "actions": [],
        "sources": ont.sources.values().take(200).collect::<Vec<_>>(),
        "glossary": [],
        "metrics": [],
        "functions": [],
        "files": [],
        "diagnostics": first,
        "advice": advice.into_iter().take(100).collect::<Vec<_>>(),
        "paged": {
            "counts": {
                "entities": ont.types.len(), "links": ont.relationships.len(), "guardrails": ont.constraints.len(),
                "actions": ont.actions.len(), "metrics": ont.metrics.len(), "functions": ont.functions.len(),
                "sources": ont.sources.len(), "words": ont.glossary.len(), "files": ont.files.len(),
                "areas": areas.names.len(), "constraint_files": constraint_files.len(),
                "errors": errors, "warnings": diags.len() - errors, "diagnostics": diags.len(), "advice": advice_n,
            },
            "facts": facts(ont),
            // a few of each, for "How to use it" and the forms' first choices
            "samples": {
                "types": ont.types.values().take(5).map(|t| type_row(ont, t)).collect::<Vec<_>>(),
                "first": first_type.map(|t| t.name.clone()),
                "bound": bound.map(|t| type_row(ont, t)),
                "links": ont.relationships.iter().take(3).collect::<Vec<_>>(),
                "terms": ont.glossary.iter().take(3).collect::<Vec<_>>(),
                "metrics": ont.metrics.values().take(5).map(|m| crate::serve::metric_json(m, ont)).collect::<Vec<_>>(),
                "functions": ont.functions.values().take(5).collect::<Vec<_>>(),
                "actions": ont.actions.values().take(3).collect::<Vec<_>>(),
            },
        },
    })
}

// ---------------------------------------------------------------------------
// GET /api/list
// ---------------------------------------------------------------------------

fn param<'a>(p: &'a HashMap<String, String>, k: &str) -> Option<&'a str> {
    p.get(k).map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// One page of one kind of thing, filtered and sorted here.
///
/// `kind`: entity, link, guardrail, action, metric, function, source, word, area (as MCP's
/// `list`), or file, diagnostic, graded (the page's own). Filters: `area`, `owner`, `grade`,
/// `severity`, `about`, `q` (as `list`), `name` (exact names, comma-separated), `not_area`
/// (entities outside one area), `level` and `code` (diagnostics), `review=1` (graded things
/// that need a person). `sort`: the screen's own order when left out, or `name`. `offset`,
/// `limit` (100, at most 500); `count=1` answers the total alone. `detail=1` on entities adds
/// what one entity's page needs besides `describe`.
pub fn list(st: &Loaded, p: &HashMap<String, String>) -> Result<Json, String> {
    let ont = &st.ont;
    let word = param(p, "kind").ok_or_else(|| format!("say which kind: kind={}, file, diagnostic or graded", Listed::WORDS))?.to_ascii_lowercase();
    let offset: usize = param(p, "offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let limit: usize = param(p, "limit").and_then(|v| v.parse().ok()).unwrap_or(PAGE).clamp(1, MOST);
    let only_count = param(p, "count") == Some("1");
    let detail = param(p, "detail") == Some("1");
    let q = param(p, "q").map(|s| s.to_lowercase());

    let (kind, total, rows): (String, usize, Vec<Json>) = match word.as_str() {
        "file" | "files" => {
            let mut files: Vec<&String> = ont.files.iter().filter(|f| q.as_ref().map(|q| f.to_lowercase().contains(q)).unwrap_or(true)).collect();
            // the files at the root first, then by name
            files.sort_by_cached_key(|f| (f.contains('/'), fold(f)));
            let n = files.len();
            ("file".into(), n, files.into_iter().skip(offset).take(limit).map(|f| json!(f)).collect())
        }
        "diagnostic" | "diagnostics" | "problem" | "problems" => {
            let level = param(p, "level").map(|s| s.to_ascii_lowercase());
            let code = param(p, "code").map(|s| s.to_ascii_uppercase());
            let ds: Vec<&crate::validate::Diag> = st
                .report
                .diags
                .iter()
                .filter(|d| level.as_ref().map(|l| serde_json::to_value(d.level).ok().and_then(|v| v.as_str().map(|s| s == l)).unwrap_or(false)).unwrap_or(true))
                .filter(|d| code.as_ref().map(|c| d.code == c.as_str()).unwrap_or(true))
                .filter(|d| q.as_ref().map(|q| format!("{} {} {}", d.code, d.message, d.file).to_lowercase().contains(q)).unwrap_or(true))
                .collect();
            let n = ds.len();
            ("diagnostic".into(), n, ds.into_iter().skip(offset).take(limit).map(|d| json!(d)).collect())
        }
        "graded" | "grade" | "grades" => {
            let review = param(p, "review") == Some("1");
            let want = param(p, "grade").map(|s| s.to_ascii_lowercase());
            let items: Vec<Json> = ont
                .graded
                .list()
                .into_iter()
                .filter(|j| !review || j["grade"] == "proposed" || j.get("changed_since").is_some())
                .filter(|j| want.as_ref().map(|g| j["grade"].as_str() == Some(g.as_str())).unwrap_or(true))
                .filter(|j| q.as_ref().map(|q| j["name"].as_str().unwrap_or("").to_lowercase().contains(q)).unwrap_or(true))
                .collect();
            let n = items.len();
            ("graded".into(), n, items.into_iter().skip(offset).take(limit).collect())
        }
        w => {
            let k = Listed::parse(w).ok_or_else(|| format!("unknown kind '{}': {}, file, diagnostic or graded", w, Listed::WORDS))?;
            let filter = Filter {
                area: param(p, "area").map(str::to_string),
                owner: param(p, "owner").map(str::to_string),
                grade: param(p, "grade").map(str::to_string),
                severity: param(p, "severity").map(str::to_string),
                about: param(p, "about").map(str::to_string),
                q: param(p, "q").map(str::to_string),
            };
            let mut names = ont.select(k, &filter)?;
            if let Some(want) = param(p, "name") {
                let set: HashSet<&str> = want.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
                names.retain(|n| set.contains(n.as_str()));
            }
            let areas = Areas::of(ont);
            if let (Listed::Entity, Some(out)) = (k, param(p, "not_area")) {
                names.retain(|n| areas.word(n) != out);
            }
            sort(ont, k, &areas, &mut names, param(p, "sort"));
            let n = names.len();
            let area_counts = if k == Listed::Area { ont.area_counts() } else { HashMap::new() };
            let rows = names.iter().skip(offset).take(limit).filter_map(|name| row(ont, k, &areas, &area_counts, name, detail)).collect();
            (k.word().to_string(), n, rows)
        }
    };
    if only_count {
        return Ok(json!({ "kind": kind, "total": total }));
    }
    let next = (offset + rows.len() < total).then_some(offset + rows.len());
    let mut j = json!({ "kind": kind, "total": total, "offset": offset, "limit": limit, "next": next, "rows": rows });
    if kind == "guardrail" {
        // the Guardrails screen's chips count every guardrail by severity, whatever the filter
        let mut by = serde_json::Map::new();
        for sev in ["block", "warn", "info"] {
            by.insert(sev.into(), json!(ont.constraints.values().filter(|c| c.severity.to_string() == sev).count()));
        }
        j["by_severity"] = Json::Object(by);
    }
    Ok(j)
}

/// The order a screen shows: entities by area and then under their parents, links under the
/// entity they start at, guardrails under what they are checked on; the rest as the files
/// have them. `sort=name` sorts any kind by name.
fn sort(ont: &Ontology, k: Listed, areas: &Areas, names: &mut Vec<String>, by: Option<&str>) {
    if by == Some("name") {
        names.sort_by_cached_key(|n| fold(n));
        return;
    }
    match k {
        Listed::Entity => names.sort_by_cached_key(|n| (areas.place(n), fold(&chain(ont, n).join("/")))),
        Listed::Link => {
            // a link from an entity that does not exist has no group: the compiler names it
            names.retain(|n| n.split_once('.').map(|(from, _)| ont.types.contains_key(from)).unwrap_or(false));
            names.sort_by_cached_key(|n| n.split_once('.').and_then(|(from, _)| ont.types.get_index_of(from)).unwrap_or(usize::MAX));
        }
        Listed::Guardrail => {
            let mut first: HashMap<String, usize> = HashMap::new();
            for (i, n) in names.iter().enumerate() {
                if let Some(c) = ont.constraints.get(n) {
                    first.entry(c.applies_to.clone()).or_insert(i);
                }
            }
            names.sort_by_cached_key(|n| ont.constraints.get(n).and_then(|c| first.get(&c.applies_to).copied()).unwrap_or(usize::MAX));
        }
        _ => {}
    }
}

/// "when linking Order to Customer", "when running refund order", or "whenever an action
/// touches a Order": when a guardrail is checked, in the page's words.
fn when_words(ont: &Ontology, applies_to: &str) -> String {
    let rel = ont.relationships.iter().find(|r| r.name == applies_to || r.qualified() == applies_to);
    if let Some(r) = rel {
        return format!("when linking {} to {}", r.from, r.to);
    }
    if let Some(a) = ont.actions.get(applies_to) {
        return format!("when running {}", human(&a.name).to_lowercase());
    }
    format!("whenever an action touches a {}", applies_to)
}

/// The heading a guardrail sits under on the Guardrails screen.
fn group_words(ont: &Ontology, applies_to: &str) -> String {
    if let Some(r) = ont.relationships.iter().find(|r| r.name == applies_to) {
        return format!("When linking {} to {}", r.from, r.to);
    }
    if ont.actions.contains_key(applies_to) {
        return format!("When running {}", human(applies_to).to_lowercase());
    }
    applies_to.to_string()
}

/// What a source's rows serve: the entities bound to it, the metrics counted from it, the
/// functions that call its server.
fn used_by(ont: &Ontology, s: &crate::schema::SourceDef) -> Vec<String> {
    let mut out: Vec<String> = ont.types.values().filter(|t| t.source.as_ref().map(|x| x.connection == s.connection).unwrap_or(false)).map(|t| t.name.clone()).collect();
    out.extend(ont.metrics.values().filter(|m| m.source.as_ref().map(|x| x.connection == s.connection).unwrap_or(false) || m.variants.iter().any(|v| v.source.connection == s.connection)).map(|m| format!("metric {}", m.name)));
    out.extend(
        ont.functions
            .values()
            .filter(|f| f.runs.as_ref().map(|r| r.kind == "mcp" && (r.server == s.connection || s.server.as_deref() == Some(r.server.as_str()))).unwrap_or(false))
            .map(|f| format!("function {}", f.name)),
    );
    out
}

/// One row, in the shape the page's lists have always drawn from `/api/summary`, plus what a
/// row needs once the whole list is no longer in the page (a grade, a heading, who uses it).
fn row(ont: &Ontology, k: Listed, areas: &Areas, area_counts: &HashMap<String, [usize; 3]>, name: &str, detail: bool) -> Option<Json> {
    Some(match k {
        Listed::Entity => {
            let t = ont.types.get(name)?;
            let mut j = type_row(ont, t);
            j["group"] = json!(areas.word(name));
            j["depth"] = json!((chain(ont, name).len() - 1).min(3));
            j["grade"] = grade(ont, TKind::Binding, name);
            if detail {
                entity_detail(ont, t, &mut j);
            }
            j
        }
        Listed::Link => json!(ont.relationship(name).into_iter().next()?),
        Listed::Guardrail => {
            let c = ont.constraints.get(name)?;
            let mut j = json!(c);
            j["grade"] = grade(ont, TKind::Guardrail, &c.id);
            j["when"] = json!(when_words(ont, &c.applies_to));
            j["group"] = json!(group_words(ont, &c.applies_to));
            j
        }
        Listed::Action => json!(ont.actions.get(name)?),
        Listed::Metric => {
            let m = ont.metrics.get(name)?;
            let mut j = crate::serve::metric_json(m, ont);
            j["grade"] = grade(ont, TKind::Metric, &m.name);
            j
        }
        Listed::Function => json!(ont.functions.get(name)?),
        Listed::Source => {
            let s = ont.sources.get(name)?;
            let used = used_by(ont, s);
            let mut j = json!(s);
            j["used_count"] = json!(used.len());
            j["used_by"] = json!(used.into_iter().take(30).collect::<Vec<_>>());
            j
        }
        Listed::Word => {
            let g = ont.glossary.iter().find(|g| g.term == name)?;
            let mut j = json!(g);
            j["grade"] = grade(ont, TKind::Term, &g.term);
            j
        }
        Listed::Area => {
            let c = area_counts.get(name).copied().unwrap_or_default();
            let d = ont.manifest.domains.iter().find(|d| d.name == name);
            json!({ "name": name, "description": d.map(|d| d.description.clone()).unwrap_or_default(), "color": d.and_then(|d| d.color.clone()), "entities": c[0], "guardrails": c[1], "actions": c[2] })
        }
    })
}

/// What one entity's page and its Graph need besides `describe`, once the space's lists are
/// not in the page: the words people use for it, the suggestions about it, the grades shown on
/// it, and the guardrails, actions and functions around it.
fn entity_detail(ont: &Ontology, t: &TypeDef, j: &mut Json) {
    let terms: Vec<&crate::schema::GlossaryTerm> = ont.glossary.iter().filter(|g| g.means == t.name).collect();
    let guards = ont.constraints_for(&t.name);
    let mut grades: Vec<Json> = vec![grade(ont, TKind::Binding, &t.name)];
    grades.extend(terms.iter().map(|g| grade(ont, TKind::Term, &g.term)));
    grades.extend(guards.iter().map(|c| grade(ont, TKind::Guardrail, &c.id)));
    let acts = ont.actions_involving(&t.name);
    // the guardrails checked on each action: the Graph counts them beside the action and lists them on its card
    let action_rules: serde_json::Map<String, Json> = acts.iter().map(|a| (a.name.clone(), json!(ont.constraints.values().filter(|c| c.applies_to == a.name).collect::<Vec<_>>()))).collect();
    let parent = t.parent.clone();
    let fns: Vec<&crate::schema::FunctionDef> = ont.functions.values().filter(|f| f.inputs.values().any(|x| *x == t.name || parent.as_deref() == Some(x.as_str()))).collect();
    j["terms"] = json!(terms);
    j["grades"] = json!(grades);
    j["advice"] = json!(crate::validate::advise(ont).into_iter().filter(|a| a.entities.contains(&t.name)).collect::<Vec<_>>());
    j["guardrails"] = json!(guards);
    j["actions"] = json!(acts);
    j["action_rules"] = json!(action_rules);
    j["functions"] = json!(fns);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_as_the_browser_sorts_them() {
        let mut v = vec!["types/order.yaml", "types/order_line.yaml", "OrderZone", "Orderbook", "order-2", "Order", "10_items", "a/b"];
        v.sort_by_key(|s| collate(s));
        assert_eq!(v, vec!["10_items", "a/b", "Order", "order-2", "Orderbook", "OrderZone", "types/order_line.yaml", "types/order.yaml"]);
    }

    #[test]
    fn an_action_reads_as_words() {
        assert_eq!(human("refund_order"), "Refund order");
        assert_eq!(human(""), "");
    }
}
