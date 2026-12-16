//! Review dates (preview `review-by@1`, #77): when a person should look at a definition or a
//! decided fact again. A space that turns the preview on may write `review_by: 2026-06-30` on a
//! definition (every kind but the space and a source) and on a decision. Past that day, `validate`
//! says W166, `summary` gives a "Past review" line and marks the item PAST REVIEW, `describe` says
//! so in a sentence and `check` adds a note. A review date is about attention, never correctness:
//! no verdict, result, mask or grade reads it (rule 2), and the trust fingerprint leaves it out, so
//! setting one keeps a grade. "Today" is the UTC day every date Lorefile writes itself is
//! (`trust::today`, which `LOREFILE_NOW` sets).

use crate::ontology::Ontology;
use crate::validate::{Diag, Level, Subject};
use chrono::NaiveDate;
use std::collections::HashSet;

/// The preview's name, as `preview:` holds it.
pub const PREVIEW: &str = "review-by";

/// One review date in a space, wherever it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    /// The kind of definition, from `preview::KINDS` (`word`, `field`, `decision`).
    pub kind: &'static str,
    /// Its name as `extra::Owned` names it: `day rate`, `Acme.payment_terms`, `1 of word day rate`.
    pub name: String,
    /// For a decision, what it is on: (`word`, `day rate`).
    pub on: Option<(&'static str, String)>,
    /// The definition whose line in `summary` it belongs to: (`entity`, `Acme`) for a field of Acme.
    pub top: (&'static str, String),
    pub file: String,
    pub subject: Option<(&'static str, String)>,
    /// The date as written.
    pub date: String,
}

impl Due {
    /// The day, when `date` is one.
    pub fn day(&self) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d").ok()
    }

    /// Before today: past its review date.
    pub fn is_past(&self, today: NaiveDate) -> bool {
        self.day().is_some_and(|d| d < today)
    }

    /// The item in a sentence's words: `word "day rate"`, `decision 2 on metric "revenue"`.
    pub fn words(&self) -> String {
        match &self.on {
            Some((kind, owner)) => {
                let which = self.name.split(" of ").next().unwrap_or("").trim();
                format!("decision {} on {} \"{}\"", which, kind, owner)
            }
            None => format!("{} \"{}\"", if self.kind == "question" { "known question" } else { self.kind }, self.name),
        }
    }

    /// The name the summary's line uses: the definition's own (`day rate`, `Acme.payment_terms`),
    /// a decision's being what it is on.
    pub fn short(&self) -> &str {
        match &self.on {
            Some((_, owner)) => owner,
            None => &self.name,
        }
    }
}

/// Today, as every date check reads it.
pub fn today() -> NaiveDate {
    NaiveDate::parse_from_str(&crate::trust::today(), "%Y-%m-%d").unwrap_or_else(|_| chrono::Utc::now().date_naive())
}

/// The space turns the preview on (any revision): only then can a file hold a review date.
pub fn is_on(ont: &Ontology) -> bool {
    ont.previews_on.iter().any(|n| n.name == PREVIEW)
}

/// Every review date in the space: each definition's and each decision's (an inline row's too).
pub fn all(ont: &Ontology) -> Vec<Due> {
    let mut out: Vec<Due> = crate::extra::every_definition(ont)
        .into_iter()
        .filter_map(|o| {
            let date = o.review_by?.trim().to_string();
            if date.is_empty() {
                return None;
            }
            Some(Due { kind: o.kind, name: o.name.clone(), on: o.owner.clone(), top: o.top.clone(), file: o.file.clone(), subject: o.subject.clone(), date })
        })
        .collect();
    // an inline row's decisions, parsed from the row as `decisions::all` reads them
    for t in ont.types.values().filter(|t| !t.properties.contains_key("decided")) {
        let kp = t.key_property();
        for inst in &t.instances {
            let Some(v) = inst.get("decided") else { continue };
            let key = kp.as_ref().and_then(|k| inst.get(k)).or_else(|| inst.get("id")).or_else(|| inst.get("name")).map(crate::ontology::yaml_words).unwrap_or_else(|| "?".into());
            let row = format!("{}:{}", t.name, key);
            for (i, d) in crate::decisions::row_decisions(v).iter().enumerate() {
                let Some(date) = d.review_by.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { continue };
                let which = d.id.clone().filter(|id| !id.trim().is_empty()).unwrap_or_else(|| (i + 1).to_string());
                out.push(Due { kind: "decision", name: format!("{} of row {}", which, row), on: Some(("row", row.clone())), top: ("entity", t.name.clone()), file: t.file.clone(), subject: Some(("entity", t.name.clone())), date: date.to_string() });
            }
        }
    }
    out
}

/// The review dates before today, in file order.
pub fn past(ont: &Ontology) -> Vec<Due> {
    let today = today();
    all(ont).into_iter().filter(|d| d.is_past(today)).collect()
}

/// The past ones that belong to a definition in `tops` (`summary(area=…)`'s scope).
pub fn within(past: &[Due], tops: &HashSet<(&'static str, String)>) -> Vec<Due> {
    past.iter().filter(|d| tops.contains(&d.top)).cloned().collect()
}

/// The past ones on one definition, or on its fields, links and decisions: what `summary` marks
/// on its line and what `check` notes.
pub fn of<'p>(past: &'p [Due], kind: &str, name: &str) -> Vec<&'p Due> {
    past.iter().filter(|d| d.top.0 == kind && d.top.1 == name).collect()
}

/// W166: each review date before today, and each that is not a date, with the fix.
pub fn w166(ont: &Ontology) -> Vec<Diag> {
    let today = today();
    let mut out = Vec::new();
    for d in all(ont) {
        let message = match d.day() {
            None => format!("`review_by: {}` on {} is not a date like 2026-06-30, so it is never past. Write a date.", d.date, d.words()),
            Some(day) if day < today => format!("{} is past its review date ({}). Look at it again, then set a new review_by.", d.words(), d.date),
            Some(_) => continue,
        };
        out.push(Diag { level: Level::Warning, code: "W166", message, file: d.file.clone(), subject: d.subject.clone().map(|(kind, name)| Subject { kind, name }), pair: None });
    }
    out
}

/// The summary's line: "Past review (2): day rate (since 30 Jun), Acme.payment_terms (since 1
/// Nov). Say "past review" when you use one of them." Each name once (its earliest date), at most
/// `cap` named, then "and N more". `None` when nothing is past.
pub fn line(past: &[Due], cap: usize) -> Option<String> {
    let mut named: Vec<(String, NaiveDate)> = Vec::new();
    for d in past {
        let Some(day) = d.day() else { continue };
        match named.iter_mut().find(|(n, _)| n == d.short()) {
            Some((_, was)) if day < *was => *was = day,
            Some(_) => {}
            None => named.push((d.short().to_string(), day)),
        }
    }
    if named.is_empty() {
        return None;
    }
    let n = named.len();
    let mut shown: Vec<String> = named.iter().take(cap.max(1)).map(|(name, day)| format!("{} (since {})", name, day.format("%-d %b"))).collect();
    if n > shown.len() {
        shown.push(format!("and {} more", n - shown.len()));
    }
    Some(format!("Past review ({}): {}. Say \"past review\" when you use {}.", n, shown.join(", "), if n == 1 { "it" } else { "one of them" }))
}

/// The sentence `describe` says beside the trust one: "Past its review date (2026-06-30): look at
/// it again." `None` when the date is not past.
pub fn sentence(date: &str) -> Option<String> {
    let day = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d").ok()?;
    (day < today()).then(|| format!("Past its review date ({}): look at it again.", date.trim()))
}

/// A check's notes: each definition the check read (the action, its inputs' entities, the rules it
/// ran) that is past its review date, or has a field, link or decision that is. The verdict and the
/// results are untouched.
pub fn check_notes(ont: &Ontology, action: &str, entities: &[String], rules: &[String]) -> Vec<String> {
    if !is_on(ont) {
        return Vec::new();
    }
    let past = past(ont);
    if past.is_empty() {
        return Vec::new();
    }
    let mut tops: Vec<(&str, &str)> = vec![("action", action)];
    tops.extend(entities.iter().map(|e| ("entity", e.as_str())));
    tops.extend(rules.iter().map(|r| ("guardrail", r.as_str())));
    let mut out: Vec<String> = Vec::new();
    for (kind, name) in tops {
        for d in of(&past, kind, name) {
            let note = format!("{} is past its review date ({}).", d.words(), d.date.trim());
            if !out.contains(&note) {
                out.push(note);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn due(kind: &'static str, name: &str, on: Option<(&'static str, &str)>, date: &str) -> Due {
        Due { kind, name: name.into(), on: on.map(|(k, n)| (k, n.to_string())), top: ("word", "x".into()), file: "glossary.yaml".into(), subject: None, date: date.into() }
    }

    #[test]
    fn the_line_names_each_once_and_caps() {
        let past = vec![due("word", "day rate", None, "2026-06-30"), due("decision", "1 of word day rate", Some(("word", "day rate")), "2026-05-01"), due("field", "Acme.payment_terms", None, "2026-11-01")];
        assert_eq!(line(&past, 5).unwrap(), "Past review (2): day rate (since 1 May), Acme.payment_terms (since 1 Nov). Say \"past review\" when you use one of them.");
        assert_eq!(line(&past, 1).unwrap(), "Past review (2): day rate (since 1 May), and 1 more. Say \"past review\" when you use one of them.");
        assert_eq!(line(&past[2..], 5).unwrap(), "Past review (1): Acme.payment_terms (since 1 Nov). Say \"past review\" when you use it.");
        assert!(line(&[], 5).is_none());
        // not a date: never past, never named
        assert!(line(&[due("word", "fee", None, "next june")], 5).is_none());
    }

    #[test]
    fn words_name_the_item_and_a_decision_by_what_it_is_on() {
        assert_eq!(due("word", "day rate", None, "2026-06-30").words(), "word \"day rate\"");
        assert_eq!(due("decision", "D-2 of metric revenue", Some(("metric", "revenue")), "2026-06-30").words(), "decision D-2 on metric \"revenue\"");
        let d = due("word", "day rate", None, "2026-06-30");
        assert!(d.is_past(NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()) && !d.is_past(NaiveDate::from_ymd_opt(2026, 6, 30).unwrap()));
    }
}
