//! Areas as people review them (screen-gaps batch 4, theme D): who answers for each area and who
//! reads it (an `owner` and a `reviewer` on an area or a sub-area in `ontology.yaml`, format 3),
//! how far each area's review has come (the review board), and what one area holds (its card).
//!
//! An area holds what Accept this area takes in it (`trust::area_plan`, through
//! `review::big::areas_of_thing`) and classes each definition the same way (`trust::area_class`),
//! so the board's counts are the accept's preview, for every area at once. The page, `/api/areas`,
//! `/api/area` and MCP `list(kind="area")`, `summary(area=…)` and `describe(<area>)` read them.
//!
//! Names only, as everywhere: an owner and a reviewer are a person or a team, never an address.

use crate::ontology::{grouped, in_area, split_area, Filter, Listed, Ontology};
use crate::trust::{self, AreaClass, Kind};
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};

/// A trimmed name, or nothing for an empty one.
fn clean(o: &Option<String>) -> Option<String> {
    o.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Does any area or sub-area name an owner or a reviewer? (They need format 3.)
pub fn any_steward(ont: &Ontology) -> bool {
    ont.manifest.domains.iter().any(|d| clean(&d.owner).is_some() || clean(&d.reviewer).is_some() || d.areas.iter().any(|a| clean(&a.owner).is_some() || clean(&a.reviewer).is_some()))
}

/// Every owner and reviewer as ontology.yaml writes them: (the area's path, owner, reviewer),
/// for each area and sub-area that names either, in the file's order.
pub fn written(ont: &Ontology) -> Vec<(String, Option<String>, Option<String>)> {
    let mut out = Vec::new();
    for d in &ont.manifest.domains {
        let (o, r) = (clean(&d.owner), clean(&d.reviewer));
        if o.is_some() || r.is_some() {
            out.push((d.name.clone(), o, r));
        }
        for a in &d.areas {
            let (o, r) = (clean(&a.owner), clean(&a.reviewer));
            if o.is_some() || r.is_some() {
                out.push((crate::ontology::area_path(&d.name, &a.name), o, r));
            }
        }
    }
    out
}

/// One steward: the name, and the area it comes from when a sub-area has its area's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Steward {
    pub name: String,
    pub from: Option<String>,
}

/// An area's owner and reviewer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stewards {
    pub owner: Option<Steward>,
    pub reviewer: Option<Steward>,
}

/// The owner and the reviewer of an area or a sub-area (by its path, any case): its own, else, for
/// a sub-area, its area's.
pub fn stewards(ont: &Ontology, area: &str) -> Stewards {
    let ds = &ont.manifest.domains;
    // a flat area whose own name holds ` / ` (written before sub-areas) is found whole first
    let whole = ds.iter().find(|d| d.name == area.trim()).or_else(|| ds.iter().find(|d| d.name.eq_ignore_ascii_case(area.trim())));
    let (d, sub) = match whole {
        Some(d) => (Some(d), None),
        None => {
            let (top, sub) = split_area(area.trim());
            let d = ds.iter().find(|d| d.name.eq_ignore_ascii_case(top.trim()));
            (d, sub.and_then(|s| d.and_then(|d| d.areas.iter().find(|a| a.name.eq_ignore_ascii_case(s.trim())))))
        }
    };
    let Some(d) = d else { return Stewards::default() };
    let pick = |own: Option<String>, top: Option<String>| -> Option<Steward> {
        match (own, top) {
            (Some(n), _) => Some(Steward { name: n, from: None }),
            (None, Some(n)) if sub.is_some() => Some(Steward { name: n, from: Some(d.name.clone()) }),
            _ => None,
        }
    };
    match sub {
        Some(a) => Stewards { owner: pick(clean(&a.owner), clean(&d.owner)), reviewer: pick(clean(&a.reviewer), clean(&d.reviewer)) },
        None => Stewards { owner: pick(clean(&d.owner), None), reviewer: pick(clean(&d.reviewer), None) },
    }
}

impl Stewards {
    /// `owner`, `reviewer`, and `owner_from` / `reviewer_from` when a sub-area has its area's.
    pub fn add_json(&self, j: &mut Json) {
        for (k, s) in [("owner", &self.owner), ("reviewer", &self.reviewer)] {
            if let Some(s) = s {
                j[k] = json!(s.name);
                if let Some(f) = &s.from {
                    j[format!("{}_from", k)] = json!(f);
                }
            }
        }
    }

    /// "owner Baggage operations manager · reviewer Baggage lead (Baggage's)"; `None` when neither.
    pub fn words(&self) -> Option<String> {
        let one = |k: &str, s: &Option<Steward>| s.as_ref().map(|s| format!("{} {}{}", k, crate::people::shown(&s.name), s.from.as_ref().map(|f| format!(" ({}'s)", f)).unwrap_or_default()));
        let parts: Vec<String> = [one("owner", &self.owner), one("reviewer", &self.reviewer)].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

// ---------------------------------------------------------------------------
// The review board
// ---------------------------------------------------------------------------

/// How far one area's review has come.
#[derive(Debug, Clone, Default)]
pub struct Row {
    /// As the space writes it: "Baggage", "Baggage / Screening".
    pub area: String,
    /// ontology.yaml names it (an entity can name an area it does not, and "Other" is none).
    pub listed: bool,
    pub entities: usize,
    /// What Accept this area would take: proposed (by an agent or an import) and ungraded.
    pub proposed: usize,
    pub imported: usize,
    pub ungraded: usize,
    /// Done: a person stands behind it.
    pub accepted: usize,
    pub checked: usize,
    /// Changed since a person accepted or checked it: left for a look each.
    pub changed: usize,
    /// The same, per kind: [proposed, ungraded, accepted, checked, changed].
    pub by_kind: IndexMap<Kind, [usize; 5]>,
    /// Who stands behind what is done here: name → (how many, the latest date).
    pub people: IndexMap<String, (usize, String)>,
    /// The latest Accept this area of exactly this area, from the activity log: who, when.
    pub accepts: Option<(String, String)>,
    pub stewards: Stewards,
}

impl Row {
    /// Everything here that carries a grade.
    pub fn total(&self) -> usize {
        self.proposed + self.ungraded + self.accepted + self.checked + self.changed
    }
    /// What Accept this area takes.
    pub fn take(&self) -> usize {
        self.proposed + self.ungraded
    }
    /// What a person still has to read: what the accept takes and what changed since.
    pub fn left(&self) -> usize {
        self.take() + self.changed
    }
    pub fn done(&self) -> usize {
        self.accepted + self.checked
    }

    /// The latest date someone stood behind something here, and who, as the grades say.
    pub fn last(&self) -> Option<(String, String)> {
        self.people.iter().max_by(|a, b| a.1 .1.cmp(&b.1 .1).then(b.0.cmp(a.0))).map(|(n, (_, at))| (n.clone(), at.clone()))
    }

    /// "accepted by Priya on 30 Nov", "by Priya (412) and Sam (3), last on 30 Nov"; `None` when
    /// nobody has.
    pub fn by_words(&self) -> Option<String> {
        let (_, at) = self.last()?;
        let mut v: Vec<(&String, &(usize, String))> = self.people.iter().collect();
        v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then(a.0.cmp(b.0)));
        let names = match v.as_slice() {
            [one] => one.0.clone(),
            [a, b] => format!("{} ({}) and {} ({})", a.0, grouped(a.1 .0), b.0, grouped(b.1 .0)),
            many => format!("{} ({}) and {} others", many[0].0, grouped(many[0].1 .0), many.len() - 1),
        };
        Some(format!("by {}, last on {}", names, trust::short_date(&at)))
    }

    /// The review in a line, for an agent and the tiles: "0 of 412 accepted · 412 proposed by an
    /// agent, not reviewed", "412 of 412 accepted (3 checked against rows) by Priya, last on 30 Nov".
    pub fn words(&self) -> String {
        let total = self.total();
        if total == 0 {
            return "nothing here carries a grade".into();
        }
        let mut s = format!("{} of {} accepted", grouped(self.done()), grouped(total));
        if self.checked > 0 {
            s.push_str(&format!(" ({} checked against rows)", grouped(self.checked)));
        }
        if let Some(b) = self.by_words() {
            s.push_str(&format!(" {}", b));
        }
        let mut rest: Vec<String> = Vec::new();
        if self.proposed > 0 {
            let who = match (self.proposed - self.imported, self.imported) {
                (_, 0) => "proposed by an agent",
                (0, _) => "imported",
                _ => "proposed or imported",
            };
            rest.push(format!("{} {}, not reviewed", grouped(self.proposed), who));
        }
        if self.ungraded > 0 {
            rest.push(format!("{} ungraded", grouped(self.ungraded)));
        }
        if self.changed > 0 {
            rest.push(format!("{} changed since a person graded {}", grouped(self.changed), if self.changed == 1 { "it" } else { "them" }));
        }
        if !rest.is_empty() {
            s.push_str(&format!(" · {}", rest.join(" · ")));
        }
        s
    }

    pub fn to_json(&self) -> Json {
        let (top, sub) = split_area(&self.area);
        let kinds: Map<String, Json> = self
            .by_kind
            .iter()
            .map(|(k, c)| (k.key().to_string(), json!({ "proposed": c[0], "ungraded": c[1], "accepted": c[2], "checked": c[3], "changed": c[4] })))
            .collect();
        let mut j = json!({
            "area": self.area, "top": top, "sub": sub, "listed": self.listed, "entities": self.entities,
            "total": self.total(), "proposed": self.proposed, "imported": self.imported, "ungraded": self.ungraded,
            "accepted": self.accepted, "checked": self.checked, "changed": self.changed,
            "take": self.take(), "left": self.left(), "done": self.done(), "kinds": kinds,
            "words": self.words(),
            "people": self.people.iter().map(|(n, (c, at))| json!({ "name": n, "count": c, "at": at })).collect::<Vec<_>>(),
        });
        if let Some((who, at)) = self.last() {
            j["last"] = json!({ "by": who, "at": at });
        }
        if let Some(b) = self.by_words() {
            j["by_words"] = json!(b);
        }
        if let Some((who, at)) = &self.accepts {
            j["accepted_as_area"] = json!({ "by": who, "at": at });
        }
        self.stewards.add_json(&mut j);
        if let Some(w) = self.stewards.words() {
            j["stewards_words"] = json!(w);
        }
        j
    }
}

/// The rows the board has: every area ontology.yaml names (each top area, its sub-areas right
/// after it), then any an entity names that it does not, then "Other".
fn row_names(ont: &Ontology) -> Vec<String> {
    let mut names = ont.area_names();
    for a in ont.area_groups().keys() {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(a)) {
            names.push(a.clone());
        }
    }
    names
}

/// Every area's review, worked out in one pass over what carries a grade. `activity` is the
/// space's activity log, newest first (`proposals::activity`), for the last Accept this area of
/// each; pass none to leave it out.
pub fn board(ont: &Ontology, activity: &[Json]) -> Vec<Row> {
    build(ont, row_names(ont), activity)
}

/// The rows for these areas (each as the space writes it).
fn build(ont: &Ontology, names: Vec<String>, activity: &[Json]) -> Vec<Row> {
    let listed: Vec<String> = ont.area_names();
    let groups = ont.area_groups();
    let mut rows: Vec<Row> = names
        .iter()
        .map(|n| Row {
            area: n.clone(),
            listed: listed.contains(n),
            entities: groups.iter().filter(|(a, _)| in_area(a, n)).map(|(_, ts)| ts.len()).sum(),
            stewards: stewards(ont, n),
            ..Default::default()
        })
        .collect();
    for (k, name) in &ont.graded.all {
        let areas = crate::review::big::areas_of_thing(ont, trust::review_kind(*k), name);
        if areas.is_empty() {
            continue;
        }
        let st = ont.grade_of(*k, name);
        let class = trust::area_class(&st);
        let imported = class == AreaClass::Proposed && st.record.as_ref().map(trust::imported_by_person).unwrap_or(false);
        let who = match class {
            AreaClass::Accepted | AreaClass::Checked => st.record.as_ref().map(|r| (trust::who_said(&r.by), r.at.clone())),
            _ => None,
        };
        for row in rows.iter_mut().filter(|r| areas.iter().any(|a| in_area(a, &r.area))) {
            let c = row.by_kind.entry(*k).or_insert([0; 5]);
            match class {
                AreaClass::Proposed => {
                    row.proposed += 1;
                    c[0] += 1;
                    if imported {
                        row.imported += 1;
                    }
                }
                AreaClass::Ungraded => {
                    row.ungraded += 1;
                    c[1] += 1;
                }
                AreaClass::Accepted => {
                    row.accepted += 1;
                    c[2] += 1;
                }
                AreaClass::Checked => {
                    row.checked += 1;
                    c[3] += 1;
                }
                AreaClass::Changed => {
                    row.changed += 1;
                    c[4] += 1;
                }
            }
            if let Some((n, at)) = &who {
                let e = row.people.entry(n.clone()).or_insert((0, String::new()));
                e.0 += 1;
                if at > &e.1 {
                    e.1 = at.clone();
                }
            }
        }
    }
    // the last Accept this area of each, as the server logged it: "accepted 412 definitions in Baggage"
    for row in rows.iter_mut() {
        let tail = format!(" in {}", row.area);
        if let Some(a) = activity.iter().find(|a| a["text"].as_str().map(|t| t.starts_with("accepted ") && t.ends_with(&tail) && t.contains(" definition")).unwrap_or(false)) {
            row.accepts = Some((trust::who_said(a["who"].as_str().unwrap_or("")), a["at"].as_str().unwrap_or("").to_string()));
        }
    }
    rows
}

/// One area's row, as the board has it (by its name as the space writes it, any case).
pub fn row(ont: &Ontology, area: &str, activity: &[Json]) -> Option<Row> {
    let name = row_names(ont).into_iter().find(|r| r.eq_ignore_ascii_case(area.trim()))?;
    build(ont, vec![name], activity).pop()
}

/// The board as `/api/areas` sends it: the rows, the whole space's counts, and how many
/// definitions are in no area (no area's accept takes them).
pub fn board_json(ont: &Ontology, activity: &[Json]) -> Json {
    let rows = board(ont, activity);
    let c = ont.graded.counts();
    let outside = ont
        .graded
        .all
        .iter()
        .filter(|(k, n)| crate::review::big::areas_of_thing(ont, trust::review_kind(*k), n).is_empty() && !matches!(trust::area_class(&ont.grade_of(*k, n)), AreaClass::Accepted | AreaClass::Checked))
        .count();
    // decisions still to settle (format 4): asked and open, or two sources that disagree, and no later
    // decision says it replaces it (`supersedes:`, 0.4.18)
    let settle: Vec<crate::decisions::Row> = crate::decisions::to_settle(ont);
    json!({
        "areas": rows.iter().map(Row::to_json).collect::<Vec<_>>(),
        "counts": c,
        "has_file": ont.graded.has_file,
        "outside": outside,
        "stewards": any_steward(ont),
        // each says whether it reads as an AI's rule rather than a question (W184, 0.4.21)
        "to_settle": settle.iter().map(crate::decisions::settle_json).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// One area's card
// ---------------------------------------------------------------------------

/// What one area holds, for its card on the Overview and MCP `describe(<area>)`: its words and
/// stewards, its sub-areas, how many entities, guardrails (and how many block), actions, metrics
/// and words are in it (the same names `list(kind, area=…)` gives), its links within and to and
/// from other areas, and its review. `None` when the space has no such area.
pub fn card(ont: &Ontology, wanted: &str, activity: &[Json]) -> Option<Json> {
    let area = ont.resolve_area(wanted).ok()?;
    let (top, sub) = split_area(&area);
    let count = |k: Listed| ont.select(k, &Filter { area: Some(area.clone()), ..Default::default() }).map(|v| v.len()).unwrap_or(0);
    let blocking = ont.select(Listed::Guardrail, &Filter { area: Some(area.clone()), severity: Some("block".into()), ..Default::default() }).map(|v| v.len()).unwrap_or(0);
    let groups = ont.area_groups();
    let mut entities: Vec<&str> = groups.iter().filter(|(a, _)| in_area(a, &area)).flat_map(|(_, ts)| ts.iter().map(|t| t.name.as_str())).collect();
    entities.sort_by(|a, b| ont.link_count(b).cmp(&ont.link_count(a)).then(a.cmp(b)));
    // links: within, out to another area, in from another; another area by its top when this is a top area
    let other = |e: &str| -> String {
        let a = ont.area_word(e);
        if sub.is_none() { crate::ontology::area_top(&a).to_string() } else { a }
    };
    let (mut within, mut out, mut inn): (usize, IndexMap<String, usize>, IndexMap<String, usize>) = (0, IndexMap::new(), IndexMap::new());
    for r in &ont.relationships {
        let (f, t) = (in_area(&ont.area_word(&r.from), &area), in_area(&ont.area_word(&r.to), &area));
        match (f, t) {
            (true, true) => within += 1,
            (true, false) if ont.types.contains_key(&r.to) => *out.entry(other(&r.to)).or_default() += 1,
            (false, true) => *inn.entry(other(&r.from)).or_default() += 1,
            _ => {}
        }
    }
    let by = |m: IndexMap<String, usize>| -> Vec<Json> {
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter().map(|(a, n)| json!({ "area": a, "links": n })).collect()
    };
    let subs: Vec<Json> = if sub.is_none() {
        ont.area_names().into_iter().filter(|a| a != &area && in_area(a, &area)).map(|a| json!({ "area": a, "entities": groups.iter().filter(|(g, _)| in_area(g, &a)).map(|(_, ts)| ts.len()).sum::<usize>() })).collect()
    } else {
        vec![]
    };
    let mut j = json!({
        "kind": "area", "name": area, "top": top, "sub": sub,
        "description": ont.area_description(&area).unwrap_or(""),
        "sub_areas": subs,
        "entities": entities.len(),
        "entity_names": entities.iter().take(30).collect::<Vec<_>>(),
        "guardrails": count(Listed::Guardrail), "blocking": blocking,
        "actions": count(Listed::Action), "metrics": count(Listed::Metric), "words": count(Listed::Word),
        "links": { "within": within, "out": by(out), "in": by(inn) },
        "lists": {
            "entities": format!("list(kind=\"entity\", area={})", json!(area)),
            "guardrails": format!("list(kind=\"guardrail\", area={})", json!(area)),
            "actions": format!("list(kind=\"action\", area={})", json!(area)),
            "metrics": format!("list(kind=\"metric\", area={})", json!(area)),
            "words": format!("list(kind=\"word\", area={})", json!(area)),
            "not_accepted": format!("list(kind=\"guardrail\", area={}, grade=\"not_accepted\")", json!(area)),
        },
    });
    let st = stewards(ont, &area);
    st.add_json(&mut j);
    if let Some(r) = row(ont, &area, activity) {
        j["review"] = r.to_json();
    }
    Some(j)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Domain, SubArea};

    fn ont_with(domains: Vec<Domain>) -> Ontology {
        let mut o = Ontology::default();
        o.manifest.domains = domains;
        o
    }

    #[test]
    fn a_sub_area_has_its_areas_stewards_unless_it_names_its_own() {
        let o = ont_with(vec![Domain {
            name: "Baggage".into(),
            owner: Some("Baggage operations manager".into()),
            reviewer: Some("Baggage lead".into()),
            areas: vec![SubArea { name: "Screening".into(), reviewer: Some("Screening lead".into()), ..Default::default() }, SubArea { name: "Reclaim".into(), ..Default::default() }],
            ..Default::default()
        }]);
        let top = stewards(&o, "Baggage");
        assert_eq!(top.owner, Some(Steward { name: "Baggage operations manager".into(), from: None }));
        let s = stewards(&o, "baggage / screening");
        assert_eq!(s.reviewer, Some(Steward { name: "Screening lead".into(), from: None }), "its own reviewer");
        assert_eq!(s.owner, Some(Steward { name: "Baggage operations manager".into(), from: Some("Baggage".into()) }), "its area's owner");
        assert_eq!(stewards(&o, "Baggage / Reclaim").words().unwrap(), "owner Baggage operations manager (Baggage's) · reviewer Baggage lead (Baggage's)");
        assert_eq!(stewards(&o, "Nowhere"), Stewards::default());
        assert!(any_steward(&o));
        assert_eq!(written(&o).len(), 2, "the area and the one sub-area that names its own");
        assert!(!any_steward(&ont_with(vec![Domain { name: "Core".into(), owner: Some("  ".into()), ..Default::default() }])), "an empty name is none");
    }
}
