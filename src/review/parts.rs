//! What a save sent again leaves out (0.4.38 reviews): every definition taken apart into its parts, by name (a field, a
//! row by its key, a decision, a link, a table, a description), so a correction that takes a save's whole place is
//! compared with all the first one held, and not with the names of its definitions only.

use super::*;
use std::collections::{BTreeMap, HashSet};

/// The parts of a space, each by the words that name it to a person: `CallNote row globex-2`, `Approval.by_whom`.
/// Beside each what it holds, and the definition it is a part of, by its kind and name (`entity:Approval`; a word of the
/// same name is another definition), which has a first part of its own that holds nothing.
#[derive(Default)]
struct Parts {
    held: BTreeMap<(String, String), String>,
}

/// How many names one list in a sentence holds.
const LISTED: usize = 6;

/// Keys that say nothing of what a definition holds: where it is kept, and what is taken apart on its own.
const NOT_A_PART: [&str; 8] = ["file", "decided", "properties", "relationships", "instances", "name", "iri", "entity"];

impl Parts {
    /// Two parts that read the same (rows without a key, or with one key twice) are numbered, so none hides the other.
    fn put(&mut self, of: &str, part: String, holds: String) -> String {
        let mut called = part.clone();
        let mut n = 1;
        while self.held.contains_key(&(of.to_string(), called.clone())) {
            n += 1;
            called = format!("{} ({})", part, n);
        }
        self.held.insert((of.to_string(), called.clone()), holds);
        called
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
                v if holds(v) => drop(self.put(of, name(k), v.to_string())),
                _ => {}
            }
        }
    }

    fn whole<T: serde::Serialize>(&mut self, kind: &str, name: &str, d: &T) {
        let of = format!("{}:{}", kind, name);
        self.put(&of, String::new(), String::new());
        self.keys(&of, name, &serde_json::to_value(d).unwrap_or(Json::Null));
    }

    fn of(ont: &Ontology) -> Parts {
        let mut p = Parts::default();
        for t in ont.types.values() {
            p.whole("entity", &t.name, t);
            let of = format!("entity:{}", t.name);
            for (f, spec) in t.own_properties() {
                let called = format!("{}.{}", t.name, f);
                p.put(&of, called.clone(), "a field".into());
                // a field of plain text is what a field is when nothing is said
                let mut v = serde_json::to_value(spec.normalize()).unwrap_or(Json::Null);
                if let Some(o) = v.as_object_mut().filter(|o| o.get("type").is_some_and(|t| t == "string")) {
                    o.remove("type");
                }
                p.keys(&of, &called, &v);
            }
            let keys = t.key_properties();
            for row in &t.instances {
                let word = |f: &str| row.iter().find(|(k, _)| k.eq_ignore_ascii_case(f)).map(|(_, v)| crate::ontology::yaml_words(v));
                let id = if keys.is_empty() { word("id").or_else(|| word("name")).unwrap_or_else(|| row.values().take(2).map(crate::ontology::yaml_words).collect::<Vec<_>>().join(" ")) } else { keys.iter().map(|k| row.get(k.as_str()).map(crate::ontology::yaml_words).unwrap_or_default()).collect::<Vec<_>>().join(", ") };
                let called = p.put(&of, format!("{} row {}", t.name, id), "a row".into());
                for (f, v) in row.iter().filter(|(f, _)| f.as_str() != "decided" && !keys.iter().any(|k| k.eq_ignore_ascii_case(f))) {
                    let v = serde_json::to_value(v).unwrap_or(Json::Null);
                    if holds(&v) {
                        p.put(&of, format!("{}'s {}", called, f), v.to_string());
                    }
                }
            }
        }
        for r in &ont.relationships {
            let of = format!("entity:{}", r.from);
            p.put(&of, r.qualified(), "a link".into());
            p.keys(&of, &r.qualified(), &serde_json::to_value(r).unwrap_or(Json::Null));
        }
        ont.constraints.iter().for_each(|(n, d)| p.whole("guardrail", n, d));
        ont.actions.iter().for_each(|(n, d)| p.whole("action", n, d));
        ont.sources.iter().for_each(|(n, d)| p.whole("source", n, d));
        ont.metrics.iter().for_each(|(n, d)| p.whole("metric", n, d));
        ont.functions.iter().for_each(|(n, d)| p.whole("function", n, d));
        ont.questions.iter().for_each(|(n, d)| p.whole("question", n, d));
        ont.field_sets.iter().for_each(|(n, d)| p.whole("field set", n, d));
        ont.glossary.iter().for_each(|g| p.whole("word", &g.term, g));
        for d in &ont.manifest.domains {
            p.whole("area", &d.name, d);
        }
        p.keys("", "the space", &serde_json::to_value(&ont.manifest).unwrap_or(Json::Null));
        for d in crate::decisions::all(ont) {
            let said: String = d.statement.split_whitespace().collect::<Vec<_>>().join(" ");
            let said = if said.chars().count() > 80 { format!("{}…", said.chars().take(79).collect::<String>().trim_end()) } else { said };
            let kind = match d.on {
                "metric" | "variant" => "metric",
                "action" | "skip" => "action",
                "guardrail" | "word" | "function" | "source" => d.on,
                _ => "entity",
            };
            p.put(&format!("{}:{}", kind, d.name.split(['.', ':', '[']).next().unwrap_or(&d.name).trim()), format!("\"{}\" on {}", said, d.name), "a decision".into());
        }
        p
    }

    /// Whether the definition itself is there.
    fn has(&self, of: &str) -> bool {
        self.held.contains_key(&(of.to_string(), String::new()))
    }

    /// A part in words; a definition that shares its name with one of another kind says which it is ("the word Contact").
    fn words(&self, of: &str, part: &str) -> String {
        let Some((kind, name)) = of.split_once(':') else { return part.to_string() };
        let part = if part.is_empty() { name } else { part };
        let two = self.held.keys().any(|(o, p)| p.is_empty() && o != of && o.split_once(':').is_some_and(|(_, n)| n == name));
        if two { format!("the {} {}", kind, part) } else { part.to_string() }
    }
}

/// What a list held that it doesn't any more, when it got shorter (`lost`, of a field's values), in words.
fn went(was: &str, now: Option<&String>) -> Option<String> {
    let list = |t: &str| serde_json::from_str::<Vec<Json>>(t).ok();
    let (was, now) = (list(was)?, list(now?)?);
    let gone: Vec<String> = was.iter().filter(|x| !now.contains(x)).map(|x| ["value", "name", "id"].iter().find_map(|k| x.get(k)).unwrap_or(x)).map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect();
    (now.len() < was.len() && !gone.is_empty()).then(|| listed(&gone))
}

/// "a, b and 3 more".
fn listed(names: &[String]) -> String {
    let mut all: Vec<String> = names.iter().take(LISTED).cloned().collect();
    if names.len() > LISTED {
        all.push(format!("{} more", names.len() - LISTED));
    }
    crate::validate::and_words(&all.iter().map(String::as_str).collect::<Vec<_>>())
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
        let went = went(v, then);
        if before == Some(v) || then.is_some() && then != before && went.is_none() {
            continue;
        }
        let words = now.words(of, part);
        if part.is_empty() {
            whole.insert(of);
            out.push(words);
        } else if let Some(gone) = went {
            out.push(format!("{} ({})", words, gone));
        } else if !whole.contains(of) {
            // a part of a part that is gone goes with it: `Approval.by_whom`, not its description too
            if !out.iter().any(|x| words.starts_with(&format!("{}'s ", x))) {
                out.push(words);
            }
        }
    }
    for ((of, part), v) in &was.held {
        let k = (of.clone(), part.clone());
        if now.held.contains_key(&k) || after.held.get(&k) != Some(v) || (part.is_empty() && now.has(of)) {
            continue;
        }
        // taken out whole by the first save: said once, and never part by part
        if part.is_empty() || now.has(of) || of.is_empty() {
            out.push(format!("taking {} out", was.words(of, part)));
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

    /// A key of several fields names its row by all of them; two rows of one name, a word and an entity of one name, and
    /// a value of a list that got shorter are each told apart.
    #[test]
    fn nothing_is_hidden_by_another_of_the_same_name() {
        let spend = |rows: &str| format!("entity: DaySpend\ndescription: One day of one campaign.\nproperties:\n  day: {{ type: string, key: true, description: The day. }}\n  campaign: {{ type: string, key: true, description: Which one. }}\n  spend: {{ type: number, description: In euros. }}\ninstances:\n{}", rows);
        let row = |d: &str, c: &str| format!("  - {{ day: \"2026-12-0{}\", campaign: {}, spend: 5 }}\n", d, c);
        let (all, was) = ([row("1", "brand"), row("1", "shop"), row("2", "brand")], space("two-was", &[]));
        let now = space("two-now", &[("types/s.yaml", &spend(&all.concat()))]);
        for (i, gone) in ["2026-12-01, brand", "2026-12-01, shop", "2026-12-02, brand"].iter().enumerate() {
            let left: String = all.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, r)| r.as_str()).collect();
            assert_eq!(left_out(&was, &now, &space("two-after", &[("types/s.yaml", &spend(&left))])), [format!("DaySpend row {}", gone)]);
        }
        // no key: two rows that read the same are two
        let bare = |rows: &str| format!("entity: Idea\ndescription: One idea.\nproperties:\n  name: {{ type: string, description: Its name. }}\n  about: {{ type: string, description: What. }}\ninstances:\n{}", rows);
        let (one, two) = ("  - { name: Sale, about: Spring }\n", "  - { name: Sale, about: Autumn }\n");
        let now = space("same-now", &[("types/i.yaml", &bare(&format!("{}{}", one, two)))]);
        assert_eq!(left_out(&was, &now, &space("same-after", &[("types/i.yaml", &bare(one))])), ["Idea row Sale (2)"]);
        // a word called as an entity is
        let (contact, word) = ("entity: Contact\ndescription: One person.\nproperties:\n  contact_id: { type: string, key: true, description: Its number. }\n", "terms:\n  - term: Contact\n    means: Contact\n    description: Somebody we talk to.\n");
        let now = space("word-now", &[("types/c.yaml", contact), ("glossary.yaml", word)]);
        assert_eq!(left_out(&was, &now, &space("word-after", &[("types/c.yaml", contact)])), ["the word Contact"]);
        // a value of a list
        let deal = |v: &str| format!("entity: Deal\ndescription: One deal.\nproperties:\n  deal_id: {{ type: string, key: true, description: Its number. }}\n  stage: {{ type: enum, values: [{}], description: Where it is. }}\n", v);
        let now = space("list-now", &[("types/d.yaml", &deal("open, won, lost"))]);
        assert_eq!(left_out(&was, &now, &space("list-after", &[("types/d.yaml", &deal("open, won"))])), ["Deal.stage's values (lost)"]);
        assert_eq!(left_out(&was, &now, &space("list-other", &[("types/d.yaml", &deal("open, won, closed"))])), Vec::<String>::new(), "said another way");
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
