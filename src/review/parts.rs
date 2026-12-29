//! What a save sent again leaves out (0.4.38 reviews): every definition taken apart into its parts, by name (a field, a
//! row by its key, a decision, a link, a table, a description), so a correction that takes a save's whole place is
//! compared with all the first one held, and not with the names of its definitions only.

use super::*;
use std::collections::{BTreeMap, HashSet};

/// The parts of a space, each by the words that name it to a person: `CallNote row globex-2`, `Approval.by_whom`.
/// Beside each what it holds, and the definition it is a part of (its own first part, which holds nothing).
#[derive(Default)]
struct Parts {
    held: BTreeMap<(String, String), String>,
}

/// Keys that say nothing of what a definition holds: where it is kept, and what is taken apart on its own.
const NOT_A_PART: [&str; 8] = ["file", "decided", "properties", "relationships", "instances", "name", "iri", "entity"];

impl Parts {
    fn put(&mut self, of: &str, part: String, holds: String) {
        self.held.insert((of.to_string(), part), holds);
    }

    /// The keys of one definition that hold something, each a part: `Approval's owner`, `Approval's source › table`.
    fn keys(&mut self, of: &str, called: &str, v: &Json) {
        for (k, v) in v.as_object().into_iter().flatten().filter(|(k, _)| !NOT_A_PART.contains(&k.as_str())) {
            let name = |k: &str| if k == "description" { format!("{}'s description", called) } else { format!("{}'s {}", called, k.replace('_', " ")) };
            match v {
                Json::Object(o) if !o.is_empty() => {
                    for (k2, v2) in o.iter().filter(|(k2, v2)| *k2 != "decided" && holds(v2)) {
                        // the table an entity's rows are in goes by its own word
                        let words = if (k.as_str(), k2.as_str()) == ("source", "table") { format!("{}'s table", called) } else { format!("{} › {}", name(k), k2.replace('_', " ")) };
                        self.put(of, words, v2.to_string());
                    }
                }
                v if holds(v) => self.put(of, name(k), v.to_string()),
                _ => {}
            }
        }
    }

    fn whole<T: serde::Serialize>(&mut self, name: &str, d: &T) {
        self.put(name, String::new(), String::new());
        self.keys(name, name, &serde_json::to_value(d).unwrap_or(Json::Null));
    }

    fn of(ont: &Ontology) -> Parts {
        let mut p = Parts::default();
        for t in ont.types.values() {
            p.whole(&t.name, t);
            for (f, spec) in t.own_properties() {
                let called = format!("{}.{}", t.name, f);
                p.put(&t.name, called.clone(), "a field".into());
                // a field of plain text is what a field is when nothing is said
                let mut v = serde_json::to_value(spec.normalize()).unwrap_or(Json::Null);
                if let Some(o) = v.as_object_mut().filter(|o| o.get("type").is_some_and(|t| t == "string")) {
                    o.remove("type");
                }
                p.keys(&t.name, &called, &v);
            }
            let key = t.key_property();
            for row in &t.instances {
                let word = |f: &str| row.iter().find(|(k, _)| k.eq_ignore_ascii_case(f)).map(|(_, v)| crate::ontology::yaml_words(v));
                let id = key.as_deref().and_then(word).or_else(|| word("id")).or_else(|| word("name")).unwrap_or_else(|| row.values().take(2).map(crate::ontology::yaml_words).collect::<Vec<_>>().join(" "));
                let called = format!("{} row {}", t.name, id);
                p.put(&t.name, called.clone(), "a row".into());
                for (f, v) in row.iter().filter(|(f, _)| f.as_str() != "decided" && !key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(f))) {
                    let v = serde_json::to_value(v).unwrap_or(Json::Null);
                    if holds(&v) {
                        p.put(&t.name, format!("{}'s {}", called, f), v.to_string());
                    }
                }
            }
        }
        for r in &ont.relationships {
            p.put(&r.from, r.qualified(), "a link".into());
            p.keys(&r.from, &r.qualified(), &serde_json::to_value(r).unwrap_or(Json::Null));
        }
        ont.constraints.iter().for_each(|(n, d)| p.whole(n, d));
        ont.actions.iter().for_each(|(n, d)| p.whole(n, d));
        ont.sources.iter().for_each(|(n, d)| p.whole(n, d));
        ont.metrics.iter().for_each(|(n, d)| p.whole(n, d));
        ont.functions.iter().for_each(|(n, d)| p.whole(n, d));
        ont.questions.iter().for_each(|(n, d)| p.whole(n, d));
        ont.field_sets.iter().for_each(|(n, d)| p.whole(n, d));
        ont.glossary.iter().for_each(|g| p.whole(&g.term, g));
        for d in &ont.manifest.domains {
            p.whole(&d.name, d);
        }
        p.keys("", "the space", &serde_json::to_value(&ont.manifest).unwrap_or(Json::Null));
        for d in crate::decisions::all(ont) {
            let said: String = d.statement.split_whitespace().collect::<Vec<_>>().join(" ");
            let said = if said.chars().count() > 80 { format!("{}…", said.chars().take(79).collect::<String>().trim_end()) } else { said };
            p.put(d.name.split(['.', ':', '[']).next().unwrap_or(&d.name).trim(), format!("\"{}\" on {}", said, d.name), "a decision".into());
        }
        p
    }

    /// Whether the definition itself is there.
    fn has(&self, of: &str) -> bool {
        self.held.contains_key(&(of.to_string(), String::new()))
    }
}

/// Whether a value says something: not empty, not `false`, which is what a key left out reads as.
fn holds(v: &Json) -> bool {
    match v {
        Json::Null | Json::Bool(false) => false,
        Json::String(s) => !s.trim().is_empty(),
        Json::Array(l) => !l.is_empty(),
        Json::Object(o) => !o.is_empty(),
        _ => true,
    }
}

/// What a save put there and `after` doesn't hold any more: `was` is the space without the save, `now` with it. A part it
/// wrote another way is corrected, never left out; one it had taken out, and which is there again, is named too. A
/// definition that is gone whole goes by its own name.
pub(crate) fn left_out(was: &Ontology, now: &Ontology, after: &Ontology) -> Vec<String> {
    let (was, now, after) = (Parts::of(was), Parts::of(now), Parts::of(after));
    let mut out: Vec<String> = Vec::new();
    let mut whole: HashSet<&String> = HashSet::new();
    for ((of, part), v) in &now.held {
        let k = (of.clone(), part.clone());
        let (before, then) = (was.held.get(&k), after.held.get(&k));
        if before == Some(v) || then.is_some() && then != before {
            continue;
        }
        if part.is_empty() {
            whole.insert(of);
            out.push(of.clone());
        } else if !whole.contains(of) {
            // a part of a part that is gone goes with it: `Approval.by_whom`, not its description too
            if !out.iter().any(|x| part.starts_with(&format!("{}'s ", x))) {
                out.push(part.clone());
            }
        }
    }
    for ((of, part), v) in &was.held {
        let k = (of.clone(), part.clone());
        if now.held.contains_key(&k) || after.held.get(&k) != Some(v) || (part.is_empty() && now.has(of)) {
            continue;
        }
        // taken out whole by the first save: said once, and never part by part
        if part.is_empty() {
            out.push(format!("taking {} out", of));
        } else if now.has(of) || of.is_empty() {
            out.push(format!("taking {} out", part));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(tag: &str, files: &[(&str, &str)]) -> Ontology {
        let dir = std::env::temp_dir().join(format!("lorefile-parts-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (f, t) in [("ontology.yaml", "name: acme\nformat: 5\n")].iter().chain(files) {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        let ont = crate::edit::compile_many(&dir, &Default::default()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        ont
    }

    const NOTE: &str = "entity: CallNote\ndescription: One call.\nproperties:\n  note_id: { type: string, key: true, description: Its number. }\n  words: { type: string, description: What was said. }\n";
    const ROWS: &str = "instances:\n  - { note_id: globex-1, words: They like it }\n  - { note_id: globex-2, words: They want a report }\n";
    const APPROVAL: &str = "entity: Approval\ndescription: One yes to one budget.\nowner: Priya\nproperties:\n  approval_id: { type: string, key: true, description: Its number. }\n  by_whom: { type: string, description: Who said yes. }\nrelationships:\n  about: { to: CallNote, cardinality: many_to_one, description: Where they said it. }\ndecided:\n  - { statement: An e-mail counts as a yes, by: Priya, at: 2026-12-29 }\nsource: { connection: crm, table: approvals }\n";
    const CRM: &str = "connection: crm\nkind: postgres\ndescription: Where approvals are.\n";

    /// What was there before the save, what it put there, and what came of the correction.
    fn left(after: &[(&str, &str)]) -> Vec<String> {
        let was = space("was", &[("types/call_note.yaml", NOTE)]);
        let with = format!("{}{}", NOTE, ROWS);
        let now = space("now", &[("types/call_note.yaml", &with), ("types/approval.yaml", APPROVAL), ("sources/crm.yaml", CRM)]);
        left_out(&was, &now, &space("after", after))
    }

    /// The engineering review's two inputs: every row, field, decision, link, owner and table is named, and a definition
    /// that is gone whole by its own name only.
    #[test]
    fn a_part_left_out_is_named_and_one_said_another_way_is_not() {
        let with = format!("{}{}", NOTE, ROWS);
        let all: &[(&str, &str)] = &[("types/call_note.yaml", &with), ("types/approval.yaml", APPROVAL), ("sources/crm.yaml", CRM)];
        assert_eq!(left(all), Vec::<String>::new());
        // said better: a correction, not something left out
        let better = [with.replace("They want a report", "They want a weekly report"), APPROVAL.replace("One yes to one budget.", "One yes.").replace("table: approvals", "table: crm.approvals")];
        assert_eq!(left(&[("types/call_note.yaml", &better[0]), ("types/approval.yaml", &better[1]), ("sources/crm.yaml", CRM)]), Vec::<String>::new());
        let one_row = with.replace("  - { note_id: globex-2, words: They want a report }\n", "");
        let bare = "entity: Approval\ndescription: One yes to one budget.\nproperties:\n  approval_id: { type: string, key: true, description: Its number. }\n";
        let l = left(&[("types/call_note.yaml", &one_row), ("types/approval.yaml", bare), ("sources/crm.yaml", CRM)]);
        for part in ["CallNote row globex-2", "Approval.by_whom", "Approval's table", "Approval's owner"] {
            assert!(l.iter().any(|x| x == part), "{} is not named: {:?}", part, l);
        }
        assert!(l.iter().any(|x| x.contains("An e-mail counts as a yes")) && l.iter().any(|x| x.contains("about")), "{:?}", l);
        assert!(!l.iter().any(|x| x.contains("globex-1") || x.contains("by_whom's") || x == "Approval" || x == "crm"), "{:?}", l);
        // gone whole
        assert_eq!(left(&[("types/call_note.yaml", &with), ("sources/crm.yaml", CRM)]), ["Approval"]);
        assert_eq!(left(&[("types/call_note.yaml", NOTE)]), ["Approval", "CallNote row globex-1", "CallNote row globex-2", "crm"]);
    }

    /// What the first save took out, and the correction doesn't, is said too.
    #[test]
    fn something_taken_out_and_there_again_is_named() {
        let was = space("out-was", &[("types/call_note.yaml", NOTE), ("types/approval.yaml", APPROVAL), ("sources/crm.yaml", CRM)]);
        let now = space("out-now", &[("types/call_note.yaml", NOTE), ("sources/crm.yaml", CRM)]);
        assert_eq!(left_out(&was, &now, &was), ["taking Approval out"]);
        assert_eq!(left_out(&was, &now, &now), Vec::<String>::new());
    }
}
