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
use crate::plane::Marks;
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
/// At most this many of its W127 lines (a rule no action runs).
const FIRST_UNREACHED: usize = 20;
/// The warnings said once per item, which a large space can have hundreds of: the first answer
/// lists `FIRST_UNREACHED` of each.
const PER_ITEM: [&str; 5] = ["W127", "W171", "W172", "W173", "W199"];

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
        // rows of its own, and a shape named apart (0.4.34 review): no rows of its own while its kinds have them
        "has_rows": has_rows(ont, t), "rows_in_kinds": rows_in_kinds(ont, t),
        "source_kind": t.source.as_ref().and_then(|s| ont.sources.get(&s.connection)).map(|s| s.kind.clone()),
        // whether its rows are read here, as this build reads them (0.4.21): the page never guesses from the kind
        "source_reach": t.source.as_ref().and_then(|s| ont.sources.get(&s.connection)).map(crate::sources::reach),
        "source_connection": t.source.as_ref().map(|s| s.connection.clone()),
        "source_table": t.source.as_ref().map(|s| s.table.clone()),
        "owner": t.owner, "tags": t.tags, "iri": ont.iri_type(&t.name),
        "extends": t.parent, "kinds": ont.kinds_of(&t.name), "where": t.is_where_kind().then(|| crate::ontology::Ontology::where_words(&t.where_all)),
    })
}

/// Data behind it: its own rows, or (a shape other entities are kinds of, 0.4.34) a kind's at any depth. A shape
/// whose kinds each read a table of their own has no rows itself, and its kinds have the data: it is no entity
/// "without data".
fn has_source(ont: &Ontology, t: &TypeDef) -> bool {
    has_rows(ont, t) || kinds_have_rows(ont, &t.name)
}

/// Whether a kind of it, at any depth, has rows.
fn kinds_have_rows(ont: &Ontology, name: &str) -> bool {
    !kinds_with_rows(ont, name, 1).is_empty()
}

/// Its kinds, at any depth, that have rows, the first `most` of them: each kind looked at once, so a cycle can't loop.
pub(crate) fn kinds_with_rows(ont: &Ontology, name: &str, most: usize) -> Vec<String> {
    let (mut seen, mut todo, mut out) = (HashSet::new(), ont.kinds_of(name), Vec::new());
    todo.reverse();
    while let Some(k) = todo.pop() {
        if out.len() >= most {
            break;
        }
        if !seen.insert(k.clone()) {
            continue;
        }
        if ont.types.get(&k).is_some_and(|t| has_rows(ont, t)) {
            out.push(k.clone());
        }
        let mut more = ont.kinds_of(&k);
        more.reverse();
        todo.extend(more);
    }
    out
}

/// A shape named apart (0.4.34 review): no rows of its own, its kinds have them, and it doesn't say `rows: kinds`. It is
/// no entity without data, but Lorefile can't tell whether it also has rows of its own nobody bound yet, so the page
/// says so instead of counting it done.
fn rows_in_kinds(ont: &Ontology, t: &TypeDef) -> bool {
    !has_rows(ont, t) && !t.rows_are_kinds() && kinds_have_rows(ont, &t.name)
}

/// Rows behind it: its own source or inline rows, or its parent's when it picks the parent's rows.
fn has_rows(ont: &Ontology, t: &TypeDef) -> bool {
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

/// The areas as the contents list them: the ones ontology.yaml names, in its order, then
/// "Other" for entities in none of them ("Types" when it names none). Each entity's place.
struct Areas {
    names: Vec<String>,
    of: HashMap<String, usize>,
}

impl Areas {
    fn of(ont: &Ontology) -> Areas {
        // each area, its sub-areas right after it (`Airside / Stands`)
        let mut names: Vec<String> = ont.area_names();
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
pub(crate) fn facts(ont: &Ontology) -> Json {
    let (mut gap, mut gap_sample, mut unbound, mut unbound_sample) = (0usize, Vec::new(), 0usize, Vec::new());
    let (mut shapes, mut shapes_sample) = (0usize, Vec::new());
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
        } else if rows_in_kinds(ont, t) {
            shapes += 1;
            if shapes_sample.len() < 5 {
                shapes_sample.push(type_row(ont, t));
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
        // the shapes whose kinds have the rows, named apart (0.4.34 review)
        "shapes": shapes, "shapes_sample": shapes_sample,
        "links_without_sentence": no_sentence,
        "guardrails_without_owner": unowned.len(),
        "guardrails_without_owner_sample": unowned.iter().take(8).map(|c| json!(c)).collect::<Vec<_>>(),
        "metrics_without_owner": metrics_unowned.len(),
        "metrics_without_owner_sample": metrics_unowned.iter().take(5).map(|m| metric_json(m, ont)).collect::<Vec<_>>(),
        // the Words entry in the contents (screen-gaps batch 5)
        "words_without_description": ont.glossary.iter().filter(|g| g.description.trim().is_empty()).count(),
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
    let declared = ont.area_names();
    let mut domains: Vec<Json> = declared
        .iter()
        .enumerate()
        .map(|(i, name)| area_json(ont, name, counts.get(i).copied().unwrap_or(0)))
        .collect();
    if areas.names.len() > declared.len() {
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
    // the warnings after the errors; of the ones said once per item in a large space ("a rule no
    // action runs", W127; no key, a link nothing connects, where data lives in fields or in notes, W171 to W173 and
    // W199), only the first few of each, so they leave room for the others (Problems pages them all)
    let mut seen: HashMap<&str, usize> = HashMap::new();
    first.extend(diags.iter().filter(|d| d.level != crate::validate::Level::Error).filter(|d| {
        if PER_ITEM.contains(&d.code) {
            let n = seen.entry(d.code).or_insert(0);
            *n += 1;
            return *n <= FIRST_UNREACHED;
        }
        true
    }));
    first.truncate(FIRST_DIAGS);
    let mut constraint_files: Vec<&str> = ont.constraints.values().map(|c| c.file.as_str()).collect();
    constraint_files.sort();
    constraint_files.dedup();
    let advice = crate::validate::advise(ont);
    let advice_n = advice.len();
    let first_type = ont.types.values().next();
    let bound = ont.types.values().find(|t| has_rows(ont, t));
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
        "sources": ont.sources.values().take(200).map(crate::sources::safe_json).collect::<Vec<_>>(),
        // where reference files live (0.4.17): the places for files, the default first
        "file_stores": crate::references::stores_json(ont).into_iter().take(50).collect::<Vec<_>>(),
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
                "metrics": ont.metrics.values().take(5).map(|m| metric_json(m, ont)).collect::<Vec<_>>(),
                "functions": ont.functions.values().take(5).collect::<Vec<_>>(),
                "actions": ont.actions.values().take(3).map(|a| a.answer_json()).collect::<Vec<_>>(),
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
/// `severity`, `about`, `kind_of`, `q` (as `list`), the Layers' `on`, `light` and `changed`
/// (see `Narrow`), `name` (exact names, comma-separated), `not_area`
/// (entities outside one area), `without` (what a Build badge counts: `data` or `words` on
/// entities, `description` on words), `level` and `code` (diagnostics), `review=1` (graded things
/// that need a person) with `area`, `outside=1` and `groups=1` (by area, as Accept this area
/// counts them; each row then says its `areas`), `approver` (actions), `basis` and `grain`
/// (metrics). `choices=1` adds what each of the kind's filters can be, each counted with the
/// others on (`choices`). `sort`: the screen's own order when left out, or `name`. `offset`,
/// `limit` (100, at most 500); `count=1` answers the total alone. `at=<name>` adds where that
/// name sits in the list as filtered and sorted (`at`, or null), for a search hit to open the
/// page it is on. `detail=1` on entities adds
/// what one entity's page needs besides `describe`.
/// `marks`: what only the plane knows, for the Layers' `light=` and `changed=1`.
/// The kind as overrides name it and the file of one listed definition, for its "from" chip (#75).
fn layer_file(ont: &Ontology, k: Listed, name: &str) -> Option<(&'static str, String)> {
    Some(match k {
        Listed::Entity => ("entity", ont.types.get(name)?.file.clone()),
        Listed::Word => ("word", ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name))?.file.clone()),
        Listed::Metric => ("metric", ont.metrics.get(name)?.file.clone()),
        Listed::Action => ("action", ont.action(name)?.file.clone()),
        Listed::Guardrail => ("guardrail", ont.constraint(name)?.file.clone()),
        Listed::Function => ("function", ont.functions.get(name)?.file.clone()),
        Listed::Source => ("source", ont.sources.get(name)?.file.clone()),
        _ => return None,
    })
}

pub fn list(st: &Loaded, p: &HashMap<String, String>, marks: Option<&Marks>) -> Result<Json, String> {
    let ont = &st.ont;
    let word = param(p, "kind").ok_or_else(|| format!("say which kind: kind={}, file, diagnostic or graded", Listed::WORDS))?.to_ascii_lowercase();
    let offset: usize = param(p, "offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let limit: usize = param(p, "limit").and_then(|v| v.parse().ok()).unwrap_or(PAGE).clamp(1, MOST);
    let only_count = param(p, "count") == Some("1");
    let detail = param(p, "detail") == Some("1");
    let q = param(p, "q").map(|s| s.to_lowercase());
    // where one named thing sits in the list as filtered and sorted, so the page can open the page of it
    let mut at: Option<Option<usize>> = None;
    // graded things by area: how many each area has (`groups=1`)
    let mut groups_out: Option<Json> = None;
    // what each filter can be (`choices=1`)
    let mut choices_out: Option<Json> = None;
    // the Sources page's chips (0.4.17): how many places of each kind the other filters leave
    let mut places_out: Option<Json> = None;
    // the Entities list's folded areas (`fold=`): each heading and the row it sits before
    let mut folded_out: Option<Json> = None;

    let (kind, total, mut rows): (String, usize, Vec<Json>) = match word.as_str() {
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
            // by area (screen-gaps batch 4): `area` (a top area takes its sub-areas, as Accept this
            // area does), `outside=1` for what is in no area, `groups=1` for how many each area has
            let area = match param(p, "area") {
                Some(a) => Some(ont.find_area(a)?),
                None => None,
            };
            let outside = param(p, "outside") == Some("1");
            let by_area = area.is_some() || outside || param(p, "groups") == Some("1");
            let mut items: Vec<Json> = ont
                .graded
                .list()
                .into_iter()
                .filter(|j| !review || j["grade"] == "proposed" || j.get("changed_since").is_some())
                .filter(|j| want.as_ref().map(|g| j["grade"].as_str() == Some(g.as_str())).unwrap_or(true))
                .filter(|j| q.as_ref().map(|q| j["name"].as_str().unwrap_or("").to_lowercase().contains(q)).unwrap_or(true))
                .collect();
            if by_area {
                for j in items.iter_mut() {
                    let k = j["kind"].as_str().and_then(TKind::parse).unwrap_or(TKind::Metric);
                    j["areas"] = json!(crate::review::big::areas_of_thing(ont, crate::trust::review_kind(k), j["name"].as_str().unwrap_or("")));
                }
                if param(p, "groups") == Some("1") {
                    let mut names = ont.area_names();
                    for a in ont.area_groups().keys() {
                        if !names.iter().any(|n| n.eq_ignore_ascii_case(a)) {
                            names.push(a.clone());
                        }
                    }
                    let in_it = |j: &Json, a: &str| j["areas"].as_array().map(|v| v.iter().any(|x| crate::ontology::in_area(x.as_str().unwrap_or(""), a))).unwrap_or(false);
                    let groups: Vec<Json> = names.iter().map(|a| json!({ "area": a, "count": items.iter().filter(|j| in_it(j, a)).count() })).filter(|g| g["count"].as_u64().unwrap_or(0) > 0).collect();
                    let none = items.iter().filter(|j| j["areas"].as_array().map(|v| v.is_empty()).unwrap_or(true)).count();
                    groups_out = Some(json!({ "groups": groups, "outside": none }));
                }
                items.retain(|j| {
                    let areas: Vec<&str> = j["areas"].as_array().map(|v| v.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
                    match (&area, outside) {
                        (Some(a), _) => areas.iter().any(|x| crate::ontology::in_area(x, a)),
                        (None, true) => areas.is_empty(),
                        _ => true,
                    }
                });
            }
            let n = items.len();
            ("graded".into(), n, items.into_iter().skip(offset).take(limit).collect())
        }
        w => {
            let k = Listed::parse(w).ok_or_else(|| format!("unknown kind '{}': {}, file, diagnostic or graded", w, Listed::WORDS))?;
            let mut names = narrowed(ont, k, &Narrow::from_params(p), marks)?;
            if let Some(want) = param(p, "name") {
                let set: HashSet<&str> = want.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
                names.retain(|n| set.contains(n.as_str()));
            }
            if k == Listed::Source {
                let place = |n: &String| ont.sources.get(n).map(crate::sources::place_of).unwrap_or("data");
                places_out = Some(json!(crate::sources::PLACES.iter().map(|(key, words)| json!({ "place": key, "words": words, "count": names.iter().filter(|n| place(n) == *key).count() })).collect::<Vec<_>>()));
                if let Some(want) = param(p, "place") {
                    names.retain(|n| place(n) == want);
                }
            }
            let areas = Areas::of(ont);
            if let (Listed::Entity, Some(out)) = (k, param(p, "not_area")) {
                names.retain(|n| areas.word(n) != out);
            }
            // what a Build badge counts, every one of it (0.4.34): the entities with no data behind them, those with
            // fields that have no plain words, the words with no description
            match (k, param(p, "without")) {
                (_, None) => {}
                (Listed::Entity, Some("data")) => names.retain(|n| ont.types.get(n).is_some_and(|t| !has_source(ont, t))),
                (Listed::Entity, Some("words")) => names.retain(|n| ont.types.get(n).is_some_and(|t| described(t).0 < t.properties.len())),
                (Listed::Word, Some("description")) => names.retain(|n| ont.word_entry(n).is_some_and(|g| g.description.trim().is_empty())),
                (_, Some(w)) => return Err(format!("without={} is not a list of {}: entities take without=data or without=words, words take without=description", w, k.plural())),
            }
            sort(ont, k, &areas, &mut names, param(p, "sort"));
            // a retired definition comes last, marked with what replaced it (format 5 spec, D6)
            let retired = ont.retired_tags();
            let retired_tag = |n: &str| crate::ontology::retired_tag(&retired, n);
            if !retired.is_empty() {
                names.sort_by_key(|n| retired_tag(n).is_some());
            }
            // the Entities list folds by area (0.4.28): every area's count first, then the folded ones' rows left out
            if k == Listed::Entity {
                let (g, f) = entity_folds(ont, &areas, &mut names, param(p, "groups") == Some("1"), param(p, "fold"))?;
                if let Some(g) = g {
                    groups_out = Some(json!({ "groups": g }));
                }
                folded_out = f;
            }
            if let Some(want) = param(p, "at") {
                // a word with two meanings is listed as `word=Meaning`: a search hit names the word
                at = Some(names.iter().position(|n| n == want).or_else(|| if k == Listed::Word { names.iter().position(|n| n.rsplit_once('=').map(|(t, _)| t == want).unwrap_or(false)) } else { None }));
            }
            if param(p, "choices") == Some("1") {
                choices_out = Some(choices(ont, k, &Narrow::from_params(p), marks));
            }
            let n = names.len();
            let area_counts = if k == Listed::Area { ont.area_counts() } else { HashMap::new() };
            let rows = names
                .iter()
                .skip(offset)
                .take(limit)
                .filter_map(|name| {
                    let mut r = row(ont, k, &areas, &area_counts, name, detail)?;
                    if let Some(t) = retired_tag(name) {
                        r["retired"] = json!(t);
                    }
                    // the page shows everything, a private definition tagged (format 5 spec, B5)
                    let bare = name.split_once('=').map(|(w, _)| w).unwrap_or(name);
                    if let Some(w) = crate::private::of_listed(k).and_then(|pk| crate::private::tag_words(st.private_set(), pk, bare)) {
                        r["private"] = json!(w);
                    }
                    // where it comes from, in a space built on others (#75): the "from" chip
                    if let Some((kind, file)) = layer_file(ont, k, bare) {
                        if let Some(Json::Object(l)) = ont.layer_json(kind, bare, &file) {
                            for (key, v) in l {
                                r[key.as_str()] = v;
                            }
                        }
                    }
                    Some(r)
                })
                .collect();
            (k.word().to_string(), n, rows)
        }
    };
    if only_count {
        let mut j = json!({ "kind": kind, "total": total });
        if let Some(at) = at {
            j["at"] = json!(at);
        }
        return Ok(j);
    }
    // each source with what it holds, how much is reviewed, whether its files loaded, how an agent
    // reads it and the rows to preview (screen-gaps batch 3)
    if kind == "source" && !rows.is_empty() {
        let data = st.data();
        for r in rows.iter_mut() {
            if let Some(s) = r["connection"].as_str().and_then(|c| ont.sources.get(c)) {
                source_extra(ont, &data, s, r);
            }
        }
    }
    // an entity's page: the waiting proposals that touch it (screen-gaps batch 3)
    if kind == "entity" && detail && !rows.is_empty() {
        let all = crate::proposals::waiting(&st.dir);
        for r in rows.iter_mut() {
            if let Some(n) = r["name"].as_str().map(str::to_string) {
                r["waiting"] = json!(crate::review::waiting_on(&all, &n));
            }
        }
    }
    // each guardrail with the actions whose check runs it (or skips it, and why), or none
    if kind == "guardrail" && !rows.is_empty() {
        let by = ont.checked_by_all();
        for r in rows.iter_mut() {
            let Some(c) = r["id"].as_str().and_then(|id| ont.constraints.get(id)) else { continue };
            let list = by.get(&c.id).cloned().unwrap_or_default();
            r["checked_by_words"] = json!(Ontology::checked_by_words(c, &list));
            r["checked_by"] = json!(list);
        }
    }
    // a join a draft from a warehouse made and nobody checked (0.4.22): the Links page's "Not checked" chip
    if kind == "link" && !rows.is_empty() {
        let un = crate::warehouse::unverified(ont);
        if !un.is_empty() {
            for r in rows.iter_mut() {
                let q = format!("{}.{}", r["from"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or(""));
                if let Some(w) = un.get(&q) {
                    r["unverified"] = json!(w);
                }
            }
        }
    }
    let next = (offset + rows.len() < total).then_some(offset + rows.len());
    let mut j = json!({ "kind": kind, "total": total, "offset": offset, "limit": limit, "next": next, "rows": rows });
    if let Some(g) = groups_out {
        j["groups"] = g["groups"].clone();
        if let Some(o) = g.get("outside") {
            j["outside"] = o.clone();
        }
    }
    if let Some(f) = folded_out {
        j["folded"] = f;
    }
    if let Some(at) = at {
        j["at"] = json!(at);
    }
    if let Some(c) = choices_out {
        j["choices"] = c;
    }
    if let Some(pl) = places_out {
        j["places"] = pl;
    }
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
    // the Sources page's list, grouped by kind of place (0.4.21): each place in the chips' order, the file's order kept
    if by == Some("place") && k == Listed::Source {
        names.sort_by_cached_key(|n| ont.sources.get(n).map(crate::sources::place_of).and_then(|p| crate::sources::PLACES.iter().position(|(key, _)| *key == p)).unwrap_or(usize::MAX));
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

/// The Entities list folds by area (0.4.28). `groups`: every area of the list in its order (each
/// sub-area on its own), with how many entities it has and how many of their fields have no plain
/// words, folded or not: a folded heading still shows what a person would act on. `fold`: a JSON
/// list of the headings folded, as the list writes them (`["Sales", "Ops / Desk"]`); a folded area
/// takes its sub-areas. Their entities leave the rows (and the total), so a large space pages only
/// what is open, and the second answer says where each folded heading sits: before the row `at`.
/// One pass each, whatever the size of the space.
fn entity_folds(ont: &Ontology, areas: &Areas, names: &mut Vec<String>, groups: bool, fold: Option<&str>) -> Result<(Option<Json>, Option<Json>), String> {
    let folded: Vec<String> = match fold.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => serde_json::from_str(f).map_err(|_| "fold is a list of the areas to fold, in JSON: [\"Sales\", \"Ops / Desk\"]".to_string())?,
        None => Vec::new(),
    };
    let counts = groups.then(|| {
        let mut out: Vec<(&str, usize, usize)> = Vec::new();
        let mut at: HashMap<&str, usize> = HashMap::new();
        for n in names.iter() {
            let g = areas.word(n);
            let gaps = ont.types.get(n).map(|t| {
                let (d, f) = described(t);
                f - d
            });
            let i = *at.entry(g).or_insert_with(|| {
                out.push((g, 0, 0));
                out.len() - 1
            });
            out[i].1 += 1;
            out[i].2 += gaps.unwrap_or(0);
        }
        json!(out.iter().map(|(g, count, gaps)| json!({ "group": g, "count": count, "gaps": gaps })).collect::<Vec<_>>())
    });
    if folded.is_empty() {
        return Ok((counts, None));
    }
    // each group's folded heading, worked out once: the area it is a sub-area of when that is folded (a sub-area
    // ontology.yaml declares under it, as the page draws it; an older flat "A / B" area stands alone), else itself
    let is = |a: &str| folded.iter().any(|f| f.eq_ignore_ascii_case(a));
    let declared_sub = |g: &str, top: &str| ont.manifest.domains.iter().any(|d| d.name == top && d.areas.iter().any(|a| crate::ontology::area_path(&d.name, &a.name) == g));
    let mut head_of: HashMap<&str, Option<&str>> = HashMap::new();
    let mut kept = Vec::with_capacity(names.len());
    let mut marks: Vec<Json> = Vec::new();
    let mut shown: HashSet<&str> = HashSet::new();
    for n in std::mem::take(names) {
        let g = areas.word(&n);
        let head = *head_of.entry(g).or_insert_with(|| {
            let top = crate::ontology::area_top(g);
            if top != g && is(top) && declared_sub(g, top) {
                Some(top)
            } else if is(g) {
                Some(g)
            } else {
                None
            }
        });
        match head {
            // once, where its first entity would have been (a retired one listed last goes with it)
            Some(h) => {
                if shown.insert(h) {
                    marks.push(json!({ "group": h, "at": kept.len() }));
                }
            }
            None => kept.push(n),
        }
    }
    *names = kept;
    Ok((counts, Some(json!(marks))))
}

/// How many of a source's holdings a list row carries; the rest come from `describe`.
const HOLDS_SHOWN: usize = 8;

/// What a source's row on the Sources screen shows besides its own fields: the first of what it
/// holds and how many, how many of those bindings a person reviewed, whether its files loaded (a
/// source read here), how an agent reads it (the first binding's recipe, in `where_is`'s words),
/// and the rows to preview: its own when it is read here, else the first entity's sample rows.
fn source_extra(ont: &Ontology, data: &crate::data::DataLayer, s: &crate::schema::SourceDef, r: &mut Json) {
    let holds = crate::sources::holds(ont, s);
    r["reach"] = json!(crate::sources::reach(s));
    r["reviewed"] = crate::sources::reviewed(ont, &holds);
    r["holds_count"] = json!(holds.len());
    r["holds_words"] = json!(crate::sources::holds_words(&holds));
    if let Some(l) = data.source_loaded(s) {
        r["loaded"] = l;
    }
    // the first binding of an entity's real rows: how an agent reads it
    if let Some(rc) = crate::sources::first_recipe(ont, s) {
        r["recipe"] = rc;
    }
    // a website (0.3.6, #10): the Site block above "What it holds"
    if let Some(site) = crate::site::read(s) {
        r["site"] = crate::site::describe_block(ont, &site);
    }
    // the rows a person can look at: the source's own when it is read here, else a sample's
    let readable = crate::sources::readable_kind(&s.kind);
    let pick = holds.iter().filter(|h| h["entity"].is_string()).find(|h| {
        let Some(t) = h["entity"].as_str().and_then(|e| ont.types.get(e)) else { return false };
        if readable {
            // read through this source (a sample's entity, or one whose rows are here and not a sample's elsewhere)
            t.rows_binding().map(|b| b.connection == s.connection).unwrap_or(false)
        } else {
            t.sample.as_ref().and_then(|sm| ont.sources.get(&sm.connection)).map(|x| crate::sources::readable_kind(&x.kind)).unwrap_or(false)
        }
    });
    if let Some(t) = pick.and_then(|h| h["entity"].as_str()).and_then(|e| ont.types.get(e)) {
        let b = t.rows_binding();
        let sample = t.sample.is_some();
        let mut pv = json!({ "entity": t.name, "sample": sample, "at": b.map(|b| format!("{}.{}", b.connection, b.table)).unwrap_or_default() });
        if let Ok(rows) = data.instances(&t.name) {
            pv["rows"] = json!(rows.len());
        }
        // rows read from notes have no SQL view in this release (#70)
        if let Some(q) = crate::data::view_query(&t.name).filter(|_| !crate::data::is_markdown(s)) {
            pv["sql"] = json!(q);
        }
        r["preview"] = pv;
    }
    r["holds"] = json!(holds.into_iter().take(HOLDS_SHOWN).collect::<Vec<_>>());
}

/// When an action's check runs a guardrail, in the page's words: "when an action links Order
/// to Customer, or takes both", "when running Refund order" (`StartSupplierSync` reads "Start
/// supplier sync", 0.4.34), or "whenever an action takes an Order". The guardrail's "Checked by"
/// names the actions that do.
fn when_words(ont: &Ontology, c: &crate::schema::Constraint) -> String {
    let applies_to = c.applies_to.as_str();
    if !ont.relationship(applies_to).is_empty() {
        return match ont.links_guarded(c).first() {
            Some(r) => format!("when an action creates the link {} {} {}, or takes both {} and {}", r.from, r.name.replace('_', " "), r.to, crate::ontology::a_an(&r.from), crate::ontology::a_an(&r.to)),
            None => format!("only when an action that lists it in checks creates a `{}` link (two entities declare one, so it can't say which it guards)", applies_to),
        };
    }
    if let Some(a) = ont.action(applies_to) {
        return format!("when running {}", crate::review::words::label(&a.name));
    }
    match ont.type_(applies_to) {
        Some(t) if t.parent.is_some() => format!("whenever an action takes {}, or {} whose row is one", crate::ontology::a_an(&t.name), crate::ontology::a_an(&t.parent.clone().unwrap_or_default())),
        Some(t) => format!("whenever an action takes {}", crate::ontology::a_an(&t.name)),
        None => format!("whenever an action takes {}", crate::ontology::a_an(applies_to)),
    }
}

/// The heading a guardrail sits under on the Guardrails screen.
fn group_words(ont: &Ontology, applies_to: &str) -> String {
    if let Some(r) = ont.relationships.iter().find(|r| r.name == applies_to) {
        return format!("When linking {} to {}", r.from, r.to);
    }
    if ont.actions.contains_key(applies_to) {
        return format!("When running {}", crate::review::words::label(applies_to));
    }
    applies_to.to_string()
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
            j["when"] = json!(when_words(ont, c));
            j["group"] = json!(group_words(ont, &c.applies_to));
            j
        }
        Listed::Action => json!(ont.actions.get(name)?),
        Listed::Metric => {
            let m = ont.metrics.get(name)?;
            let mut j = metric_json(m, ont);
            j["grade"] = grade(ont, TKind::Metric, &m.name);
            j
        }
        Listed::Function => json!(ont.functions.get(name)?),
        Listed::Source => {
            // what it feeds as the real system, and what only takes its sample rows from it
            let s = ont.sources.get(name)?;
            let uses = ont.source_uses(s);
            // its settings by name, never a value (screen-gaps batch 3)
            let mut j = crate::sources::safe_json(s);
            j["used"] = json!(uses.words());
            j["used_count"] = json!(uses.feeds.len());
            j["used_by"] = json!(uses.feeds.iter().take(30).collect::<Vec<_>>());
            j["sample_count"] = json!(uses.samples.len());
            j["sample_for"] = json!(uses.samples.iter().take(30).collect::<Vec<_>>());
            // what it holds, in a few words, for the one list of places (0.4.17)
            j["holds_line"] = json!(crate::sources::holds_line(ont, s));
            j
        }
        Listed::Word => {
            // each meaning its own row, by its name in the list (0.3.0 review, O4)
            let g = ont.word_entry(name)?;
            let mut j = json!(g);
            j["name"] = json!(name);
            j["grade"] = grade(ont, TKind::Term, &g.term);
            // a word with two meanings is flagged, as W117 says it
            let also = ont.word_also_means(g);
            if !also.is_empty() {
                j["also_means"] = json!(also);
                j["two_meanings"] = json!(ont.word_flag(g));
            }
            // the Words screen (screen-gaps batch 5): the entity's name as the space writes it, and its area
            let e = ont.type_(&g.means);
            j["entity"] = json!(e.map(|t| t.name.clone()));
            j["area"] = json!(e.and_then(|t| ont.domain_of(&t.name)));
            // a word for a field (0.4.21): its entity, and the field
            if let Some((ent, f)) = e.is_none().then(|| ont.word_field(&g.means)).flatten() {
                j["area"] = json!(ont.domain_of(&ent));
                j["entity"] = json!(ent);
                j["field"] = json!(f);
            }
            j
        }
        Listed::Area => {
            let c = area_counts.get(name).copied().unwrap_or_default();
            let d = ont.manifest.domains.iter().find(|d| d.name == name);
            let mut j = json!({ "name": name, "description": ont.area_description(name).unwrap_or("").to_string(), "color": d.and_then(|d| d.color.clone()), "entities": c[0], "guardrails": c[1], "actions": c[2] });
            if d.is_none() && name.contains(crate::schema::AREA_SEP) {
                j["top"] = json!(crate::ontology::area_top(name));
            }
            crate::areas::stewards(ont, name).add_json(&mut j);
            j
        }
    })
}

/// What a list's filters can be, for its controls (screen-gaps batch 5): per filter the kind
/// has, each value something of the kind has, with how many things it would show with the
/// other filters on (0 when none would), as the Layers count theirs. `area`: every area and
/// sub-area with something (a top area counts its sub-areas'), and `none` for what is tied to
/// no entity; `grade`: accepted, checked, proposed, ungraded; for metrics `basis` (and `none`),
/// `grain` and `owner`.
pub fn choices(ont: &Ontology, kind: Listed, n: &Narrow, marks: Option<&Marks>) -> Json {
    let without = |what: &str| {
        let mut x = n.clone();
        match what {
            "area" => x.filter.area = None,
            "grade" => x.filter.grade = None,
            "basis" => x.filter.basis = None,
            "grain" => x.filter.grain = None,
            "owner" => x.filter.owner = None,
            _ => {}
        }
        narrowed(ont, kind, &x, marks).unwrap_or_default()
    };
    let mut out = serde_json::Map::new();
    // every thing of the kind: which values there are at all
    let every = ont.select(kind, &Filter::default()).unwrap_or_default();
    // areas, in the space's order, each top area followed by its sub-areas
    let tally = |names: &[String]| -> (HashMap<String, usize>, usize) {
        let mut by: HashMap<String, usize> = HashMap::new();
        let mut loose = 0;
        for name in names {
            let areas = ont.areas_of(kind, name);
            loose += usize::from(areas.is_empty());
            for a in areas {
                *by.entry(a).or_insert(0) += 1;
            }
        }
        (by, loose)
    };
    let (all_by, all_loose) = tally(&every);
    let (by_area, loose) = tally(&without("area"));
    let mut names = ont.area_names();
    for a in all_by.keys() {
        if !names.contains(a) {
            names.push(a.clone());
        }
    }
    let chosen_area = n.filter.area.as_ref().and_then(|a| ont.find_area(a).ok());
    let within = |by: &HashMap<String, usize>, a: &str| by.iter().filter(|(x, _)| crate::ontology::in_area(x, a)).map(|(_, c)| *c).sum::<usize>();
    let mut areas: Vec<Json> = names
        .iter()
        .filter(|a| within(&all_by, a) > 0 || chosen_area.as_deref() == Some(a.as_str()))
        .map(|a| json!([a, within(&by_area, a)]))
        .collect();
    // what is tied to no entity, so in no area (`area=none`): a metric a model or a tool gives
    if all_loose > 0 {
        areas.push(json!(["none", loose]));
    }
    out.insert("area".into(), json!(areas));
    let count_by = |what: &str, value: &dyn Fn(&str) -> Vec<String>| -> Vec<Json> {
        let mut by: Vec<(String, usize)> = Vec::new();
        for name in &every {
            for v in value(name) {
                if !by.iter().any(|(x, _)| *x == v) {
                    by.push((v, 0));
                }
            }
        }
        for name in without(what) {
            for v in value(&name) {
                match by.iter_mut().find(|(x, _)| *x == v) {
                    Some(e) => e.1 += 1,
                    None => by.push((v, 1)),
                }
            }
        }
        by.into_iter().map(|(v, c)| json!([v, c])).collect()
    };
    if let Some(gk) = match kind {
        Listed::Entity => Some(TKind::Binding),
        Listed::Guardrail => Some(TKind::Guardrail),
        Listed::Metric => Some(TKind::Metric),
        Listed::Word => Some(TKind::Term),
        _ => None,
    } {
        // a word is graded by the word, every meaning counted (its rows are named `word=Meaning`)
        let graded = |name: &str| -> String { if kind == Listed::Word { ont.word_entry(name).map(|g| g.term.clone()).unwrap_or_else(|| name.to_string()) } else { name.to_string() } };
        let mut g = count_by("grade", &|name| vec![ont.grade_of(gk, &graded(name)).word().to_string()]);
        let rank = |w: &str| ["accepted", "checked", "proposed", "ungraded"].iter().position(|x| *x == w).unwrap_or(9);
        g.sort_by_key(|v| rank(v[0].as_str().unwrap_or("")));
        out.insert("grade".into(), json!(g));
    }
    if kind == Listed::Metric {
        let mut b = count_by("basis", &|name| {
            let bs = ont.metrics.get(name).map(Ontology::bases_of).unwrap_or_default();
            if bs.is_empty() { vec!["none".to_string()] } else { bs.into_iter().map(str::to_string).collect() }
        });
        let rank = |w: &str| crate::schema::Basis::ALL.iter().position(|x| x.word() == w).unwrap_or(if w == "none" { 20 } else { 30 });
        b.sort_by_key(|v| rank(v[0].as_str().unwrap_or("")));
        out.insert("basis".into(), json!(b));
        let mut g = count_by("grain", &|name| ont.metrics.get(name).map(|m| m.grain.words().to_lowercase()).filter(|g| !g.is_empty()).into_iter().collect());
        g.sort_by(|a, b| b[1].as_u64().cmp(&a[1].as_u64()).then(a[0].as_str().cmp(&b[0].as_str())));
        out.insert("grain".into(), json!(g));
    }
    if matches!(kind, Listed::Metric | Listed::Guardrail | Listed::Entity | Listed::Function) {
        let mut o = count_by("owner", &|name| {
            let w = match kind {
                Listed::Metric => ont.metrics.get(name).map(|m| m.owner.trim().to_string()),
                Listed::Guardrail => ont.constraints.get(name).map(|c| c.owner.trim().to_string()),
                Listed::Entity => ont.types.get(name).map(|t| t.owner.trim().to_string()),
                _ => ont.functions.get(name).map(|f| f.owner.trim().to_string()),
            };
            w.filter(|w| !w.is_empty()).into_iter().collect()
        });
        o.sort_by_cached_key(|v| collate(v[0].as_str().unwrap_or("")));
        out.insert("owner".into(), json!(o));
    }
    Json::Object(out)
}

/// The page's search (`/api/search?fields=1`, screen-gaps batch 5, Find #3 and #4): every hit
/// MCP `search` gives for the same narrowing (`kind`, `area`, `owner`, `grade`, `severity`; the
/// same code, `Ontology::find`), in its order, and the fields that match (the page's own,
/// `kind=field`; an area narrows them, a filter they cannot have leaves them out), merged by
/// score. Each hit as the jump list draws it (`search_rows`).
pub fn found(ont: &Ontology, q: &str, p: &HashMap<String, String>) -> Result<Vec<Json>, String> {
    let word = param(p, "kind").map(|k| k.to_ascii_lowercase());
    let fields_only = matches!(word.as_deref(), Some("field") | Some("fields"));
    let kind = match word.as_deref() {
        None | Some("field") | Some("fields") => None,
        Some(w) => Some(crate::ontology::Kind::parse_search(w).ok_or_else(|| format!("kind is one of {} or field; not '{}'", crate::ontology::Kind::SEARCH_WORDS, w))?),
    };
    let s = |k: &str| param(p, k).map(str::to_string);
    let m = ont.matcher(&Filter { area: s("area"), owner: s("owner"), grade: s("grade"), severity: s("severity"), ..Default::default() })?;
    if let Some(k) = kind {
        ont.search_applies_to(&m, k)?;
    }
    let mut all: Vec<Json> = if fields_only { Vec::new() } else { ont.find(q, kind, &m).into_iter().map(|h| json!(h)).collect() };
    if kind.is_none() && m.owner.is_none() && m.grade.is_none() && m.severity.is_none() {
        let mut fields = ont.field_hits(q, usize::MAX);
        if let Some(a) = &m.area {
            fields.retain(|h| crate::ontology::in_area(&ont.area_word(h["entity"].as_str().unwrap_or("")), a));
        }
        all.extend(fields);
    }
    // a stable sort by score alone: MCP's order among equal scores, then the fields'
    all.sort_by(|a, b| b["score"].as_u64().cmp(&a["score"].as_u64()));
    let mut rows = search_rows(ont, all);
    // where a word's entity and a field's are, for the row's right edge and the List's Area
    let mut words: HashMap<&str, &crate::schema::GlossaryTerm> = HashMap::new();
    for g in ont.glossary.iter().rev() {
        words.insert(g.term.as_str(), g);
    }
    for h in rows.iter_mut() {
        match h["kind"].as_str().unwrap_or("") {
            "term" => {
                if let Some(g) = h["name"].as_str().and_then(|n| words.get(n)) {
                    h["means"] = json!(g.means);
                    h["area"] = json!(ont.domain_of(&g.means));
                }
            }
            "field" => h["area"] = json!(ont.domain_of(h["entity"].as_str().unwrap_or(""))),
            _ => {}
        }
    }
    Ok(rows)
}

/// The page's jump list (`/api/search?fields=1`): each hit with what its row shows, so a large
/// space, whose lists are not in the page, draws the same row as a small one: a guardrail's
/// sentence, severity and grade, an entity's area, a metric's or a word's grade.
pub fn search_rows(ont: &Ontology, hits: Vec<Json>) -> Vec<Json> {
    hits.into_iter()
        .map(|mut h| {
            let name = h["name"].as_str().unwrap_or("").to_string();
            match h["kind"].as_str().unwrap_or("") {
                "constraint" => {
                    if let Some(c) = ont.constraints.get(&name) {
                        h["title"] = json!(c.name);
                        h["severity"] = json!(c.severity);
                        h["grade"] = grade(ont, TKind::Guardrail, &c.id);
                    }
                }
                "type" => h["area"] = json!(ont.domain_of(&name)),
                "metric" => h["grade"] = grade(ont, TKind::Metric, &name),
                "term" => h["grade"] = grade(ont, TKind::Term, &name),
                _ => {}
            }
            h
        })
        .collect()
}

/// One area as the first answer lists it: a top area with its colour, or a sub-area with `top`.
fn area_json(ont: &Ontology, name: &str, count: usize) -> Json {
    match ont.manifest.domains.iter().find(|d| d.name == name) {
        Some(d) => json!({ "name": d.name, "description": d.description, "types": [], "color": d.color, "count": count }),
        None => json!({ "name": name, "description": ont.area_description(name).unwrap_or(""), "types": [], "count": count, "top": crate::ontology::area_top(name) }),
    }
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
    // the guardrails each action's check runs (on the action, its inputs' entities, parents and
    // links, and what `checks:` names, less what it skips), as the Actions screen lists them: the
    // Graph counts them beside the action and lists them on its card
    let action_rules: serde_json::Map<String, Json> = acts.iter().map(|a| (a.name.clone(), json!(ont.check_plan(a).runs.iter().map(|p| p.rule).collect::<Vec<_>>()))).collect();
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

// ---------------------------------------------------------------------------
// The layers (readiness spec, Part 5 and work package 6)
// ---------------------------------------------------------------------------

/// What the page's Layers narrow by: MCP `list`'s filters (area, kind of, owner, grade,
/// severity, about, words), and what only the page has: `on` (what is counted on exactly this
/// entity), the plane's light (`look` is red or amber) and "changed this week". One question,
/// asked the same way of the Overview, the Graph and the List.
#[derive(Debug, Default, Clone)]
pub struct Narrow {
    pub filter: Filter,
    /// An entity: what the Layers count on its tile (`Ontology::entities_of`).
    pub on: Option<String>,
    /// look, red, amber or green.
    pub light: Option<String>,
    /// Changed in the last 7 days.
    pub changed: bool,
}

impl Narrow {
    pub fn from_params(p: &HashMap<String, String>) -> Narrow {
        let s = |k: &str| param(p, k).map(str::to_string);
        Narrow {
            filter: Filter { area: s("area"), owner: s("owner"), grade: s("grade"), severity: s("severity"), about: s("about"), q: s("q"), kind_of: s("kind_of"), coverage: s("coverage"), approver: s("approver"), basis: s("basis"), grain: s("grain") },
            on: s("on"),
            light: s("light").map(|l| l.to_ascii_lowercase()),
            changed: matches!(param(p, "changed"), Some("1") | Some("true") | Some("week")),
        }
    }

    /// Anything at all narrows.
    pub fn is_set(&self) -> bool {
        self.narrows_more_than_light() || self.light.is_some()
    }

    /// Something besides the light narrows: things without an area, an owner or a grade (the
    /// space itself, agents) then drop out.
    pub fn narrows_more_than_light(&self) -> bool {
        let f = &self.filter;
        [&f.area, &f.owner, &f.grade, &f.severity, &f.about, &f.q, &f.kind_of, &f.coverage, &f.basis, &f.grain, &self.on].iter().any(|v| v.is_some()) || self.changed
    }

    /// The plane's marks are needed to answer.
    pub fn wants_marks(&self) -> bool {
        self.light.is_some() || self.changed
    }

    fn without(&self, what: &str) -> Narrow {
        let mut n = self.clone();
        match what {
            "area" => n.filter.area = None,
            "owner" => n.filter.owner = None,
            "kind_of" => n.filter.kind_of = None,
            _ => {}
        }
        n
    }
}

/// The names of one kind the Layers let through, in the order of the files: `Ontology::select`
/// (MCP `list`'s own code), then `on`, the light and "changed this week". An error says which
/// filter this kind cannot carry (a grade on actions): the page then shows none of that kind,
/// and says why.
pub fn narrowed(ont: &Ontology, kind: Listed, n: &Narrow, marks: Option<&Marks>) -> Result<Vec<String>, String> {
    if let Some(l) = &n.light {
        if !["look", "red", "amber", "green"].contains(&l.as_str()) {
            return Err(format!("light is look (red or amber), red, amber or green; not '{}'", l));
        }
        if !Marks::has_light(kind) {
            return Err(format!("{} have no light", kind.plural()));
        }
    }
    let mut names = ont.select(kind, &n.filter)?;
    if let Some(e) = &n.on {
        let e = ont.type_(e).map(|t| t.name.clone()).ok_or_else(|| format!("on: no entity named '{}'", e))?;
        names.retain(|x| ont.entities_of(kind, x).contains(&e));
    }
    if n.wants_marks() {
        let m = marks.ok_or("the light and \"changed this week\" need the plane")?;
        if let Some(l) = &n.light {
            names.retain(|x| m.light_is(kind, x, l));
        }
        if n.changed {
            names.retain(|x| m.changed(kind, x));
        }
    }
    Ok(names)
}

/// The kinds the Layers can show that are things with names, in the control's order.
const LAYER_KINDS: [Listed; 7] = [Listed::Entity, Listed::Guardrail, Listed::Link, Listed::Action, Listed::Metric, Listed::Source, Listed::Function];

/// The worst of two severities, as words.
fn worse<'a>(a: &'a str, b: &'a str) -> &'a str {
    let rank = |s: &str| match s {
        "block" => 3,
        "warn" => 2,
        "info" => 1,
        _ => 0,
    };
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// `GET /api/layers`: what the Layers control and the drawings need for one narrowing, from
/// the server, so the page never holds every row (readiness spec, Part 5).
///
/// * `counts`: how many of each kind the narrowing lets through (`why`: the kinds a filter
///   cannot apply to, in words), and `of`: how many there are in all.
/// * `areas`, `owners`, `parents`: the choices for Area, Owner and Kind of, each counted with
///   the other filters on (so Owner shows only owners who have something in Baggage).
/// * `tiles=1`: per entity `[passes, guardrails, actions, metrics, worst severity]` for the
///   kinds `show` names (what the Overview writes on each tile), and per area the totals.
/// * `names=1`: the names of each shown kind (at most 500 a kind): what the Graph keeps
///   around its centre (with `about=`).
pub fn layers(st: &Loaded, full: &Json, marks: Option<&Marks>, p: &HashMap<String, String>) -> Result<Json, String> {
    let ont = &st.ont;
    let n = Narrow::from_params(p);
    // a mistyped area or entity is said once, not as "nothing"
    ont.matcher(&n.filter)?;
    let shown: Vec<String> = match param(p, "show") {
        Some(v) => v.split(',').filter_map(|w| Listed::parse(w).map(|k| k.word().to_string()).or_else(|| (w.trim() == "agent").then(|| "agent".to_string()))).collect(),
        None => LAYER_KINDS.iter().map(|k| k.word().to_string()).collect(),
    };
    let is_shown = |k: Listed| shown.iter().any(|w| w == k.word());
    let mut counts = serde_json::Map::new();
    let mut of = serde_json::Map::new();
    let mut why = serde_json::Map::new();
    let mut sets: HashMap<Listed, Vec<String>> = HashMap::new();
    let total = |k: Listed| match k {
        Listed::Entity => ont.types.len(),
        Listed::Guardrail => ont.constraints.len(),
        Listed::Link => ont.relationships.len(),
        Listed::Action => ont.actions.len(),
        Listed::Metric => ont.metrics.len(),
        Listed::Source => ont.sources.len(),
        Listed::Function => ont.functions.len(),
        _ => 0,
    };
    for k in LAYER_KINDS {
        of.insert(k.word().into(), json!(total(k)));
        match narrowed(ont, k, &n, marks) {
            Ok(v) => {
                counts.insert(k.word().into(), json!(v.len()));
                sets.insert(k, v);
            }
            Err(e) => {
                counts.insert(k.word().into(), json!(0));
                why.insert(k.word().into(), json!(e));
            }
        }
    }
    // agents: a light, nothing else to narrow by
    let agents: Vec<&Json> = full["agents"].as_array().into_iter().flatten().filter(|a| !n.narrows_more_than_light() && n.light.as_deref().map(|l| if l == "look" { matches!(a["light"].as_str(), Some("red") | Some("amber")) } else { a["light"] == l }).unwrap_or(true)).collect();
    counts.insert("agent".into(), json!(agents.len()));
    of.insert("agent".into(), json!(full["agents"].as_array().map(|a| a.len()).unwrap_or(0)));
    if n.narrows_more_than_light() {
        why.insert("agent".into(), json!("agents have no area, owner or grade"));
    }
    // kinds: the "kind of" lines whose kind passes; areas: those with something shown
    let ents: HashSet<&str> = sets.get(&Listed::Entity).map(|v| v.iter().map(|s| s.as_str()).collect()).unwrap_or_default();
    counts.insert("kinds".into(), json!(ont.types.values().filter(|t| t.parent.is_some() && ents.contains(t.name.as_str())).count()));
    of.insert("kinds".into(), json!(ont.types.values().filter(|t| t.parent.is_some()).count()));

    // the choices, each counted with the other filters on: things of the shown kinds
    let things = |nn: &Narrow| -> Vec<(Listed, String)> {
        LAYER_KINDS.iter().filter(|k| is_shown(**k)).flat_map(|k| narrowed(ont, *k, nn, marks).unwrap_or_default().into_iter().map(move |x| (*k, x))).collect()
    };
    let mut by_area_choice: HashMap<String, usize> = HashMap::new();
    for (k, x) in things(&n.without("area")) {
        for a in ont.areas_of(k, &x) {
            *by_area_choice.entry(a).or_insert(0) += 1;
        }
    }
    let mut areas: Vec<(String, usize)> = ont.area_groups().keys().map(|a| (a.clone(), by_area_choice.get(a).copied().unwrap_or(0))).collect();
    for (a, c) in &by_area_choice {
        if !areas.iter().any(|(x, _)| x == a) {
            areas.push((a.clone(), *c));
        }
    }
    let want = n.filter.area.as_ref().and_then(|w| ont.find_area(w).ok());
    let shown_areas = areas.iter().filter(|(a, c)| *c > 0 && want.as_ref().map(|w| crate::ontology::in_area(a, w)).unwrap_or(true)).count();
    counts.insert("area".into(), json!(shown_areas));
    of.insert("area".into(), json!(areas.len()));
    let mut owners: HashMap<String, usize> = HashMap::new();
    for (k, x) in things(&n.without("owner")) {
        let o = match k {
            Listed::Entity => ont.types.get(&x).map(|t| t.owner.trim()),
            Listed::Guardrail => ont.constraints.get(&x).map(|c| c.owner.trim()),
            Listed::Metric => ont.metrics.get(&x).map(|m| m.owner.trim()),
            Listed::Function => ont.functions.get(&x).map(|f| f.owner.trim()),
            _ => None,
        };
        if let Some(o) = o.filter(|o| !o.is_empty()) {
            *owners.entry(o.to_string()).or_insert(0) += 1;
        }
    }
    let mut owners: Vec<(String, usize)> = owners.into_iter().collect();
    owners.sort_by_cached_key(|(o, _)| collate(o));
    let mut parents: HashMap<String, usize> = HashMap::new();
    for (k, x) in things(&n.without("kind_of")) {
        let mut seen: HashSet<String> = HashSet::new();
        for e in ont.entities_of(k, &x) {
            for a in ont.self_and_ancestors(&e) {
                if !ont.kinds_of(&a).is_empty() && seen.insert(a.clone()) {
                    *parents.entry(a).or_insert(0) += 1;
                }
            }
        }
    }
    let mut parents: Vec<(String, usize)> = parents.into_iter().collect();
    parents.sort_by_cached_key(|(o, _)| collate(o));
    parents.truncate(MOST);

    let mut j = json!({
        "version": full["version"],
        "narrowed": n.is_set(),
        "counts": counts, "of": of, "why": why,
        "areas": areas.iter().map(|(a, c)| json!([a, c])).collect::<Vec<_>>(),
        "owners": owners.iter().take(MOST).map(|(a, c)| json!([a, c])).collect::<Vec<_>>(),
        "parents": parents.iter().map(|(a, c)| json!([a, c])).collect::<Vec<_>>(),
    });
    if param(p, "tiles") == Some("1") {
        // [passes, guardrails, actions, metrics, worst severity], for the entities with something to say
        let mut by: HashMap<String, (bool, usize, usize, usize, &str)> = HashMap::new();
        if is_shown(Listed::Entity) {
            for e in sets.get(&Listed::Entity).into_iter().flatten() {
                by.entry(e.clone()).or_insert((false, 0, 0, 0, "")).0 = true;
            }
        }
        let mut by_area: HashMap<String, [usize; 4]> = HashMap::new();
        for (slot, k) in [(1usize, Listed::Guardrail), (2, Listed::Action), (3, Listed::Metric)] {
            if !is_shown(k) {
                continue;
            }
            for x in sets.get(&k).into_iter().flatten() {
                let sev = if k == Listed::Guardrail { ont.constraints.get(x).map(|c| c.severity.to_string()).unwrap_or_default() } else { String::new() };
                let mut in_areas: HashSet<String> = HashSet::new();
                for e in ont.entities_of(k, x) {
                    in_areas.insert(ont.area_word(&e));
                    let t = by.entry(e).or_insert((false, 0, 0, 0, ""));
                    match slot {
                        1 => {
                            t.1 += 1;
                            t.4 = worse(t.4, match sev.as_str() { "block" => "block", "warn" => "warn", "info" => "info", _ => "" });
                        }
                        2 => t.2 += 1,
                        _ => t.3 += 1,
                    }
                }
                for a in in_areas {
                    by_area.entry(a).or_insert([0; 4])[slot] += 1;
                }
            }
        }
        if is_shown(Listed::Entity) {
            for e in sets.get(&Listed::Entity).into_iter().flatten() {
                by_area.entry(ont.area_word(e)).or_insert([0; 4])[0] += 1;
            }
        }
        let mut tiles = serde_json::Map::new();
        for (e, (ok, g, a, m, sev)) in by {
            tiles.insert(e, json!([ok as u8, g, a, m, sev]));
        }
        j["tiles"] = Json::Object(tiles);
        j["by_area"] = json!(by_area);
        // the sources the narrowing keeps, for the Overview's band (a few dozen at most)
        j["sources"] = json!(if is_shown(Listed::Source) { sets.get(&Listed::Source).cloned().unwrap_or_default() } else { Vec::new() });
    }
    if param(p, "names") == Some("1") {
        let mut names = serde_json::Map::new();
        for k in LAYER_KINDS.iter().filter(|k| is_shown(**k)) {
            names.insert(k.word().into(), json!(sets.get(k).map(|v| v.iter().take(MOST).cloned().collect::<Vec<_>>()).unwrap_or_default()));
        }
        j["names"] = Json::Object(names);
    }
    Ok(j)
}

/// A metric as the files say it, plus its label and its recipe in words (`sentence`, one per
/// variant in `sentences`). A recipe that can't be put into words gives no sentence: the page
/// says "counted by its own recipe" and shows the formula under Details. (In `page`, not `serve`:
/// the library has no server, and the plane reads it too.)
pub(crate) fn metric_json(m: &crate::schema::MetricDef, ont: &crate::ontology::Ontology) -> Json {
    let mut j = serde_json::to_value(m).unwrap_or(json!({}));
    // in words only when all of it is: anything shown "as written" is a formula, for Details
    let say = |src: &crate::schema::MetricSource| match crate::review::words::recipe_sentence(src, &crate::review::words::rows_of(ont, src)) {
        (s, None) => Some(s),
        _ => None,
    };
    let sentences: Vec<Json> = if let Some(src) = &m.source {
        vec![json!(say(src).map(|s| crate::edit::sentence(&s)))]
    } else {
        m.variants.iter().map(|v| json!(say(&v.source).map(|s| format!("When {}: {}", v.when, s)))).collect()
    };
    j["label"] = json!(crate::review::words::label(&m.name));
    j["sentence"] = sentences.first().cloned().unwrap_or(Json::Null);
    j["sentences"] = json!(sentences);
    j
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
    fn the_layers_read_the_page_link_s_words() {
        let p: HashMap<String, String> = [("area", "Baggage"), ("grade", "not_accepted"), ("kind_of", " Bag "), ("light", "LOOK"), ("changed", "week"), ("show", "guardrail")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let n = Narrow::from_params(&p);
        assert_eq!((n.filter.area.as_deref(), n.filter.grade.as_deref(), n.filter.kind_of.as_deref()), (Some("Baggage"), Some("not_accepted"), Some("Bag")));
        assert_eq!((n.light.as_deref(), n.changed), (Some("look"), true));
        assert!(n.is_set() && n.narrows_more_than_light() && n.wants_marks());
        let light_only = Narrow::from_params(&[("light".to_string(), "red".to_string())].into_iter().collect());
        assert!(light_only.is_set() && !light_only.narrows_more_than_light(), "a light alone keeps the space's own reasons and the agents");
        assert!(!Narrow::from_params(&HashMap::new()).is_set());
        assert_eq!((worse("warn", "block"), worse("block", "info"), worse("", "info")), ("block", "block", "info"));
    }

    /// An action's name in a guardrail's words (0.4.34): CamelCase split as snake_case is, a name in capitals as it is.
    #[test]
    fn an_action_reads_as_words() {
        let dir = std::env::temp_dir().join(format!("lorefile-page-action-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("actions")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        for name in ["StartSupplierSync", "refund_order", "KPI", "HTTPSync"] {
            std::fs::write(dir.join(format!("actions/{}.yaml", name)), format!("action: {}\ndescription: Something acme does.\n", name)).unwrap();
        }
        let ont = crate::edit::compile_many(&dir, &Default::default()).unwrap();
        // a name that starts with capitals reads as the page's `labelOf` writes it too (0.4.34 review)
        for (name, said) in [("StartSupplierSync", "Start supplier sync"), ("refund_order", "Refund order"), ("KPI", "KPI"), ("HTTPSync", "Http sync")] {
            assert_eq!(group_words(&ont, name), format!("When running {}", said));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
