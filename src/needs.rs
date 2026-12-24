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
        step(1, "Sources", unbound, sources_words(ont, sources, types, unbound, n("shapes"))),
        step(2, "Entities", if types == 0 { 1 } else { gap }, if types == 0 { "none yet: start here".into() } else if gap > 0 { format!("{} need plain words", plural(gap, "entity", "entities")) } else { "every field described".into() }),
        step(3, "Links", no_sentence, if links == 0 { "none yet".into() } else if no_sentence > 0 { format!("{} without a sentence", plural(no_sentence, "link", "links")) } else { "every link explained".into() }),
        step(4, "Logic", no_owner, if no_owner > 0 { format!("{} with no owner", plural(no_owner, "metric", "metrics")) } else { format!("{} · {}", plural(metrics, "metric", "metrics"), plural(functions, "function", "functions")) }),
        step(5, "Words", words_bare, if words == 0 { "none yet".into() } else if words_bare > 0 { format!("{} without a description", plural(words_bare, "word", "words")) } else { "every one described".into() }),
        step(6, "Guardrails", unsigned, if rules == 0 { "none yet".into() } else if unsigned > 0 { format!("{} with no sign-off", plural(unsigned, "guardrail", "guardrails")) } else { "every one signed off".into() }),
        step(7, "Actions", 0, if actions == 0 { "none yet".into() } else { format!("{} agents may do", plural(actions, "thing", "things")) }),
        people_step(ont),
    ]
}

/// Step 1's words (0.4.34 and its review): "no sources yet · 9 entities without data", "every entity has data". A shape
/// whose kinds have the rows is named apart ("2 shapes: their kinds have the rows"). On a space others build on (a
/// shared base), an entity without data may be a shape whose kinds live in those spaces: said so, so nobody binds a
/// customer's table in the base.
fn sources_words(ont: &Ontology, sources: usize, types: usize, unbound: usize, shapes: usize) -> String {
    let without = || {
        let base = !crate::compose::built_on(&ont.named).is_empty();
        let n = plural(unbound, "entity", "entities");
        if base { format!("{} without data here: spaces built on this one bind their own kinds", n) } else { format!("{} without data", n) }
    };
    let words = match (sources, unbound) {
        (0, 0) => "no sources yet".to_string(),
        (0, _) => format!("no sources yet · {}", without()),
        (_, 0) if types > 0 => "every entity has data".to_string(),
        (_, 0) => "no entities yet".to_string(),
        _ => without(),
    };
    match shapes {
        0 => words,
        1 => format!("{} · 1 shape: its kinds have the rows", words),
        n => format!("{} · {} shapes: their kinds have the rows", words, n),
    }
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
    /// The suggestions waiting, as this caller may see them, for `for_person` to say whose each is (0.4.23).
    /// `of` counts them from `waiting`; nothing else reads this.
    pub pending: Vec<crate::proposals::Proposal>,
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
    // another MCP changed (0.4.37): judged against the newest tool list an AI sent (`.lorefile/tools.json`, here or in a
    // base), never in `validate`; and a tool any list says can change things that no action does a function to run,
    // until a person says so
    let (changed, unruled) = (crate::mcp_tools::changed(ont), crate::mcp_tools::unruled(ont));
    add("mcp_changed", crate::mcp_tools::CHANGED, changed.len(), changed.into_iter().take(rows).collect());
    add("mcp_no_rule", crate::mcp_tools::NO_RULE, unruled.len(), unruled.into_iter().take(rows).collect());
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

// ---------------------------------------------------------------------------
// Who a thing waits for (0.4.23, specs/2026-12-16-releases-and-email.md, Part B): answered here once, for the
// page's For you, MCP's `for_you`, the events' `for` and an app's mail alike.
// ---------------------------------------------------------------------------

use crate::ontology::Listed;
use crate::private::PrivateSet;

/// One person a definition waits for, and why, in that person's words ("you own it").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiter {
    /// As the space writes them: People's main name ("Sam Lee").
    pub name: String,
    pub why: String,
}

/// A name as one person: not a team, not somebody People marks as left. People's main name for it.
fn a_person(ont: &Ontology, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || crate::people::entry_in(ont, name).is_some_and(|p| p.left.is_some()) {
        return None;
    }
    let (main, team) = crate::people::person_of(ont, name);
    (!team).then_some(main)
}

/// The definition a kind and a name are about, as `Listed` reads them: a field, a row, a binding and a sample are
/// their entity's; a variant its metric's; a skip its action's. Each word the decisions (`on`), a review's changes
/// (`kind`) and the review dates use.
pub fn subject(kind: &str, name: &str) -> Option<(Listed, String)> {
    let before = |sep: &str| name.split(sep).next().unwrap_or(name).trim().to_string();
    Some(match kind {
        "entity" | "type" | "binding" | "sample" => (Listed::Entity, name.trim().to_string()),
        "field" => (Listed::Entity, before(".")),
        "row" => (Listed::Entity, before(":")),
        "link" | "relationship" => (Listed::Link, name.trim().to_string()),
        "metric" => (Listed::Metric, name.trim().to_string()),
        "variant" => (Listed::Metric, before(" [")),
        "guardrail" | "rule" | "constraint" => (Listed::Guardrail, name.trim().to_string()),
        "action" => (Listed::Action, name.trim().to_string()),
        "skip" => (Listed::Action, before(" skips ")),
        "function" => (Listed::Function, name.trim().to_string()),
        "source" => (Listed::Source, name.trim().to_string()),
        "word" | "term" => (Listed::Word, name.trim().to_string()),
        "area" => (Listed::Area, name.trim().to_string()),
        _ => return None,
    })
}

/// Whether `ont` has the definition.
fn has(ont: &Ontology, kind: Listed, name: &str) -> bool {
    match kind {
        Listed::Entity => ont.type_(name).is_some(),
        Listed::Link => !ont.relationship(name).is_empty(),
        Listed::Guardrail => ont.constraint(name).is_some(),
        Listed::Action => ont.action(name).is_some(),
        Listed::Metric => ont.metrics.contains_key(name),
        Listed::Function => ont.functions.contains_key(name),
        Listed::Source => ont.sources.contains_key(name),
        Listed::Word => ont.word_entry(name).is_some() || ont.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(name)),
        Listed::Area => ont.manifest.domains.iter().any(|d| d.name.eq_ignore_ascii_case(name.trim()) || d.areas.iter().any(|a| crate::ontology::area_path(&d.name, &a.name).eq_ignore_ascii_case(name.trim()))),
    }
}

/// The owner a definition names itself, as written: an entity's, a guardrail's, a metric's, a function's or a
/// source's; a link's is its entity's (it is written in its entity's file).
fn owner_of(ont: &Ontology, kind: Listed, name: &str) -> Option<String> {
    match kind {
        Listed::Link => ont.relationship(name).first().and_then(|r| owner_of(ont, Listed::Entity, &r.from)),
        Listed::Entity => ont.type_(name).and_then(|t| crate::flags::owner(ont, kind, &t.name)),
        _ => crate::flags::owner(ont, kind, name),
    }
}

/// Who a definition waits for (0.4.23): its owner when it names one, else its area's owner and its reviewer. Names
/// as the space writes them, each once. A team is nobody ("Growth team" owns it: it waits for nobody in
/// particular), and so is a person People marks as left; an owner who left hands it to the area.
pub fn waits_for(ont: &Ontology, kind: Listed, name: &str) -> Vec<Waiter> {
    if let Some(o) = owner_of(ont, kind, name) {
        let left = crate::people::entry_in(ont, &o).is_some_and(|p| p.left.is_some());
        if !left {
            return a_person(ont, &o).map(|n| vec![Waiter { name: n, why: "you own it".into() }]).unwrap_or_default();
        }
    }
    let mut out: Vec<Waiter> = Vec::new();
    for area in ont.areas_of(kind, name) {
        let s = crate::areas::stewards(ont, &area);
        for (st, why) in [(s.owner, "you own its area"), (s.reviewer, "you review its area")] {
            let Some(n) = st.and_then(|st| a_person(ont, &st.name)) else { continue };
            if !out.iter().any(|w| crate::people::fold(&w.name) == crate::people::fold(&n)) {
                out.push(Waiter { name: n, why: format!("{}, {}", why, area) });
            }
        }
    }
    out
}

/// The page's address for a definition, as a fragment (`#logic/weekly_impressions`).
pub fn page_of(kind: Listed, name: &str) -> String {
    let screen = match kind {
        Listed::Entity => "entities",
        Listed::Link => "links",
        Listed::Guardrail => "rules",
        Listed::Action => "actions",
        Listed::Metric => "logic",
        // the page opens a function at `#logic/fn:<name>` (0.4.23 review)
        Listed::Function => return format!("#logic/fn:{}", name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect::<String>()),
        Listed::Source => "sources",
        Listed::Word => "words",
        Listed::Area => return "#areas".into(),
    };
    let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect();
    format!("#{}/{}", screen, enc)
}

/// Where a person reviews another's branch on the page (`#publish/of:priya`), from its review's id (`draft-priya`).
pub fn branch_page(review_id: &str) -> String {
    format!("#publish/of:{}", crate::asks::draft_of(review_id).unwrap_or(review_id))
}

/// The definitions a waiting suggestion changes, each once, and the space as it would be with it (for what it
/// adds). Read from its texts laid over the space, as its review lists them; a large one (a bundle, an import), or
/// any in a large space, is never compiled for this: the definitions in the files it writes, as the space has them.
pub fn changes_of(ont: &Ontology, p: &crate::proposals::Proposal) -> (Vec<(Listed, String)>, Option<Ontology>) {
    let mut out: Vec<(Listed, String)> = Vec::new();
    let mut add = |k: Listed, n: String| {
        if !out.iter().any(|(a, b)| *a == k && *b == n) {
            out.push((k, n));
        }
    };
    if let Some(c) = &p.check {
        if let Some((k, n)) = subject(&c.kind, &c.name) {
            add(k, n);
        }
        return (out, None);
    }
    // a large space is never compiled twice per suggestion here either: its page counts Needs you a page at a time
    if crate::review::big::large_by_shape(p) || ont.is_large() {
        let files: Vec<String> = p.parts().into_iter().map(|(f, _, _)| f).collect();
        let at = |f: &str| files.iter().any(|x| x == f);
        ont.types.values().filter(|t| at(&t.file)).for_each(|t| add(Listed::Entity, t.name.clone()));
        ont.metrics.values().filter(|m| at(&m.file)).for_each(|m| add(Listed::Metric, m.name.clone()));
        ont.constraints.values().filter(|c| at(&c.file)).for_each(|c| add(Listed::Guardrail, c.id.clone()));
        ont.functions.values().filter(|f| at(&f.file)).for_each(|f| add(Listed::Function, f.name.clone()));
        ont.actions.values().filter(|a| at(&a.file)).for_each(|a| add(Listed::Action, a.name.clone()));
        return (out, None);
    }
    let Some((before, after)) = crate::review::own_texts(ont, p) else { return (out, None) };
    for c in crate::review::compare_whole(&before, &after) {
        let (kind, name) = (c["kind"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""));
        if let Some((k, n)) = subject(kind, name).filter(|(_, n)| !n.is_empty()) {
            add(k, n);
        }
    }
    (out, Some(after))
}

/// Who a waiting suggestion waits for: for each definition it changes, `waits_for` on the space as it is (on the
/// space with the suggestion, for one it adds). Each person once, with the first definition that is theirs.
pub fn suggestion_waits_for(ont: &Ontology, p: &crate::proposals::Proposal) -> Vec<(Waiter, String)> {
    let read = read_suggestion(ont, p);
    let mut out: Vec<(Waiter, String)> = Vec::new();
    for (k, n) in read.changed.iter().cloned() {
        let ws = if has(ont, k, &n) { waits_for(ont, k, &n) } else { read.added.iter().find(|(x, _)| x.0 == k && x.1 == n).map(|(_, w)| w.clone()).unwrap_or_default() };
        for w in ws {
            if !out.iter().any(|(x, _)| crate::people::fold(&x.name) == crate::people::fold(&w.name)) {
                out.push((w, n.clone()));
            }
        }
    }
    out
}

/// What a waiting suggestion changes, read once and kept (0.4.23 review: For you laid every waiting suggestion over
/// the whole space, twice, on every call): the definitions it changes, and for one only the suggestion has, who it
/// would wait for on the space with the suggestion laid over.
struct Read {
    changed: Vec<(Listed, String)>,
    added: Vec<((Listed, String), Vec<Waiter>)>,
}

/// Kept by (space, suggestion, a print of its texts and of what decides who waits: the areas and People).
type ReadKey = (std::path::PathBuf, String, u64);
static READ: std::sync::Mutex<Vec<(ReadKey, std::sync::Arc<Read>)>> = std::sync::Mutex::new(Vec::new());
const READ_KEPT: usize = 500;

fn read_suggestion(ont: &Ontology, p: &crate::proposals::Proposal) -> std::sync::Arc<Read> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (f, t, b) in p.parts() {
        (f, t, b).hash(&mut h);
    }
    format!("{:?}{:?}", ont.manifest.domains, ont.people).hash(&mut h);
    let key = (ont.root.clone(), p.id.clone(), h.finish());
    if let Some((_, r)) = READ.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return r.clone();
    }
    let (changed, after) = changes_of(ont, p);
    let added = changed.iter().filter(|(k, n)| !has(ont, *k, n)).filter_map(|(k, n)| after.as_ref().filter(|a| has(a, *k, n)).map(|a| ((*k, n.clone()), waits_for(a, *k, n)))).collect();
    let r = std::sync::Arc::new(Read { changed, added });
    let mut kept = READ.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|(k, _)| *k != key);
    kept.insert(0, (key, r.clone()));
    kept.truncate(READ_KEPT);
    r
}

/// One person, as `for_person` reads a name: the name the space writes for them and, when the name is a sign-in
/// ("samlee at acme.example"), that sign-in. People's join, exact matches only: the sign-in spells one full name
/// ("Sam Lee"), and `people.yaml`'s other spellings ("Sam") are the same person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub signs_in_as: Option<String>,
    pub team: bool,
}

impl Person {
    /// Whether a name the space writes is this person.
    pub fn is(&self, name: &str) -> bool {
        let f = crate::people::fold(name);
        !self.team && (f == crate::people::fold(&self.name) || self.signs_in_as.as_deref().is_some_and(|s| crate::people::fold(s) == f))
    }
}

/// The person a caller's name is (`Sam Lee via page`, `samlee at acme.example`, `Sam`).
pub fn person(ont: &Ontology, said: &str) -> Person {
    let said = crate::trust::who_said(said);
    let said = said.trim();
    let signs_in_as = crate::people::signin_local(said).map(|_| said.to_string());
    let joined = match &signs_in_as {
        Some(s) => {
            let mut names = crate::people::named(ont);
            names.push(s.clone());
            crate::people::signin_person(&names, s).unwrap_or_else(|| s.clone())
        }
        None => said.to_string(),
    };
    let (name, team) = crate::people::person_of(ont, &joined);
    Person { name, signs_in_as, team }
}

/// At most this many things are listed for one person; `total` counts them all.
const FOR_ONE: usize = 100;
/// At most this many waiting suggestions are read for whose they are (each is laid over the space once).
const READ_SUGGESTIONS: usize = 50;

/// A short stable id for something with no id of its own (an open question, a review date): an app keeps the ids
/// it mailed, to mail again only when they change.
fn short_id(prefix: &str, parts: &[&str]) -> String {
    let h: u64 = parts.join("\u{1f}").bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{}-{:012x}", prefix, h & 0xffff_ffff_ffff)
}

/// What waits for one person (0.4.23, item 15): `{person, signs_in_as, total, items, nobody, held_back, say}`. Each
/// item is `{kind, id, on, why, words, from, at, page}`, in this order: reviews asked of them (`around.asked`, which
/// the caller fills only with branches this person may accept), their branch come back, suggestions on what they
/// answer for, answers flagged as wrong on it (`yours`), open questions on it, and review dates past on it. Their
/// own unpublished branch is not here (decision 9). `nobody` counts what waits for nobody in particular. A team is
/// nobody, so nothing waits for one.
///
/// `hide`: the private definitions this caller may not read (MCP, an app's mail): what is about one is left out and
/// counted in `held_back`, and a note that names one is held back.
pub fn for_person(ont: &Ontology, me: &str, around: &Around, hide: Option<&PrivateSet>) -> Json {
    let who = person(ont, me);
    let scrub = hide.filter(|s| !s.is_empty()).map(|s| crate::private::Scrub::new(ont, s));
    let hidden = |k: Listed, n: &str| hide.is_some_and(|s| crate::private::of_listed(k).is_some_and(|pk| s.is_private(pk, n)));
    let names_private = |t: &str| scrub.as_ref().is_some_and(|s| s.generated(t) != t);
    let mut items: Vec<Json> = Vec::new();
    let mut held = 0usize;
    let (mut q_nobody, mut s_nobody, mut d_nobody) = (0usize, 0usize, 0usize);
    let s = |j: &Json, k: &str| j[k].as_str().unwrap_or("").to_string();
    let item = |kind: &str, id: String, on: &str, why: &str, words: String, from: &str, at: &str, page: String| json!({ "kind": kind, "id": id, "on": on, "why": why, "words": words, "from": from, "at": at, "page": page });
    if !who.team {
        // a person waits on a person: the reviews asked of them first
        for a in &around.asked {
            let (id, whose) = (s(a, "id"), s(a, "who"));
            let n = a["saves"].as_u64().unwrap_or(0) as usize;
            let mut j = item("review_asked", format!("{}@{}", id, s(a, "at")), &whose, "you may accept it", format!("{} asks you to review {}", whose, plural(n.max(1), "save", "saves")), &whose, &s(a, "at"), branch_page(&id));
            let says = s(a, "says");
            if !says.is_empty() {
                j["says"] = json!(if names_private(&says) { crate::flags::PRIVATE_NOTE.to_string() } else { says });
            }
            items.push(j);
        }
        if let Some(b) = &around.back {
            let by = if b["who"].is_string() { s(b, "who") } else { s(b, "by") };
            let mut j = item("came_back", format!("back@{}", s(b, "at")), "your branch", "your branch", format!("{} said not now on your branch", by), &by, &s(b, "at"), "#publish".into());
            let why = s(b, "why");
            if !why.is_empty() {
                j["says"] = json!(if names_private(&why) { crate::flags::PRIVATE_NOTE.to_string() } else { why });
            }
            items.push(j);
        }
    }
    for p in around.pending.iter().filter(|p| p.status == "pending").take(READ_SUGGESTIONS) {
        if let Some(set) = hide.filter(|s| !s.is_empty()) {
            let changed = &read_suggestion(ont, p).changed;
            if crate::private::waits_private(p, scrub.as_ref()) || p.parts().iter().any(|(f, _, _)| !crate::private::in_file(set, f).is_empty()) || changed.iter().any(|(k, n)| hidden(*k, n)) {
                held += 1;
                continue;
            }
        }
        let w = suggestion_waits_for(ont, p);
        if w.is_empty() {
            s_nobody += 1;
            continue;
        }
        if let Some((mine, on)) = w.iter().find(|(x, _)| who.is(&x.name)) {
            let mut j = item("suggestion", p.id.clone(), on, &mine.why, format!("A suggestion on {}", on), &crate::mine::who(&p.via), &p.created_at, format!("#review/{}", p.id));
            let said = p.summary.trim();
            if !said.is_empty() && !names_private(said) {
                j["summary"] = json!(said);
            }
            items.push(j);
        }
    }
    if !who.team {
        for f in around.flags.iter().filter(|f| f["yours"] == true) {
            items.push(item("flag", s(f, "id"), &s(f, "on"), "you answer for what it is on", format!("An answer flagged as wrong, on {}", s(f, "on")), &s(f, "who"), &s(f, "at"), "#needs".into()));
        }
    }
    // open questions: an AI's rules saved as questions (W184) are nobody's, and stay under Everyone
    for d in crate::decisions::to_settle(ont).iter().filter(|d| !crate::decisions::is_rule_like(d)) {
        let subj = subject(d.on, &d.open).or_else(|| (d.on == "waiver").then(|| (Listed::Entity, d.open.clone())));
        let private = (d.private && hide.is_some()) || subj.as_ref().is_some_and(|(k, n)| hidden(*k, n)) || (d.on == "field" && hide.is_some_and(|s| s.is_private(crate::private::Kind::Field, &d.name)));
        if private || (hide.is_some() && (names_private(&d.statement) || names_private(&d.name))) {
            held += 1;
            continue;
        }
        let w = subj.as_ref().filter(|(k, n)| has(ont, *k, n)).map(|(k, n)| waits_for(ont, *k, n)).unwrap_or_default();
        if w.is_empty() {
            q_nobody += 1;
            continue;
        }
        if let (Some(mine), Some((k, n))) = (w.iter().find(|x| who.is(&x.name)), &subj) {
            items.push(item("open_question", short_id("q", &[d.on, &d.name, &d.statement, &d.at]), &d.name, &mine.why, d.statement.clone(), &d.by, &d.at, page_of(*k, n)));
        }
    }
    // review dates past (preview `review-by@1`)
    if crate::review_dates::is_on(ont) {
        for due in crate::review_dates::past(ont) {
            let Some((k, n)) = subject(due.top.0, &due.top.1) else { continue };
            if hidden(k, &n) || (hide.is_some() && names_private(&due.name)) {
                held += 1;
                continue;
            }
            let w = waits_for(ont, k, &n);
            if w.is_empty() {
                d_nobody += 1;
                continue;
            }
            if let Some(mine) = w.iter().find(|x| who.is(&x.name)) {
                items.push(item("review_date", short_id("due", &[due.kind, &due.name, &due.date]), &due.name, &mine.why, format!("Its review date, {}, has passed", due.date.trim()), "", &due.date, page_of(k, &n)));
            }
        }
    }
    let total = items.len();
    let say = match total {
        0 => format!("Nothing waits for {} in particular.", who.name),
        _ => {
            let first: Vec<String> = items.iter().take(3).map(said_short).collect();
            let more = if total > 3 { format!(", and {} more", total - 3) } else { String::new() };
            format!("{} wait{} for {}: {}{}.", plural(total, "thing", "things"), if total == 1 { "s" } else { "" }, who.name, first.join("; "), more)
        }
    };
    items.truncate(FOR_ONE);
    let metrics = ont.metrics.values().filter(|m| m.owner.trim().is_empty() && !hidden(Listed::Metric, &m.name)).count();
    let guardrails = ont.constraints.values().filter(|c| c.owner.trim().is_empty() && !hidden(Listed::Guardrail, &c.id)).count();
    json!({
        "person": who.name,
        "signs_in_as": who.signs_in_as,
        // the page splits Needs you into For you | Everyone for a person; a team is nobody
        "split": !who.team,
        "total": total,
        "items": items,
        "nobody": { "open_questions": q_nobody, "suggestions": s_nobody, "review_dates": d_nobody, "metrics_no_owner": metrics, "guardrails_no_owner": guardrails },
        "held_back": held,
        "say": say,
    })
}

/// One thing that waits, in a few words for the middle of `say`: "a suggestion on weekly_impressions".
fn said_short(i: &Json) -> String {
    let on = i["on"].as_str().unwrap_or("");
    match i["kind"].as_str().unwrap_or("") {
        "suggestion" => format!("a suggestion on {}", on),
        "open_question" => format!("an open question on {}", on),
        "flag" => format!("an answer flagged as wrong, on {}", on),
        "review_date" => format!("a past review date on {}", on),
        _ => i["words"].as_str().unwrap_or("").to_string(),
    }
}

/// Acme (0.4.23 tests): Sam Lee owns `weekly_impressions`, which has an open question; Growth team owns
/// `leads_per_week`, which has one too; Campaign has no owner and sits in Ads, which Priya Shah owns and Dana
/// Reyes reviews; `margin_secret` is private and Sam's, with a question of its own.
#[cfg(test)]
pub(crate) fn acme_for_tests(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lorefile-for-you-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("types")).unwrap();
    std::fs::create_dir_all(dir.join("logic")).unwrap();
    std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\nareas:\n  - name: Ads\n    owner: Priya Shah\n    reviewer: Dana Reyes\n    entities: [Campaign]\n  - name: Growth\n    owner: Growth team\n    entities: [Lead]\n").unwrap();
    std::fs::write(dir.join("types/campaign.yaml"), "entity: Campaign\ndescription: One ad campaign.\nproperties:\n  campaign_id: { type: string, key: true, description: Its id. }\n").unwrap();
    std::fs::write(dir.join("types/lead.yaml"), "entity: Lead\ndescription: Somebody who may buy.\nproperties:\n  lead_id: { type: string, key: true, description: Its id. }\n").unwrap();
    std::fs::write(dir.join("logic/metrics.yaml"), ACME_METRICS).unwrap();
    std::fs::write(dir.join("logic/secret.yaml"), "metrics:\n  - metric: margin_secret\n    description: What we keep on a campaign.\n    owner: Sam Lee\n    sql: select sum(margin) from campaigns\n    private: true\n    decided:\n      - { by: Globex, at: 2026-12-15, statement: \"Is margin_secret before tax?\", status: open }\n").unwrap();
    dir
}

#[cfg(test)]
pub(crate) const ACME_METRICS: &str = "metrics:\n  - metric: weekly_impressions\n    description: Impressions in a week.\n    owner: Sam Lee\n    sql: select count(*) from impressions\n    decided:\n      - { by: Globex, at: 2026-12-15, statement: \"Is a week Monday to Sunday here?\", status: open }\n  - metric: leads_per_week\n    description: Leads in a week.\n    owner: Growth team\n    sql: select count(*) from leads\n    decided:\n      - { by: Globex, at: 2026-12-15, statement: \"Does a lead count twice?\", status: open }\n";

/// A suggestion waiting on Acme: one file's new text, laid over what it holds now.
#[cfg(test)]
pub(crate) fn suggestion_for_tests(dir: &std::path::Path, id: &str, file: &str, from: &str, to: &str) -> crate::proposals::Proposal {
    let before = std::fs::read_to_string(dir.join(file)).unwrap();
    assert!(before.contains(from), "{} has no {:?}", file, from);
    crate::proposals::Proposal { id: id.into(), file: file.into(), content: before.replacen(from, to, 1), before, status: "pending".into(), ok: true, via: "agent via MCP (token \"globex\", made 15 Dec)".into(), created_at: "2026-12-15T22:14:00Z".into(), summary: format!("changed {}", file), ..Default::default() }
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
    fn acme(tag: &str) -> (std::path::PathBuf, Ontology) {
        let dir = acme_for_tests(tag);
        let ont = crate::load_ontology(&dir).unwrap().0;
        (dir, ont)
    }

    fn kinds(j: &Json) -> Vec<(String, String)> {
        j["items"].as_array().unwrap().iter().map(|i| (i["kind"].as_str().unwrap().to_string(), i["on"].as_str().unwrap().to_string())).collect()
    }

    /// One rule for every kind (0.4.23): the owner, else the area's owner and reviewer; a team is nobody.
    #[test]
    fn a_definition_waits_for_its_owner_else_its_area_and_never_for_a_team() {
        let (dir, ont) = acme("rule");
        let names = |k: Listed, n: &str| waits_for(&ont, k, n).into_iter().map(|w| (w.name, w.why)).collect::<Vec<_>>();
        assert_eq!(names(Listed::Metric, "weekly_impressions"), [("Sam Lee".to_string(), "you own it".to_string())]);
        assert_eq!(names(Listed::Entity, "Campaign"), [("Priya Shah".to_string(), "you own its area, Ads".to_string()), ("Dana Reyes".to_string(), "you review its area, Ads".to_string())]);
        assert!(names(Listed::Metric, "leads_per_week").is_empty(), "Growth team is nobody");
        assert!(names(Listed::Entity, "Lead").is_empty(), "its area's owner is a team");
        // a suggestion on Sam's metric waits for Sam; one on Campaign falls to its area's people
        let p = suggestion_for_tests(&dir, "p-1", "logic/metrics.yaml", "Impressions in a week.", "Impressions in a week, Monday to Sunday.");
        assert_eq!(suggestion_waits_for(&ont, &p).into_iter().map(|(w, on)| (w.name, on)).collect::<Vec<_>>(), [("Sam Lee".to_string(), "weekly_impressions".to_string())]);
        let q = suggestion_for_tests(&dir, "p-2", "types/campaign.yaml", "One ad campaign.", "One ad campaign, on one network.");
        assert_eq!(suggestion_waits_for(&ont, &q).into_iter().map(|(w, _)| w.name).collect::<Vec<_>>(), ["Priya Shah", "Dana Reyes"]);
        assert_eq!(page_of(Listed::Metric, "weekly_impressions"), "#logic/weekly_impressions");
        assert_eq!(branch_page("draft-priya"), "#publish/of:priya");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Sam's case (spec B1): two things wait for him, each with why; a sign-in is the person it spells; accepting
    /// the suggestion takes it off the next answer; a team owner is nobody's.
    #[test]
    fn what_waits_for_sam_is_his_suggestion_and_his_open_question() {
        let (dir, ont) = acme("sam");
        let p = suggestion_for_tests(&dir, "p-20261215-1", "logic/metrics.yaml", "Impressions in a week.", "Impressions in a week, Monday to Sunday.");
        let q = suggestion_for_tests(&dir, "p-20261215-2", "types/campaign.yaml", "One ad campaign.", "One ad campaign, on one network.");
        let around = Around { pending: vec![p.clone(), q.clone()], ..Default::default() };
        // as an app's mail reads it: nothing private
        let set = PrivateSet::of(&ont);
        let sam = for_person(&ont, "Sam Lee via page", &around, Some(&set));
        assert_eq!((sam["person"].as_str(), sam["total"].as_u64(), sam["split"].as_bool()), (Some("Sam Lee"), Some(2), Some(true)), "{:#}", sam);
        assert_eq!(kinds(&sam), [("suggestion".into(), "weekly_impressions".into()), ("open_question".into(), "weekly_impressions".into())], "{:#}", sam);
        // on the page, which shows private definitions, his private metric's question too
        assert_eq!(kinds(&for_person(&ont, "Sam Lee", &around, None))[2], ("open_question".into(), "margin_secret".into()));
        let s = &sam["items"][0];
        assert_eq!((s["why"].as_str(), s["words"].as_str(), s["page"].as_str(), s["id"].as_str()), (Some("you own it"), Some("A suggestion on weekly_impressions"), Some("#review/p-20261215-1"), Some("p-20261215-1")));
        let oq = &sam["items"][1];
        assert_eq!((oq["words"].as_str(), oq["from"].as_str(), oq["page"].as_str()), (Some("Is a week Monday to Sunday here?"), Some("Globex"), Some("#logic/weekly_impressions")));
        assert!(oq["id"].as_str().unwrap().starts_with("q-"));
        // what nobody in particular waits on: the team's metric's question
        assert_eq!(sam["nobody"]["open_questions"], 1, "{:#}", sam["nobody"]);
        assert_eq!(sam["say"], "2 things wait for Sam Lee: a suggestion on weekly_impressions; an open question on weekly_impressions.");
        // the sign-in an app gives is the person it spells
        let signed = for_person(&ont, "samlee at acme.example", &around, Some(&set));
        assert_eq!((signed["person"].as_str(), signed["signs_in_as"].as_str(), signed["total"].as_u64()), (Some("Sam Lee"), Some("samlee at acme.example"), Some(2)), "{:#}", signed);
        // Priya owns Ads: the suggestion on Campaign is hers, not Sam's
        let priya = for_person(&ont, "Priya Shah", &around, None);
        assert_eq!(kinds(&priya), [("suggestion".into(), "Campaign".into())]);
        assert_eq!(priya["items"][0]["why"], "you own its area, Ads");
        // accepted: off the next answer
        let done = Around { pending: vec![crate::proposals::Proposal { status: "accepted".into(), ..p }, q], ..Default::default() };
        assert_eq!(for_person(&ont, "Sam Lee", &done, Some(&set))["total"], 1);
        // a team is nobody: nothing waits for it, and the page doesn't split for it
        let team = for_person(&ont, "Growth team", &around, None);
        assert_eq!((team["total"].as_u64(), team["split"].as_bool()), (Some(0), Some(false)), "{:#}", team);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A caller who may not read private definitions (an app's mail, an AI without the right) hears none of one: its
    /// question is held back and counted, and a suggestion on it too.
    #[test]
    fn what_is_about_a_private_definition_is_held_back_for_a_caller_who_may_not_read_it() {
        let (dir, ont) = acme("private");
        let set = PrivateSet::of(&ont);
        assert!(set.is_private(crate::private::Kind::Metric, "margin_secret"));
        let p = suggestion_for_tests(&dir, "p-1", "logic/secret.yaml", "What we keep on a campaign.", "What we keep on a campaign, after fees.");
        let around = Around { pending: vec![p], asked: vec![json!({ "id": "draft-priya", "who": "Priya Shah", "saves": 2, "says": "margin_secret moved, see the note", "at": "2026-12-16T09:40:00Z" })], ..Default::default() };
        let shown = for_person(&ont, "Sam Lee", &around, None);
        assert!(serde_json::to_string(&shown).unwrap().contains("margin_secret"));
        let held = for_person(&ont, "Sam Lee", &around, Some(&set));
        let text = serde_json::to_string(&held).unwrap();
        assert!(!text.contains("margin_secret") && !text.contains("before tax"), "{}", text);
        assert_eq!(held["held_back"], 2, "the question and the suggestion: {:#}", held);
        assert_eq!(kinds(&held), [("review_asked".into(), "Priya Shah".into()), ("open_question".into(), "weekly_impressions".into())]);
        assert_eq!(held["items"][0]["says"], crate::flags::PRIVATE_NOTE);
        assert_eq!(held["items"][0]["page"], "#publish/of:priya");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
