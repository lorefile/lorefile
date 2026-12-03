//! Decisions (format 4, 0.3.4 item 1): who decided a definition, when and where, kept as
//! structure on the definition itself. This module gathers every decision in a space, one row
//! each, for `list(kind="decision")`, the SQL `decisions` table, People's counts and the review
//! board, and checks them (W139). Lorefile keeps a pointer and our words, never the thread.

use crate::ontology::Ontology;
use crate::schema::{Decision, DecisionSource, DECISION_SOURCES};
use serde::Serialize;
use serde_yaml::Value as Yaml;

/// One decision, wherever it is written.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    /// What it is on: metric, variant, guardrail, word, entity, field, link, binding, sample,
    /// action, function, source, row, skip or waiver.
    pub on: &'static str,
    /// Which one: `revenue`, `revenue [channel == "web"]`, `Order.status`, `Plan:PRO`,
    /// `refund_order skips OR-002`, `Order waives OR-001 for O-7`.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub by: String,
    pub at: String,
    /// decided, open or conflict.
    pub status: String,
    pub statement: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<DecisionSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    pub file: String,
    /// The definition to open for it (`describe` takes this name).
    pub open: String,
}

impl Row {
    fn of(on: &'static str, name: String, open: &str, file: &str, d: &Decision) -> Row {
        Row { on, name, id: d.id.clone(), by: d.by.trim().to_string(), at: d.at.trim().to_string(), status: d.status_word(), statement: d.statement.trim().to_string(), sources: d.sources(), supersedes: d.supersedes.clone(), file: file.to_string(), open: open.to_string() }
    }

    /// One line for `list`: "open · metric revenue · Head of finance, 2026-11-20 (gmail 7f3e…): Revenue excludes staff orders."
    pub fn line(&self) -> String {
        let src: Vec<String> = self.sources.iter().map(|s| format!("{}{}", s.kind, s.reference.as_deref().map(|r| format!(" {}", r)).unwrap_or_default())).collect();
        let when = if self.at.is_empty() { String::new() } else { format!(", {}", self.at) };
        let who = if self.by.is_empty() { "someone".to_string() } else { self.by.clone() };
        let src = if src.is_empty() { String::new() } else { format!(" ({})", src.join("; ")) };
        format!("- {} · {} {} · {}{}{}: {}", self.status, self.on, self.name, who, when, src, self.statement)
    }
}

/// The decisions an inline `instances:` row carries under `decided:` (when the entity declares
/// no field of that name): one decision or a list.
pub fn row_decisions(v: &Yaml) -> Vec<Decision> {
    match v {
        Yaml::Sequence(_) => serde_yaml::from_value(v.clone()).unwrap_or_default(),
        Yaml::Mapping(_) => serde_yaml::from_value::<Decision>(v.clone()).map(|d| vec![d]).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Every decision in the space, in file order: metrics and their variants, guardrails, words,
/// entities (their fields, links, bindings, inline rows and waivers), actions (their skips and
/// waivers), functions and sources.
pub fn all(ont: &Ontology) -> Vec<Row> {
    let mut out = Vec::new();
    let mut push = |on: &'static str, name: String, open: &str, file: &str, ds: &[Decision]| {
        for d in ds {
            out.push(Row::of(on, name.clone(), open, file, d));
        }
    };
    for m in ont.metrics.values() {
        push("metric", m.name.clone(), &m.name, &m.file, &m.decided);
        for v in &m.variants {
            push("variant", format!("{} [{}]", m.name, v.when.trim()), &m.name, &m.file, &v.decided);
        }
    }
    for c in ont.constraints.values() {
        push("guardrail", c.id.clone(), &c.id, &c.file, &c.decided);
    }
    for g in &ont.glossary {
        push("word", g.term.clone(), &g.term, g.file_or_default(), &g.decided);
    }
    for t in ont.types.values() {
        push("entity", t.name.clone(), &t.name, &t.file, &t.decided);
        for (pn, p) in t.own_properties() {
            if let crate::schema::PropertySpec::Full(p) = p {
                push("field", format!("{}.{}", t.name, pn), &t.name, &t.file, &p.decided);
            }
        }
        if let Some(s) = &t.source {
            push("binding", t.name.clone(), &t.name, &t.file, &s.decided);
        }
        if let Some(s) = &t.sample {
            push("sample", t.name.clone(), &t.name, &t.file, &s.decided);
        }
        if !t.properties.contains_key("decided") {
            let kp = t.key_property();
            for inst in &t.instances {
                let Some(v) = inst.get("decided") else { continue };
                let key = kp.as_ref().and_then(|k| inst.get(k)).or_else(|| inst.get("id")).or_else(|| inst.get("name")).map(crate::ontology::yaml_words).unwrap_or_else(|| "?".into());
                push("row", format!("{}:{}", t.name, key), &t.name, &t.file, &row_decisions(v));
            }
        }
    }
    for r in &ont.relationships {
        push("link", r.qualified(), &r.qualified(), &r.file, &r.decided);
    }
    for a in ont.actions.values() {
        push("action", a.name.clone(), &a.name, &a.file, &a.decided);
    }
    for f in ont.functions.values() {
        push("function", f.name.clone(), &f.name, &f.file, &f.decided);
    }
    for s in ont.sources.values() {
        push("source", s.connection.clone(), &s.connection, &s.file, &s.decided);
    }
    // approved exceptions are decisions too: a skip that says who and when, and every waiver
    for a in ont.actions.values() {
        for k in a.skips.iter().filter(|k| k.by.is_some() || k.at.is_some() || k.source.is_some()) {
            out.push(Row { on: "skip", name: format!("{} skips {}", a.name, k.id), id: None, by: k.by.clone().unwrap_or_default(), at: k.at.clone().unwrap_or_default(), status: "decided".into(), statement: k.reason.trim().to_string(), sources: k.source.clone().into_iter().collect(), supersedes: None, file: a.file.clone(), open: a.name.clone() });
        }
    }
    let waivers = ont.types.values().map(|t| (&t.name, &t.file, &t.waivers)).chain(ont.actions.values().map(|a| (&a.name, &a.file, &a.waivers)));
    for (owner, file, ws) in waivers {
        for w in ws {
            out.push(Row { on: "waiver", name: format!("{} waives {} for {}", owner, w.rule, w.row), id: None, by: w.by.trim().to_string(), at: w.at.trim().to_string(), status: "decided".into(), statement: w.reason.trim().to_string(), sources: w.source.clone().into_iter().collect(), supersedes: None, file: file.clone(), open: owner.clone() });
        }
    }
    out
}

/// What `list(kind="decision")` narrows by.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub status: Option<String>,
    pub by: Option<String>,
    pub source_kind: Option<String>,
    /// The definition it is on, or part of its name (`revenue`, `Order`).
    pub about: Option<String>,
    pub q: Option<String>,
}

/// The decisions that pass the filter.
pub fn select(ont: &Ontology, f: &Filter) -> Vec<Row> {
    let has = |hay: &str, needle: &Option<String>| needle.as_ref().map(|n| hay.to_lowercase().contains(&n.trim().to_lowercase())).unwrap_or(true);
    all(ont)
        .into_iter()
        // `open` is everything not settled: an open question, and two sources that disagree
        .filter(|r| f.status.as_ref().map(|s| { let s = s.trim().to_ascii_lowercase(); r.status == s || (s == "open" && r.status == "conflict") }).unwrap_or(true))
        .filter(|r| has(&r.by, &f.by))
        .filter(|r| f.source_kind.as_ref().map(|k| r.sources.iter().any(|s| s.kind.eq_ignore_ascii_case(k.trim()))).unwrap_or(true))
        .filter(|r| f.about.as_ref().map(|a| r.open.eq_ignore_ascii_case(a.trim()) || r.name.to_lowercase().contains(&a.trim().to_lowercase())).unwrap_or(true))
        .filter(|r| has(&format!("{} {}", r.name, r.statement), &f.q))
        .collect()
}

/// Our words, never the thread's (W139; refused by every op): one line of at most 280 characters,
/// with no email address, no mail header (`From:`, `Subject:`, "wrote:"), no `>` quote line and
/// no long quoted passage.
pub fn statement_ok(s: &str) -> Result<(), String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("a decision says what was decided, in our own words (`statement`)".into());
    }
    if t.chars().count() > 280 {
        return Err(format!("a decision's statement is at most 280 characters, our own words; this one is {}", t.chars().count()));
    }
    if t.contains('\n') || t.contains('\r') {
        return Err("a decision's statement is one line, our own words: never pasted from the thread".into());
    }
    let lower = t.to_lowercase();
    if ["from:", "subject:", "sent:", "wrote:", "cc:", "to: "].iter().any(|h| lower.contains(h)) || t.starts_with('>') {
        return Err("a decision's statement looks copied from a message (a mail header or a quote line): say it in our own words and keep the thread behind its link".into());
    }
    if t.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '@' && c != '.');
        w.contains('@') && w.split('@').nth(1).map(|d| d.contains('.')).unwrap_or(false)
    }) {
        return Err("a decision's statement holds an email address: name the person or their role instead".into());
    }
    for (open, close) in [('"', '"'), ('“', '”')] {
        let mut rest = t;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len_utf8()..];
            let Some(j) = after.find(close) else { break };
            if after[..j].split_whitespace().count() > 8 {
                return Err("a decision's statement quotes more than a few words: say it in our own words and keep the thread behind its link".into());
            }
            rest = &after[j + close.len_utf8()..];
        }
    }
    Ok(())
}

/// What is wrong with one decision, in words (W139); empty when nothing.
pub fn problems(d: &Decision) -> Vec<String> {
    let mut out = Vec::new();
    if d.by.trim().is_empty() {
        out.push("says no `by` (who decided: a name or a role)".to_string());
    } else if let Err(why) = crate::people::owner_ok(d.by.trim()) {
        out.push(format!("`by: {}`: {}", d.by.trim(), why));
    }
    let status = d.status_word();
    if !crate::schema::DECISION_STATUS.contains(&status.as_str()) {
        out.push(format!("`status: {}` is not one of {}", status, crate::schema::DECISION_STATUS.join(", ")));
    }
    let at = d.at.trim();
    if at.is_empty() {
        if status == "decided" {
            out.push("says no `at` (the date it was decided)".to_string());
        }
    } else if chrono::NaiveDate::parse_from_str(at, "%Y-%m-%d").is_err() {
        out.push(format!("`at: {}` is not a date like 2026-11-20", at));
    }
    if let Err(why) = statement_ok(&d.statement) {
        out.push(why);
    }
    let sources = d.sources();
    if status == "conflict" && sources.len() < 2 {
        out.push("is a conflict, so it names both sides: two `source:` entries".to_string());
    }
    for s in &sources {
        let k = s.kind.trim().to_ascii_lowercase();
        if k.is_empty() {
            out.push("has a `source:` with no `kind` (gmail, slack, call, document, contract, meeting or url)".to_string());
        } else if k == crate::run::RUN_KIND {
            // a step of an agent's own run (learn_run, 0.3.6): expected, and nothing to fix. Format 4's list
            // is frozen, so `run` waits for format 5; the words "kept as written" keep it a warning everywhere
            out.push(format!("`source.kind: run` points at a step of an agent's run, saved with learn_run. That is expected: format 4's list of kinds ({}) has no `run` yet, so it is kept as written until format 5 adds it, and nothing needs fixing", DECISION_SOURCES.join(", ")));
        } else if !DECISION_SOURCES.contains(&k.as_str()) {
            out.push(format!("`source.kind: {}` is not one of {}; it is kept as written", s.kind.trim(), DECISION_SOURCES.join(", ")));
        }
        if let Some(l) = s.link.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            if !(l.starts_with("https://") || l.starts_with("http://")) {
                out.push(format!("`source.link: {}` is not a web address; Lorefile shows it as a link and never fetches it", l));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_our_own_words() {
        assert!(statement_ok("Revenue excludes staff orders.").is_ok());
        assert!(statement_ok("The renewal is \"monthly, not yearly\", says the order form.").is_ok());
        assert!(statement_ok("").is_err());
        assert!(statement_ok(&"word ".repeat(80)).is_err());
        assert!(statement_ok("line one\nline two").is_err());
        assert!(statement_ok("On Tue, Sam wrote: leave staff orders out").is_err());
        assert!(statement_ok("Ask sam@shop.example about it").is_err());
        assert!(statement_ok("They said \"we never count staff orders as marketing revenue at all, ever\"").is_err());
    }

    #[test]
    fn a_decision_is_checked() {
        let d: Decision = serde_yaml::from_str("by: Finance lead\nat: 2026-11-20\nstatement: Revenue excludes staff orders.\nsource: { kind: gmail, ref: 7f3e91, link: \"https://mail.example/7f3e91\" }\n").unwrap();
        assert!(problems(&d).is_empty(), "{:?}", problems(&d));
        let c: Decision = serde_yaml::from_str("by: Sales lead\nstatement: The pricing page says monthly, the order form says yearly.\nstatus: conflict\nsource: { kind: document, ref: pricing-page }\n").unwrap();
        assert!(problems(&c).iter().any(|p| p.contains("both sides")), "{:?}", problems(&c));
        let bad: Decision = serde_yaml::from_str("by: ''\nat: last week\nstatement: x\nstatus: maybe\nsource: { kind: fax, link: www.example }\n").unwrap();
        let p = problems(&bad);
        assert_eq!(p.len(), 5, "{:?}", p);
    }
}

/// The kinds of item a file holds, as (list, id key): what `keep` looks through.
const ITEMS: [(&str, &str); 8] = [("metrics", "metric"), ("constraints", "id"), ("actions", "action"), ("entities", "entity"), ("terms", "term"), ("functions", "function"), ("sources", "connection"), ("relationships", "relationship")];

/// Copies `decided:` from `old` onto `new` wherever `new` left one out, inside an item: its
/// variants (by `when`), fields, links, binding and sample. Returns how many lists it copied.
fn carry(old: &Yaml, new: &mut serde_yaml::Mapping) -> usize {
    let k = |s: &str| Yaml::String(s.to_string());
    let mut n = 0;
    if let Some(d) = old.get("decided").filter(|d| d.as_sequence().map(|l| !l.is_empty()).unwrap_or(d.is_mapping())) {
        if new.get(k("decided")).map(|v| v.is_null() || v.as_sequence().map(|l| l.is_empty()).unwrap_or(false)).unwrap_or(true) {
            new.insert(k("decided"), d.clone());
            n += 1;
        }
    }
    if let (Some(ov), Some(Yaml::Sequence(nv))) = (old.get("variants").and_then(|v| v.as_sequence()), new.get_mut(k("variants"))) {
        for x in nv.iter_mut() {
            let when = x.get("when").and_then(|w| w.as_str()).map(|w| w.trim().to_string());
            if let (Some(w), Some(xm)) = (when, x.as_mapping_mut()) {
                if let Some(o) = ov.iter().find(|o| o.get("when").and_then(|ow| ow.as_str()).map(|ow| ow.trim() == w).unwrap_or(false)) {
                    n += carry(o, xm);
                }
            }
        }
    }
    for map_key in ["properties", "relationships"] {
        if let (Some(om), Some(Yaml::Mapping(nm))) = (old.get(map_key).and_then(|v| v.as_mapping()), new.get_mut(k(map_key))) {
            for (name, nvv) in nm.iter_mut() {
                if let (Some(o), Some(x)) = (om.get(name), nvv.as_mapping_mut()) {
                    n += carry(o, x);
                }
            }
        }
    }
    for one in ["source", "sample"] {
        if let (Some(o), Some(Yaml::Mapping(x))) = (old.get(one), new.get_mut(k(one))) {
            n += carry(o, x);
        }
    }
    n
}

/// An agent's whole new text of a file, with every decision the old text had that the new one
/// left out put back (0.3.4 item 1: decisions are kept through every rewrite). Only the items
/// that lost one are written again. Returns the text and how many it put back.
pub fn keep(old_text: &str, new_text: &str, file: &str) -> (String, usize) {
    let (Ok(old), Ok(new)) = (serde_yaml::from_str::<Yaml>(old_text), serde_yaml::from_str::<Yaml>(new_text)) else { return (new_text.to_string(), 0) };
    let mut text = new_text.to_string();
    let mut total = 0;
    for (list, id_key) in ITEMS {
        let olds: Vec<&Yaml> = if old.get(id_key).is_some() && old.get(list).is_none() { vec![&old] } else { old.get(list).and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default() };
        for o in olds {
            let Some(id) = o.get(id_key).map(crate::ontology::yaml_words) else { continue };
            let exists = if new.get(id_key).map(crate::ontology::yaml_words).as_deref() == Some(id.as_str()) {
                true
            } else {
                new.get(list).and_then(|l| l.as_sequence()).map(|l| l.iter().any(|x| x.get(id_key).map(crate::ontology::yaml_words).as_deref() == Some(id.as_str()))).unwrap_or(false)
            };
            if !exists {
                continue;
            }
            let mut put = 0;
            if let Ok(t) = crate::patch::edit_item(&text, file, list, id_key, &id, |m| {
                put = carry(o, m);
                Ok(())
            }) {
                if put > 0 {
                    text = t;
                    total += put;
                }
            }
        }
    }
    (text, total)
}

#[cfg(test)]
mod keep_tests {
    #[test]
    fn a_rewrite_that_drops_decisions_gets_them_back() {
        let old = "metrics:\n  - metric: revenue\n    description: Paid orders.\n    source: { connection: shop, table: orders }\n    decided:\n      - { by: Finance lead, at: 2026-11-20, statement: Staff orders are out. }\n    variants:\n      - when: channel == \"web\"\n        source: { connection: shop, table: web_orders }\n        decided: [{ by: Growth lead, at: 2026-11-21, statement: Web orders only. }]\n";
        let new = "metrics:\n  - metric: revenue\n    description: Paid orders, net of refunds.\n    source: { connection: shop, table: orders }\n    variants:\n      - when: channel == \"web\"\n        source: { connection: shop, table: web_orders }\n";
        let (t, n) = super::keep(old, new, "logic/m.yaml");
        assert_eq!(n, 2, "{}", t);
        let v: serde_yaml::Value = serde_yaml::from_str(&t).unwrap();
        assert_eq!(v["metrics"][0]["description"], "Paid orders, net of refunds.");
        assert_eq!(v["metrics"][0]["decided"][0]["by"], "Finance lead");
        assert_eq!(v["metrics"][0]["variants"][0]["decided"][0]["by"], "Growth lead");
        // nothing to put back: unchanged
        let (same, n) = super::keep(old, old, "logic/m.yaml");
        assert_eq!((same.as_str(), n), (old, 0));
    }
}
