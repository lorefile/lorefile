//! Needs you and the seven Build counts, worked out in one place (specs/2026-12-15-chat-cards.md, Part 3):
//! the page's sidebar, its Needs you pill and screen, and MCP's `needs_you` and `summary` read the same
//! numbers, so a card and the page never disagree.

use crate::ontology::Ontology;
use serde_json::{json, Value as Json};

/// "1 entity", "3 entities".
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// The Build steps of the page's contents, in its order: each with its number, how many things it has to
/// fix (`todo`) and its words, as the sidebar says them.
pub fn build(ont: &Ontology) -> Vec<Json> {
    let f = crate::page::facts(ont);
    let n = |k: &str| f[k].as_u64().unwrap_or(0) as usize;
    let (types, sources, links, metrics, functions, words, rules, actions) = (ont.types.len(), ont.sources.len(), ont.relationships.len(), ont.metrics.len(), ont.functions.len(), ont.glossary.len(), ont.constraints.len(), ont.actions.len());
    let (unbound, gap, no_sentence, no_owner, words_bare, unsigned) = (n("unbound"), n("gap_types"), n("links_without_sentence"), n("metrics_without_owner"), n("words_without_description"), n("guardrails_without_owner"));
    let step = |i: usize, step: &str, todo: usize, words: String| json!({ "step": step, "n": i, "todo": todo, "words": words });
    vec![
        step(1, "Sources", unbound, if sources == 0 { "none yet".into() } else if unbound > 0 { format!("{} without data", plural(unbound, "entity", "entities")) } else if types > 0 { "every entity has data".into() } else { "no entities yet".into() }),
        step(2, "Entities", if types == 0 { 1 } else { gap }, if types == 0 { "none yet: start here".into() } else if gap > 0 { format!("{} need plain words", plural(gap, "entity", "entities")) } else { "every field described".into() }),
        step(3, "Links", no_sentence, if links == 0 { "none yet".into() } else if no_sentence > 0 { format!("{} without a sentence", plural(no_sentence, "link", "links")) } else { "every link explained".into() }),
        step(4, "Logic", no_owner, if no_owner > 0 { format!("{} with no owner", plural(no_owner, "metric", "metrics")) } else { format!("{} · {}", plural(metrics, "metric", "metrics"), plural(functions, "function", "functions")) }),
        step(5, "Words", words_bare, if words == 0 { "none yet".into() } else if words_bare > 0 { format!("{} without a description", plural(words_bare, "word", "words")) } else { "every one described".into() }),
        step(6, "Guardrails", unsigned, if rules == 0 { "none yet".into() } else if unsigned > 0 { format!("{} with no sign-off", plural(unsigned, "guardrail", "guardrails")) } else { "every one signed off".into() }),
        step(7, "Actions", 0, if actions == 0 { "none yet".into() } else { format!("{} agents may do", plural(actions, "thing", "things")) }),
        people_step(ont),
    ]
}

/// Step 8, People (0.4.21): it fills itself from steps 1 to 7, so it reads last. Its count is what only a person can
/// settle: "Same person?" pairs, things owned by someone marked as left, and owner spellings W119 flags.
fn people_step(ont: &Ontology) -> Json {
    let d = ont.people_seen();
    let left: usize = d.people.iter().filter(|p| p.left.is_some()).map(|p| p.owns_count()).sum();
    let todo = d.same_person.len() + left + crate::people::other_spellings(ont).len();
    let words = if d.people.is_empty() { "nobody named yet".to_string() } else if todo > 0 { format!("{} to look at", todo) } else { "everyone named once".to_string() };
    json!({ "step": "People", "n": 8, "todo": todo, "words": words })
}

/// What the page adds that only it knows (a person's own branch, the reviews asked of them, a draft that
/// came back), worked out by its caller.
#[derive(Default)]
pub struct Around {
    /// Suggestions waiting, as this caller counts them (the page leaves out a person's own under a
    /// required review), with a few to name: (summary, who, at).
    pub waiting: usize,
    pub waiting_rows: Vec<Json>,
    /// Other people's branches that asked this person for a review: (whose, how many saves, at).
    pub asked: Vec<Json>,
    /// This person's branch: its saves not published, and a few to name.
    pub branch: Option<(usize, Vec<Json>)>,
    /// Their branch came back with a "Not now": who said it and why.
    pub back: Option<Json>,
    /// Answers flagged as wrong, still open (0.4.22, `flags::needs_rows`): the viewer's own first.
    pub flags: Vec<Json>,
    /// Definitions no AI has read in 30 days (0.4.23, `usage::unread`): `{items, reads, rows}`, where a server counts.
    pub unread: Option<Json>,
}

/// Needs you, as the page's pill and screen count it (`loadNeeds`, 11 kinds, plus My branch): `total`, then
/// each group in the page's order, `{kind, words, total, rows}`. Open questions and waiting suggestions carry
/// up to `rows` rows; the other kinds are counts, in the page's words.
pub fn of(ont: &Ontology, diags: &[crate::validate::Diag], around: &Around, rows: usize) -> Json {
    let diag = |c: &str| diags.iter().filter(|d| d.code == c).count();
    let f = crate::page::facts(ont);
    let n = |k: &str| f[k].as_u64().unwrap_or(0) as usize;
    let settle = crate::decisions::to_settle(ont);
    // a known question an AI saved counts here too (preview `known-questions@1`); a lapsed check counts below, once per cause
    let in_use = ont.graded.list().into_iter().filter(|j| j["grade"] == "proposed" || j.get("changed_since").is_some()).count() + crate::questions::in_use(ont);
    // a large space's page counts these a page at a time (`/api/list`): not worked out on every summary here
    let unreached = if ont.is_large() { 0 } else { ont.coverage(crate::reach::Coverage::Unreached).len() };
    let mut groups: Vec<Json> = Vec::new();
    let mut add = |kind: &str, words: &str, total: usize, rows: Vec<Json>| {
        if total > 0 {
            groups.push(json!({ "kind": kind, "words": words, "total": total, "rows": rows }));
        }
    };
    // My branch first: the person's own branch counts once, however many saves it holds
    if let Some((saves, r)) = &around.branch {
        if *saves > 0 {
            add("branch", "Your branch", 1, r.iter().take(rows).cloned().collect());
        }
    }
    if let Some(b) = &around.back {
        add("back", "Your branch came back", 1, vec![b.clone()]);
    }
    // a person said an AI's answer built on these was wrong (0.4.22): after the branch, before the open questions
    add("flags", "Answers flagged as wrong", around.flags.len(), around.flags.iter().take(rows).cloned().collect());
    add("move", "Move to the current format", usize::from(ont.older_format.is_some()), vec![]);
    add("seen", "checks that answer differently since you last looked", diag("W156"), vec![]);
    // an AI's rules saved as questions (W184, 0.4.21) are grouped apart and counted once, never hidden: the check reads
    // words, and a real question that starts "Keep" must stay where a person sees it
    let (rules, questions): (Vec<&crate::decisions::Row>, Vec<&crate::decisions::Row>) = settle.iter().partition(|d| crate::decisions::is_rule_like(d));
    let row = |d: &crate::decisions::Row| {
        let mut j = json!({ "question": d.statement, "on": on_words(d), "by": d.by, "at": d.at });
        if let Some(t) = crate::decisions::op_target(d) {
            j["target"] = t;
        }
        j
    };
    let q: Vec<Json> = questions.iter().take(rows).map(|d| row(d)).collect();
    add("open_questions", "Open questions", questions.len(), q);
    add("not_questions", NOT_QUESTIONS, usize::from(!rules.is_empty()), rules.iter().take(rows).map(|d| row(d)).collect());
    add("asked_of_you", "Asked of you", around.asked.len(), around.asked.iter().take(rows).cloned().collect());
    add("suggestions", "Waiting for review", around.waiting, around.waiting_rows.iter().take(rows).cloned().collect());
    add("in_use", "in use, not reviewed", in_use, vec![]);
    add("metrics_no_owner", "metric with no owner", n("metrics_without_owner"), vec![]);
    add("guardrails_no_sign_off", "guardrail with no sign-off", n("guardrails_without_owner"), vec![]);
    add("rules_unreached", "rule no action checks", unreached, vec![]);
    add("two_meanings", "word with two meanings", diag("W117"), vec![]);
    add("no_column", "field no column feeds", diag("W133"), vec![]);
    // known questions (preview `known-questions@1`): a check that lapsed (one row per cause), and one past its date
    let (recheck, past) = crate::questions::needs(ont);
    // one row per cause, counted once each: a change to a busy entity ends many checks at once (decision 5)
    add("question_recheck", "known question needs a re-check", recheck.len(), recheck.into_iter().take(rows).collect());
    add("question_past", "known question past its re-check date", past.len(), past.into_iter().take(rows).collect());
    // what AIs read (0.4.23): one question for the whole group, counted once however many it lists (decision 7)
    if let Some(u) = &around.unread {
        add("unread", UNREAD, 1, u["rows"].as_array().map(|r| r.iter().take(rows).cloned().collect()).unwrap_or_default());
    }
    // the person's branch is counted once, and said with how many saves it holds
    if let (Some((saves, _)), Some(g)) = (&around.branch, groups.iter_mut().find(|g| g["kind"] == "branch")) {
        g["saves"] = json!(saves);
    }
    // the definitions no AI read count once too, and say how many they are
    if let (Some(u), Some(g)) = (&around.unread, groups.iter_mut().find(|g| g["kind"] == "unread")) {
        g["items"] = u["items"].clone();
        g["reads"] = u["reads"].clone();
    }
    // the rules saved as questions count once too, and say how many they are
    if let Some(g) = groups.iter_mut().find(|g| g["kind"] == "not_questions") {
        g["items"] = json!(rules.len());
        g["fix"] = json!("Fix the W184 warnings in this space.");
    }
    let total: usize = groups.iter().map(|g| g["total"].as_u64().unwrap_or(0) as usize).sum();
    json!({ "total": total, "groups": groups })
}

/// The words of the group of definitions no AI has read (0.4.23).
pub const UNREAD: &str = "definitions no AI has read in 30 days · still needed?";

/// The words of the group that holds an AI's rules saved as questions (W184).
pub const NOT_QUESTIONS: &str = "Saved as questions, but they read as rules";

/// The sentence `summary` adds after its glance when an AI saved rules as questions (W184, 0.4.21): how many, and
/// that they are fixed when the user asks. `None` when there are none.
pub fn rules_line(needs: &Json) -> Option<String> {
    let n = needs["groups"].as_array()?.iter().find(|g| g["kind"] == "not_questions")?["items"].as_u64()? as usize;
    (n > 0).then(|| format!("{} read{} as rules, not questions (W184): fix them when the user asks. `list(kind=\"decision\", status=\"open\")` marks each \"(reads as a rule, W184)\": put a rule in the description of what it is about and take the entry out; only if a person chose it, `set_decision_status` with their name.", plural(n, "open entry", "open entries"), if n == 1 { "s" } else { "" }))
}

/// What an open question is on, in words: "Partner globex", "the field status of Partner".
fn on_words(d: &crate::decisions::Row) -> String {
    let n = d.name.as_str();
    match d.on {
        "row" => {
            let (e, k) = n.split_once(':').unwrap_or((n, ""));
            format!("{} {}", e, k)
        }
        "field" => n.replacen('.', " · ", 1),
        _ => n.to_string(),
    }
}

/// The groups' words for a line: "5 open questions, 2 suggestions waiting, 2 more".
pub fn words(j: &Json) -> String {
    let groups = j["groups"].as_array().cloned().unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    let mut more = 0;
    for g in &groups {
        let t = g["total"].as_u64().unwrap_or(0) as usize;
        match g["kind"].as_str().unwrap_or("") {
            "open_questions" => parts.push(plural(t, "open question", "open questions")),
            "suggestions" => parts.push(format!("{} waiting", plural(t, "suggestion", "suggestions"))),
            "branch" => parts.push("your branch".into()),
            "flags" => parts.push(format!("{} flagged", plural(t, "answer", "answers"))),
            "unread" => parts.push(format!("{} no AI read in 30 days", plural(g["items"].as_u64().unwrap_or(0) as usize, "definition", "definitions"))),
            _ => more += t,
        }
    }
    if more > 0 {
        parts.push(format!("{} more", more));
    }
    parts.join(", ")
}

/// The one line `summary` gains near its top (chat cards, Part 3), so the AI has the numbers the health card
/// draws: "At a glance: 24 entities, 31 links, 12 guardrails, 6 actions, 3 sources. Build: 3 entities without
/// data (Sources), 5 entities need plain words (Entities); Links, Logic, Words, Guardrails and Actions done.
/// Needs you: 9 (5 open questions, 2 suggestions waiting, 2 more)."
pub fn glance(ont: &Ontology, needs: &Json) -> String {
    let counts = format!(
        "{}, {}, {}, {}, {}",
        plural(ont.types.len(), "entity", "entities"),
        plural(ont.relationships.len(), "link", "links"),
        plural(ont.constraints.len(), "guardrail", "guardrails"),
        plural(ont.actions.len(), "action", "actions"),
        plural(ont.sources.len(), "source", "sources")
    );
    let steps = build(ont);
    let todo: Vec<String> = steps.iter().filter(|s| s["todo"].as_u64().unwrap_or(0) > 0).map(|s| format!("{} ({})", s["words"].as_str().unwrap_or(""), s["step"].as_str().unwrap_or(""))).collect();
    let done: Vec<&str> = steps.iter().filter(|s| s["todo"].as_u64().unwrap_or(0) == 0).filter_map(|s| s["step"].as_str()).collect();
    let done_words = match done.len() {
        0 => String::new(),
        1 => format!("{} done", done[0]),
        k => format!("{} and {} done", done[..k - 1].join(", "), done[k - 1]),
    };
    let build_words = match (todo.is_empty(), done_words.is_empty()) {
        (true, _) => "every step done".to_string(),
        (false, true) => todo.join(", "),
        (false, false) => format!("{}; {}", todo.join(", "), done_words),
    };
    let total = needs["total"].as_u64().unwrap_or(0);
    let needs_words = if total == 0 { "nothing".to_string() } else { format!("{} ({})", total, words(needs)) };
    format!("At a glance: {}. Build: {}. Needs you: {}.", counts, build_words, needs_words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> Ontology {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce");
        crate::edit::compile_many(&dir, &Default::default()).unwrap()
    }

    #[test]
    fn the_build_counts_are_eight_steps_in_the_pages_order() {
        let b = build(&shop());
        let names: Vec<&str> = b.iter().map(|s| s["step"].as_str().unwrap()).collect();
        assert_eq!(names, ["Sources", "Entities", "Links", "Logic", "Words", "Guardrails", "Actions", "People"]);
        assert!(b.iter().all(|s| s["words"].as_str().is_some_and(|w| !w.is_empty())));
        assert_eq!(b.iter().map(|s| s["n"].as_u64().unwrap()).collect::<Vec<_>>(), (1..=8).collect::<Vec<_>>());
    }

    /// People's count (0.4.21): one "Same person?" pair and one owner who left, each one thing to look at.
    #[test]
    fn people_counts_what_only_a_person_can_settle() {
        let dir = std::env::temp_dir().join(format!("lorefile-needs-people-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::create_dir_all(dir.join("logic")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: harbor\nformat: 5\n").unwrap();
        std::fs::write(dir.join("types/client.yaml"), "entity: Client\ndescription: A client.\nowner: Sam Lee\nproperties:\n  id: { type: string, key: true, description: Its id. }\n").unwrap();
        std::fs::write(dir.join("types/brand.yaml"), "entity: Brand\ndescription: A brand.\nowner: Sam\nproperties:\n  id: { type: string, key: true, description: Its id. }\n").unwrap();
        std::fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: An order.\nowner: Dana Reyes\nproperties:\n  id: { type: string, key: true, description: Its id. }\n").unwrap();
        std::fs::write(dir.join("people.yaml"), "people:\n  - name: Dana Reyes\n    left: 2026-11-27\n").unwrap();
        let ont = crate::edit::compile_many(&dir, &Default::default()).unwrap();
        let people = build(&ont).pop().unwrap();
        assert_eq!((people["step"].as_str(), people["n"].as_u64(), people["todo"].as_u64(), people["words"].as_str()), (Some("People"), Some(8), Some(2), Some("2 to look at")), "{}", people);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rules_saved_as_questions_are_grouped_apart_and_counted_once() {
        // 0.4.21: 14 questions and 36 rules give 15, not 50
        let dir = std::env::temp_dir().join(format!("lorefile-needs-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        let mut text = String::from("entity: Brand\nproperties:\n  brand_id: { type: string, key: true }\ndecided:\n");
        for i in 0..14 {
            text.push_str(&format!("  - {{ by: Priya Shah, at: 2026-12-12, statement: Which table holds spend number {}?, status: open }}\n", i));
        }
        for i in 0..36 {
            text.push_str(&format!("  - {{ by: Acme, at: 2026-12-14, statement: Record the counterproposal number {} without inferring acceptance., status: open }}\n", i));
        }
        std::fs::write(dir.join("types/brand.yaml"), text).unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let needs = of(&ont, &[], &Around::default(), 5);
        assert_eq!(needs["total"], 15, "{}", needs);
        let g = |k: &str| needs["groups"].as_array().unwrap().iter().find(|g| g["kind"] == k).cloned().unwrap();
        assert_eq!(g("open_questions")["total"], 14);
        assert_eq!(g("not_questions")["total"], 1);
        assert_eq!(g("not_questions")["items"], 36);
        assert_eq!(g("not_questions")["rows"].as_array().unwrap().len(), 5);
        assert_eq!(g("not_questions")["rows"][0]["target"]["kind"], "entity", "{}", g("not_questions"));
        assert_eq!(g("not_questions")["rows"][0]["target"]["statement"], "Record the counterproposal number 0 without inferring acceptance.");
        assert_eq!(words(&needs), "14 open questions, 1 more");
        let line = rules_line(&needs).unwrap();
        assert!(line.starts_with("36 open entries read as rules, not questions (W184)"), "{}", line);
        // nothing an agent could read is gone: all 50 are still open
        assert_eq!(crate::decisions::select(&ont, &crate::decisions::Filter { status: Some("open".into()), ..Default::default() }).len(), 50);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.4.22: an answer flagged as wrong is a group of its own, after the branch and before the open questions.
    #[test]
    fn answers_flagged_as_wrong_come_before_the_open_questions() {
        let ont = shop();
        let flag = json!({ "summary": "“It said daily.” · on Order", "who": "Priya Shah", "at": "2026-12-16T10:04:00Z", "id": "f-20261216-1" });
        let needs = of(&ont, &[], &Around { flags: vec![flag.clone(), flag], branch: Some((1, vec![])), ..Default::default() }, 5);
        let kinds: Vec<&str> = needs["groups"].as_array().unwrap().iter().map(|g| g["kind"].as_str().unwrap()).collect();
        assert_eq!(&kinds[..2], ["branch", "flags"], "{:?}", kinds);
        let g = &needs["groups"][1];
        assert_eq!((g["total"].as_u64(), g["words"].as_str(), g["rows"].as_array().map(|r| r.len())), (Some(2), Some("Answers flagged as wrong"), Some(2)));
        assert!(words(&needs).starts_with("your branch, 2 answers flagged"), "{}", words(&needs));
    }

    #[test]
    fn the_glance_line_says_every_number_the_card_draws() {
        let ont = shop();
        let diags = crate::validate::validate(&ont).diags;
        let needs = of(&ont, &diags, &Around { waiting: 2, ..Default::default() }, 5);
        let line = glance(&ont, &needs);
        assert!(line.starts_with("At a glance: "), "{}", line);
        assert!(line.contains(&format!("{} entities", ont.types.len())), "{}", line);
        assert!(line.contains(&format!("Needs you: {}", needs["total"])), "{}", line);
        assert!(line.contains("2 suggestions waiting"), "{}", line);
        let total: u64 = needs["groups"].as_array().unwrap().iter().map(|g| g["total"].as_u64().unwrap()).sum();
        assert_eq!(needs["total"].as_u64().unwrap(), total);
    }
}
