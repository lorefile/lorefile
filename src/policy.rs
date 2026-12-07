//! Where a decided fact came from, and the space's policy on which changes need more than one
//! click (preview `origin-policy@1`, #76).
//!
//! A decision may say its `origin`: `person` (a person's own edit), `run` (an agent reported it),
//! `web` (it came from a web page) or `system` (Lorefile wrote it). Lorefile fills it from who
//! proposed the change, never from the proposal's text: an agent's decision is `web` when it points
//! at a web page (`source.kind: url`) and `run` otherwise, and an agent can't write `person` or
//! `system` (refused by name at queue time, `decisions::agent_problem`). A person's decision from
//! the page is `person`, and a person may set any value there.
//!
//! `policy:` in `ontology.yaml` says which changes an Accept may not land (`deny: true`) or that need
//! more than one person (`approvers: 2`), each entry matched by `when: { origin, kind, name, entity,
//! fields }` (every part given must match). A policy never accepts anything by itself and never
//! changes a check's verdict: it only makes a proposal wait. A denied change stays pending with the
//! reason; a person can still make the fact their own by editing it on the page. With
//! `approvers: N`, each different person's Accept is recorded on the proposal until the Nth writes.
//! "Approvers" here are people who accept a proposal; an action's `approvals:` (who approves an
//! action) is another thing.

use crate::ontology::Ontology;
use crate::schema::{Origin, PolicyRule};
use crate::trust::{self, Kind};
use crate::validate::{Diag, Level};
use serde_json::Value as Json;
use std::collections::BTreeSet;

/// The preview's name, as `preview:` holds it.
pub const PREVIEW: &str = "origin-policy";

/// How many entries `policy:` may hold; the rest are not read (W167).
pub const MAX_RULES: usize = 20;

/// The space turns the preview on (any revision).
pub fn is_on(ont: &Ontology) -> bool {
    ont.previews_on.iter().any(|n| n.name == PREVIEW)
}

/// The origin a decision has, as a policy reads it: the one written, else what its proposer makes
/// it. `agent`: an agent proposed it (`web` when a source is a web page, `run` otherwise); a person's
/// own edit is `person`.
pub fn origin_of(d: &Json, agent: bool) -> Origin {
    if let Some(o) = d.get("origin").and_then(|o| o.as_str()).and_then(Origin::parse) {
        return o;
    }
    if !agent {
        return Origin::Person;
    }
    if web_source(d) {
        Origin::Web
    } else {
        Origin::Run
    }
}

/// One of a decision's sources is a web page: `kind: url`.
fn web_source(d: &Json) -> bool {
    let one = |s: &Json| s.get("kind").and_then(|k| k.as_str()).is_some_and(|k| k.trim().eq_ignore_ascii_case("url"));
    match d.get("source") {
        Some(Json::Array(a)) => a.iter().any(one),
        Some(s @ Json::Object(_)) => one(s),
        _ => false,
    }
}

/// An agent's ops with each decision's `origin` filled (`web` or `run`, as `origin_of` says), in a
/// space that turns the preview on. What the agent wrote is replaced, except `web`: an agent may say
/// a fact came from the web, never that a person made it (that is refused before this).
pub fn fill_agent_origins(ont: &Ontology, ops: &mut [Json]) {
    if !is_on(ont) {
        return;
    }
    for op in ops.iter_mut() {
        let fill = |d: &mut serde_json::Map<String, Json>| {
            let written = d.get("origin").and_then(|o| o.as_str()).and_then(Origin::parse);
            let o = if written == Some(Origin::Web) { Origin::Web } else { origin_of(&Json::Object(d.clone()), true) };
            let o = if o == Origin::Person || o == Origin::System { if web_source(&Json::Object(d.clone())) { Origin::Web } else { Origin::Run } } else { o };
            d.insert("origin".into(), Json::String(o.word().into()));
        };
        match op.get_mut("decided") {
            Some(Json::Object(d)) => fill(d),
            Some(Json::Array(a)) => a.iter_mut().filter_map(|d| d.as_object_mut()).for_each(fill),
            _ => {}
        }
    }
}

/// One thing a change touches, as a policy matches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// `entity`, `field`, `link`, `guardrail`, `action`, `metric`, `function`, `source`, `word`.
    pub kind: &'static str,
    /// `Supplier`, `Supplier.bank_account`, `OR-001`.
    pub name: String,
    /// The entity it belongs to: its own name, a field's or a link's entity, a binding's.
    pub entity: Option<String>,
    /// A field's own name: `bank_account`.
    pub field: Option<String>,
}

/// Every definition that differs between the two spaces (added, changed or removed), each field of
/// an entity on its own. A review date is no change (the trust fingerprint leaves it out).
pub fn touched(before: &Ontology, after: &Ontology) -> Vec<Touched> {
    let mut out = Vec::new();
    for k in Kind::ALL {
        let (was, now) = (trust::things(before, k), trust::things(after, k));
        let names: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
        for n in names {
            let (a, b) = (was.get(n), now.get(n));
            if a.map(trust::fingerprint) == b.map(trust::fingerprint) {
                continue;
            }
            match k {
                Kind::Entity => {
                    out.push(Touched { kind: "entity", name: n.clone(), entity: Some(n.clone()), field: None });
                    let fields = |v: Option<&Json>| -> serde_json::Map<String, Json> { v.and_then(|v| v.get("properties")).and_then(|p| p.as_object()).cloned().unwrap_or_default() };
                    let (fa, fb) = (fields(a), fields(b));
                    let fnames: BTreeSet<&String> = fa.keys().chain(fb.keys()).collect();
                    for f in fnames {
                        if fa.get(f).map(trust::fingerprint) != fb.get(f).map(trust::fingerprint) {
                            out.push(Touched { kind: "field", name: format!("{}.{}", n, f), entity: Some(n.clone()), field: Some(f.clone()) });
                        }
                    }
                }
                Kind::Binding => out.push(Touched { kind: "entity", name: n.clone(), entity: Some(n.clone()), field: None }),
                Kind::Link => out.push(Touched { kind: "link", name: n.clone(), entity: n.split('.').next().map(str::to_string), field: None }),
                Kind::Metric => out.push(Touched { kind: "metric", name: n.clone(), entity: None, field: None }),
                Kind::Term => out.push(Touched { kind: "word", name: n.clone(), entity: None, field: None }),
                Kind::Guardrail => out.push(Touched { kind: "guardrail", name: n.clone(), entity: None, field: None }),
                Kind::Action => out.push(Touched { kind: "action", name: n.clone(), entity: None, field: None }),
                Kind::Function => out.push(Touched { kind: "function", name: n.clone(), entity: None, field: None }),
                Kind::Source => out.push(Touched { kind: "source", name: n.clone(), entity: None, field: None }),
            }
        }
    }
    out
}

/// Every decision written anywhere in a definition's value, as JSON (its fields', links' and
/// variants' too).
fn decisions_in(v: &Json, out: &mut Vec<Json>) {
    match v {
        Json::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x) {
                    ("decided", Json::Array(a)) => out.extend(a.iter().cloned()),
                    ("extra", _) => {}
                    _ => decisions_in(x, out),
                }
            }
        }
        Json::Array(a) => a.iter().for_each(|x| decisions_in(x, out)),
        _ => {}
    }
}

/// The origins of the decisions the change adds or changes; when it adds none, its proposer's own
/// (`run` for an agent, `person` for a person).
pub fn origins(before: &Ontology, after: &Ontology, agent: bool) -> BTreeSet<Origin> {
    let mut was: Vec<Json> = Vec::new();
    let mut now: Vec<Json> = Vec::new();
    for k in Kind::ALL {
        trust::things(before, k).values().for_each(|v| decisions_in(v, &mut was));
        trust::things(after, k).values().for_each(|v| decisions_in(v, &mut now));
    }
    let mut out = BTreeSet::new();
    for d in now {
        match was.iter().position(|w| w == &d) {
            Some(i) => {
                was.swap_remove(i);
            }
            None => {
                out.insert(origin_of(&d, agent));
            }
        }
    }
    if out.is_empty() {
        out.insert(if agent { Origin::Run } else { Origin::Person });
    }
    out
}

/// What the space's policy says of one change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    /// Why it may not land by Accept, one sentence per entry that denies it.
    pub denied: Vec<String>,
    /// How many different people must accept it (the most any matching entry asks), with the
    /// sentence of that entry; `None` when one is enough.
    pub approvers: Option<(usize, String)>,
}

impl Judged {
    pub fn is_empty(&self) -> bool {
        self.denied.is_empty() && self.approvers.is_none()
    }
}

/// The entries of `policy:` that are read: the first `MAX_RULES`.
fn rules(ont: &Ontology) -> &[PolicyRule] {
    let all = &ont.manifest.policy;
    &all[..all.len().min(MAX_RULES)]
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// One entry's `when` against one touched thing (the origin aside): every part given matches.
fn matches_thing(r: &PolicyRule, t: &Touched) -> bool {
    let w = &r.when;
    let kind_ok = w.kind.as_deref().is_none_or(|k| {
        let k = k.trim().to_ascii_lowercase();
        let k = match k.as_str() {
            "type" => "entity".to_string(),
            "rule" | "constraint" => "guardrail".to_string(),
            "term" => "word".to_string(),
            other => other.to_string(),
        };
        k == t.kind
    });
    let name_ok = w.name.as_deref().is_none_or(|n| same(n, &t.name));
    let entity_ok = w.entity.as_deref().is_none_or(|e| t.entity.as_deref().is_some_and(|x| same(x, e)));
    let fields_ok = w.fields.is_empty() || t.field.as_deref().is_some_and(|f| w.fields.iter().any(|x| same(x, f)));
    kind_ok && name_ok && entity_ok && fields_ok
}

/// What one entry is about, in words: "a change to Supplier.bank_account from a web origin".
pub fn what(r: &PolicyRule) -> String {
    let w = &r.when;
    let mut on: Vec<String> = Vec::new();
    match (w.entity.as_deref(), w.fields.as_slice()) {
        (Some(e), []) => on.push(format!("{} or its fields and links", e.trim())),
        (Some(e), fs) => on.push(fs.iter().map(|f| format!("{}.{}", e.trim(), f.trim())).collect::<Vec<_>>().join(", ")),
        (None, []) => {}
        (None, fs) => on.push(format!("the field{} {}", if fs.len() == 1 { "" } else { "s" }, fs.join(", "))),
    }
    if let Some(n) = w.name.as_deref() {
        on.push(format!("{}{}", w.kind.as_deref().map(|k| format!("{} ", k.trim())).unwrap_or_default(), n.trim()));
    } else if let Some(k) = w.kind.as_deref() {
        on.push(format!("any {}", k.trim()));
    }
    let to = if on.is_empty() { "a change".to_string() } else { format!("a change to {}", on.join(" and ")) };
    match w.origin {
        Some(o) => format!("{} from {} origin", to, o.with_article()),
        None => to,
    }
}

/// The space's policy on one change: `before` the space as it is, `after` with the change; `agent`
/// when an agent proposed it. Empty outside a space that turns the preview on.
pub fn judge(before: &Ontology, after: &Ontology, agent: bool) -> Judged {
    let mut out = Judged::default();
    if !is_on(before) || before.manifest.policy.is_empty() {
        return out;
    }
    let touched = touched(before, after);
    if touched.is_empty() {
        return out;
    }
    let origins = origins(before, after, agent);
    for (i, r) in rules(before).iter().enumerate() {
        if r.when.origin.is_some_and(|o| !origins.contains(&o)) {
            continue;
        }
        let about_things = r.when.kind.is_some() || r.when.name.is_some() || r.when.entity.is_some() || !r.when.fields.is_empty();
        if about_things && !touched.iter().any(|t| matches_thing(r, t)) {
            continue;
        }
        let n = i + 1;
        if r.deny {
            out.denied.push(format!("Policy {}: {} may not land in this space by Accept. A person can make it their own decision by editing it on the page.", n, what(r)));
        }
        if let Some(k) = r.approvers.filter(|k| *k > 1) {
            let k = k as usize;
            if out.approvers.as_ref().is_none_or(|(have, _)| k > *have) {
                out.approvers = Some((k, format!("Policy {}: {} needs {} approvers.", n, what(r), k)));
            }
        }
    }
    out
}

/// The space turns the preview on and writes a policy: only then is there anything to judge.
pub fn guards(ont: &Ontology) -> bool {
    is_on(ont) && !ont.manifest.policy.is_empty()
}

/// Whether an agent proposed it: every proposal but a person's import (`lorefile import --by`).
pub fn agent_proposed(p: &crate::proposals::Proposal) -> bool {
    p.kind != crate::bundle::IMPORT
}

/// The policy on an agent's files before they are queued: compiled with the space as it is.
/// Empty when the space has no policy, or the files don't compile (they are refused anyway).
pub fn judge_files(root: &std::path::Path, before: &Ontology, files: &[(String, String)]) -> Judged {
    if !guards(before) {
        return Judged::default();
    }
    let ov: crate::loader::Overrides = files.iter().filter_map(|(f, t)| crate::edit::safe_rel_path(f).ok().map(|r| (r, Some(t.clone())))).collect();
    match crate::edit::compile_many(root, &ov) {
        Ok(after) => judge(before, &after, true),
        Err(_) => Judged::default(),
    }
}

/// What the proposal's record keeps of it (`proposals::PolicyNote`).
pub fn note(j: &Judged) -> Option<crate::proposals::PolicyNote> {
    (!j.is_empty()).then(|| crate::proposals::PolicyNote { needs_approvers: j.approvers.as_ref().map(|(n, _)| *n), denied: j.denied.clone(), says: j.approvers.as_ref().map(|(_, w)| w.clone()) })
}

/// Why it waits, for the queue's "waits for a person" sentence.
pub fn held_words(j: &Judged) -> Option<String> {
    if j.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = j.denied.iter().map(|d| d.trim_end_matches('.').split(". A person can").next().unwrap_or(d).to_string()).collect();
    if let Some((_, w)) = &j.approvers {
        parts.push(w.trim_end_matches('.').to_string());
    }
    Some(format!("the space's policy says so ({})", parts.join("; ")))
}

/// The review card's `policy`: the sentence, how many approvers it needs and who has approved.
pub fn card(j: &Judged, approvals: &[crate::proposals::PolicyApproval]) -> Json {
    let by: Vec<&str> = approvals.iter().map(|a| a.by.as_str()).collect();
    let mut words: Vec<String> = j.denied.clone();
    if let Some((need, w)) = &j.approvers {
        words.push(if by.is_empty() { format!("{} None of {} yet.", w, need) } else { format!("{} {} of {}: {}.", w, by.len(), need, by.join(", ")) });
    }
    serde_json::json!({ "words": words.join(" "), "denied": j.denied, "need": j.approvers.as_ref().map(|(n, _)| *n), "have": by.len(), "by": by })
}

/// W167: each `policy:` entry that can't do what it says: past the 20th (not read), neither `deny`
/// nor `approvers`, both, `approvers` under 2, `fields` without `entity`, a `kind` Lorefile doesn't
/// match, and one that matches every change.
pub fn w167(ont: &Ontology) -> Vec<Diag> {
    let mut out = Vec::new();
    let say = |m: String| Diag { level: Level::Warning, code: "W167", message: m, file: "ontology.yaml".into(), subject: None, pair: None };
    const KINDS: [&str; 13] = ["entity", "type", "field", "link", "guardrail", "rule", "constraint", "action", "metric", "function", "source", "word", "term"];
    for (i, r) in ont.manifest.policy.iter().enumerate() {
        let n = i + 1;
        if i >= MAX_RULES {
            out.push(say(format!("policy entry {} is past the {}th, so it is not read. Keep at most {} entries.", n, MAX_RULES, MAX_RULES)));
            continue;
        }
        match (r.deny, r.approvers) {
            (false, None) => out.push(say(format!("policy entry {} says neither `deny: true` nor `approvers:`, so it changes nothing. Say which.", n))),
            (true, Some(_)) => out.push(say(format!("policy entry {} says both `deny: true` and `approvers:`; a denied change never lands by Accept, so `approvers:` changes nothing there. Keep one.", n))),
            (false, Some(k)) if k < 2 => out.push(say(format!("policy entry {} asks for {} approver{}; one is what every Accept takes. Write 2 or more, or take the entry out.", n, k, if k == 1 { "" } else { "s" }))),
            _ => {}
        }
        if !r.when.fields.is_empty() && r.when.entity.is_none() {
            out.push(say(format!("policy entry {} names `fields` with no `entity`; it matches those field names on every entity. Name the entity.", n)));
        }
        if let Some(k) = r.when.kind.as_deref().filter(|k| !KINDS.contains(&k.trim().to_ascii_lowercase().as_str())) {
            out.push(say(format!("policy entry {}: `kind: {}` is not one a policy matches ({}), so the entry matches nothing.", n, k, "entity, field, link, guardrail, action, metric, function, source, word")));
        }
        let w = &r.when;
        if w.origin.is_none() && w.kind.is_none() && w.name.is_none() && w.entity.is_none() && w.fields.is_empty() {
            out.push(say(format!("policy entry {} has an empty `when`, so it matches every change an agent proposes.", n)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_origin_comes_from_the_proposer_and_a_web_page() {
        assert_eq!(origin_of(&json!({ "by": "Sam" }), true), Origin::Run);
        assert_eq!(origin_of(&json!({ "by": "Sam", "source": { "kind": "url", "link": "https://supplier.example" } }), true), Origin::Web);
        assert_eq!(origin_of(&json!({ "by": "Sam", "source": [{ "kind": "gmail" }, { "kind": "URL" }] }), true), Origin::Web);
        assert_eq!(origin_of(&json!({ "by": "Sam" }), false), Origin::Person);
        assert_eq!(origin_of(&json!({ "by": "Sam", "origin": "system" }), true), Origin::System);
    }

    #[test]
    fn an_entry_says_what_it_is_about() {
        let r: PolicyRule = serde_yaml::from_str("when: { entity: Supplier, fields: [bank_account] }\napprovers: 2\n").unwrap();
        assert_eq!(what(&r), "a change to Supplier.bank_account");
        let r: PolicyRule = serde_yaml::from_str("when: { origin: web }\ndeny: true\n").unwrap();
        assert_eq!(what(&r), "a change from a web origin");
        let r: PolicyRule = serde_yaml::from_str("when: { kind: metric, origin: run }\ndeny: true\n").unwrap();
        assert_eq!(what(&r), "a change to any metric from a run origin");
    }
}
