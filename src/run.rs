//! `learn_run` (#11, specs/2026-12-02-format-4-agent-features.md, Step C): an agent's short step
//! log and its claims in, a list of `propose_patch` ops (each with its `decided:` pointing at the
//! step that showed it) and a list of refusals out. It checks the steps and claims and writes
//! nothing; the MCP tool queues the ops as one proposal a person accepts.
#![allow(dead_code)]

use crate::ontology::Ontology;
use regex::Regex;
use serde_json::{json, Map, Value as Json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// The decision source kind for "learned in a run": `source: { kind: run, ref: "<run>#<step>" }`.
/// 0.3.x keeps `DECISION_SOURCES` frozen with format 4, so such a decision is kept as written with
/// W139, as any kind a copy doesn't know is; `crate::patch` already accepts it. One constant, so a
/// later release that lists the kind changes it in one place.
pub const RUN_KIND: &str = "run";
/// Steps one call may send. A size guard, not a storage limit: only the cited steps are kept.
pub const MAX_STEPS: usize = 200;
/// Claims one call may send.
pub const MAX_CLAIMS: usize = 20;
/// Steps one claim may cite; each becomes one `source` entry of its decision.
pub const MAX_CITED: usize = 3;
/// A run's name goes into every decision's `ref` and statement.
pub const MAX_RUN_NAME: usize = 80;
/// A step's `action`, in characters.
pub const MAX_ACTION: usize = 80;
/// A step's `result`, in characters; also what the proposal's record keeps of it.
pub const MAX_RESULT: usize = 300;
/// The agent's `reason` is kept on the proposal; longer is cut.
const MAX_REASON: usize = 300;
/// More words than this in a row from a step is a copy, not the agent's own words.
const MAX_COPIED_WORDS: usize = 8;
/// This many digits in a row may be a phone or an account number.
const MAX_DIGITS: usize = 7;

/// The ops a claim may use (spec "What a claim may be"): facts about how things are, never a
/// change to how a number is counted or to who owns what. `set_approval`, `add_site_page` and
/// `add_site_note` are planned by `crate::patch` from wave 3.
pub const ALLOWED_OPS: [&str; 14] = [
    "set_type_description",
    "set_property_description",
    "set_relationship_description",
    "add_term",
    "add_constraint",
    "set_approval",
    "add_site_page",
    "add_site_note",
    "set_source",
    "add_source",
    "add_type",
    "add_property",
    "add_relationship",
    "add_action",
];

/// One step of the run, as the agent logged it. The cited ones are kept in the proposal's record
/// (never in a YAML file), so this is what the record stores.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Step {
    pub n: u64,
    pub action: String,
    pub result: String,
}

/// One claim as sent: a `propose_patch` op plus the steps that showed it.
#[derive(Debug, Clone)]
pub struct Claim {
    /// 1-based position in `claims`.
    pub n: usize,
    /// The op as sent, without `evidence_step`, `evidence_steps` and `statement`.
    pub op: Json,
    /// The cited step numbers (`evidence_step: 14`, or `evidence_step: [14, 22]`), each once.
    pub steps: Vec<u64>,
    /// The agent's own sentence for the decision, if it sent one.
    pub statement: Option<String>,
}

/// What the user said: who the run was for, and the claims they said yes to.
#[derive(Debug, Clone)]
pub struct Answers {
    pub by: String,
    pub confirmed: Vec<usize>,
}

/// A `learn_run` call's arguments, checked.
#[derive(Debug, Clone)]
pub struct RunInput {
    pub run_name: String,
    /// The day of the run, `2026-12-05`.
    pub run_at: String,
    pub steps: Vec<Step>,
    pub claims: Vec<Claim>,
    pub reason: Option<String>,
    pub answers: Option<Answers>,
}

/// One claim that passed the per-claim checks, ready to plan.
#[derive(Debug, Clone)]
pub struct Planned {
    pub n: usize,
    /// The op with its `decided` set; never carries step text.
    pub op: Json,
    /// What it saves, in words: "guardrail on send_newsletter: Large lists need approval (block)".
    pub saves: String,
    /// The cited step numbers.
    pub steps: Vec<u64>,
    /// It changes what agents may do (a blocking guardrail, a change of approval), so the user
    /// says yes in the chat first.
    pub needs_yes: bool,
    /// For the reviewer: "step 14 is about `send_newsletter`; the claim is on `publish_post`".
    pub note: Option<String>,
}

/// A claim that is not saved, and why.
#[derive(Debug, Clone)]
pub struct Refused {
    pub n: usize,
    pub why: String,
}

// ---------------------------------------------------------------------------
// The call's own checks
// ---------------------------------------------------------------------------

/// The call's own checks; an Err refuses the whole call and nothing is stored (the caller adds
/// "(nothing was saved)"). A refusal about a step names its number only, never its text.
pub fn parse(args: &Json) -> Result<RunInput, String> {
    let Some(obj) = args.as_object() else {
        return Err("the arguments are an object: {run_name, run_at, steps, claims, reason, answers}".into());
    };
    let run_name = text_arg(obj, "run_name");
    run_name_ok(&run_name)?;

    let run_at = text_arg(obj, "run_at");
    if run_at.is_empty() {
        return Err("send `run_at`: the day of the run, like 2026-12-05".into());
    }
    if chrono::NaiveDate::parse_from_str(&run_at, "%Y-%m-%d").is_err() {
        return Err("`run_at` is the day of the run, a date like 2026-12-05".into());
    }

    let steps_v = match obj.get("steps") {
        Some(Json::Array(a)) if !a.is_empty() => a,
        None | Some(Json::Null) | Some(Json::Array(_)) => return Err(format!("send `steps`: the run's steps, each {{n, action, result}}, at most {}", MAX_STEPS)),
        Some(_) => return Err("`steps` is a list of steps, each {n, action, result}".into()),
    };
    if steps_v.len() > MAX_STEPS {
        return Err(format!("at most {} steps in one call; this one has {}. Send the steps your claims cite (only those are kept)", MAX_STEPS, steps_v.len()));
    }
    let mut steps = Vec::with_capacity(steps_v.len());
    let mut seen = HashSet::new();
    for (i, s) in steps_v.iter().enumerate() {
        let step = step_of(i, s)?;
        if !seen.insert(step.n) {
            return Err(format!("step {} is sent twice; each step has its own number", step.n));
        }
        steps.push(step);
    }

    let claims_v = match obj.get("claims") {
        Some(Json::Array(a)) if !a.is_empty() => a,
        None | Some(Json::Null) | Some(Json::Array(_)) => return Err("send `claims`: what the run taught, each a propose_patch op with the `evidence_step` that showed it".into()),
        Some(_) => return Err("`claims` is a list of ops, each with the `evidence_step` that showed it".into()),
    };
    if claims_v.len() > MAX_CLAIMS {
        return Err(format!("at most {} claims in one call; this one has {}. Send the rest in another call", MAX_CLAIMS, claims_v.len()));
    }
    let claims = claims_v.iter().enumerate().map(|(i, c)| claim_of(i + 1, c)).collect();

    let reason = Some(text_arg(obj, "reason")).filter(|r| !r.is_empty());
    if let Some(r) = &reason {
        if has_web_address(r) || has_email(r) {
            return Err("`reason` holds an address; say why in plain words".into());
        }
        if looks_secret(r) {
            return Err("`reason` holds something that looks like a secret; say why in plain words".into());
        }
    }
    let reason = reason.map(|r| cut(&r, MAX_REASON));

    let answers = match obj.get("answers") {
        None | Some(Json::Null) => None,
        Some(Json::Object(a)) => Some(Answers {
            by: a.get("by").and_then(|v| v.as_str()).unwrap_or("").trim().to_string(),
            confirmed: match a.get("confirmed") {
                Some(Json::Array(list)) => list.iter().filter_map(number).map(|n| n as usize).collect(),
                Some(one) => number(one).map(|n| vec![n as usize]).unwrap_or_default(),
                None => Vec::new(),
            },
        }),
        Some(_) => return Err("`answers` is {by, confirmed}: who the run was for, and the numbers of the claims the user said yes to".into()),
    };

    Ok(RunInput { run_name, run_at, steps, claims, reason, answers })
}

/// A run's name goes into every decision's `ref` (`<name>#<step>`) and its statement, so it is
/// one short line of plain words.
fn run_name_ok(name: &str) -> Result<(), String> {
    const LIKE: &str = "like \"weekly newsletter, 5 Dec\"";
    if name.is_empty() {
        return Err(format!("send `run_name`: a short name for the run, {}", LIKE));
    }
    let n = name.chars().count();
    if n > MAX_RUN_NAME {
        return Err(format!("`run_name` is at most {} characters; this one is {}", MAX_RUN_NAME, n));
    }
    if name.contains('\n') || name.contains('\r') {
        return Err(format!("`run_name` is one line, {}", LIKE));
    }
    if name.contains('#') {
        return Err("`run_name` can't hold a `#`: it separates the run's name from the step's number in each decision's `ref`".into());
    }
    if has_web_address(name) || has_email(name) {
        return Err(format!("`run_name` holds an address; name the run in plain words, {}", LIKE));
    }
    if looks_secret(name) {
        return Err(format!("`run_name` holds something that looks like a secret; name the run in plain words, {}", LIKE));
    }
    // the default statement carries the name, and every decision's statement is checked (W139)
    if crate::decisions::statement_ok(&default_statement(name, &[1])).is_err() {
        return Err(format!("`run_name` reads like part of a message (a mail header or a quote); name the run in plain words, {}", LIKE));
    }
    Ok(())
}

/// One step, checked: its number, at most 80 characters of action and 300 of result, one line
/// each, and no address or secret (so neither is ever stored). Refusals name the number only.
fn step_of(i: usize, s: &Json) -> Result<Step, String> {
    let Some(o) = s.as_object() else {
        return Err(format!("entry {} of `steps` is not a step {{n, action, result}}", i + 1));
    };
    let Some(n) = o.get("n").and_then(number) else {
        return Err(format!("entry {} of `steps` has no `n`: give each step its number in the run", i + 1));
    };
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "n" | "action" | "result")) {
        let named = if plain_key(k) { format!("`{}`", k) } else { "another field".to_string() };
        return Err(format!("step {} has {}; a step takes only `n`, `action` and `result` (screenshots and page dumps are not kept)", n, named));
    }
    let action = match o.get("action") {
        Some(Json::String(a)) if !a.trim().is_empty() => a.trim().to_string(),
        _ => return Err(format!("step {} has no `action`: what the agent did, in a few words (`send_newsletter`, `observe`)", n)),
    };
    let result = match o.get("result") {
        None | Some(Json::Null) => String::new(),
        Some(Json::String(r)) => r.trim().to_string(),
        Some(_) => return Err(format!("step {}'s `result` is text: what happened, in one line", n)),
    };
    for (what, text, max) in [("action", &action, MAX_ACTION), ("result", &result, MAX_RESULT)] {
        let len = text.chars().count();
        if len > max {
            return Err(format!("step {}'s `{}` is at most {} characters; this one is {}", n, what, max, len));
        }
        if text.contains('\n') || text.contains('\r') {
            return Err(format!("step {}'s `{}` is more than one line; send one line each", n, what));
        }
    }
    for text in [&action, &result] {
        if has_web_address(text) || has_email(text) {
            return Err(format!("step {} holds an address; leave addresses out of the steps, so none is ever stored", n));
        }
        if looks_secret(text) {
            return Err(format!("step {} holds something that looks like a secret; leave it out of the steps, so it is never stored", n));
        }
    }
    Ok(Step { n, action, result })
}

/// One claim as sent: the op without the three fields the run reads, and its cited steps. A
/// claim that is not an op is kept as it is, for `check` to refuse alone.
fn claim_of(n: usize, c: &Json) -> Claim {
    let Some(obj) = c.as_object() else {
        return Claim { n, op: c.clone(), steps: Vec::new(), statement: None };
    };
    let mut op = obj.clone();
    let mut steps = Vec::new();
    let mut bad = false;
    for k in ["evidence_step", "evidence_steps"] {
        match op.remove(k) {
            None | Some(Json::Null) => {}
            Some(Json::Array(list)) => {
                for v in &list {
                    match number(v) {
                        Some(s) => steps.push(s),
                        None => bad = true,
                    }
                }
            }
            Some(one) => match number(&one) {
                Some(s) => steps.push(s),
                None => bad = true,
            },
        }
    }
    // a list with something that is not a step number cites nothing, so the claim is refused in words
    if bad {
        steps.clear();
    }
    let mut once = HashSet::new();
    steps.retain(|s| once.insert(*s));
    let statement = op.remove("statement").and_then(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty());
    Claim { n, op: Json::Object(op), steps, statement }
}

// ---------------------------------------------------------------------------
// Per-claim checks
// ---------------------------------------------------------------------------

/// Per-claim checks 1, 3 and 4 of the spec, and the allowed-op list; never reads files. A failed
/// check refuses that claim, not the call. Each planned op carries its `decided`; its `by` is
/// the person from `answers`, left out until the user has named a person or a team.
pub fn check(ont: &Ontology, input: &RunInput) -> (Vec<Planned>, Vec<Refused>) {
    let by = input.answers.as_ref().and_then(|a| person_ok(&a.by).ok()).unwrap_or_default();
    let copies = StepWords::new(&input.steps);
    let mut planned = Vec::new();
    let mut refused = Vec::new();
    for c in &input.claims {
        match check_claim(ont, input, c, &copies) {
            Ok(note) => {
                let mut op = c.op.clone();
                op["decided"] = decision_for(input, c, &by);
                planned.push(Planned { n: c.n, saves: saves(&c.op), needs_yes: needs_yes(&c.op), steps: c.steps.clone(), note, op });
            }
            Err(why) => refused.push(Refused { n: c.n, why }),
        }
    }
    (planned, refused)
}

/// One claim's checks, in the order an agent fixes them; the note for the reviewer when it passes.
fn check_claim(ont: &Ontology, input: &RunInput, c: &Claim, copies: &StepWords) -> Result<Option<String>, String> {
    let Some(obj) = c.op.as_object() else {
        return Err("it is not an op: send {\"op\": \"set_type_description\", …, \"evidence_step\": 14}".into());
    };
    if obj.contains_key("ops") {
        return Err("it sends a list of ops; send each as its own claim, with the step that showed it".into());
    }
    let op = field(&c.op, "op");
    if op.is_empty() {
        return Err("it names no `op`; a claim is one propose_patch op, like {\"op\": \"set_type_description\", …}".into());
    }
    if !ALLOWED_OPS.contains(&op) {
        return Err(not_allowed(op));
    }
    if obj.contains_key("decided") {
        return Err("it has its own `decided`; leave it out: the run gives the decision (who it was for, the day, the step)".into());
    }

    // check 1: the evidence is in the steps sent
    if c.steps.is_empty() {
        return Err("it names no `evidence_step`: give the number of the step that showed it, like `evidence_step: 14` or `[14, 22]`".into());
    }
    if c.steps.len() > MAX_CITED {
        return Err(format!("it cites {} steps; a claim cites at most {}", c.steps.len(), MAX_CITED));
    }
    if let Some(missing) = c.steps.iter().find(|n| !input.steps.iter().any(|s| s.n == **n)) {
        return Err(format!("it cites step {}, which was not sent: cite a step in `steps`", missing));
    }

    // enough of the op to say what it saves; planning it against the files checks the rest
    let missing: Vec<String> = needs(op).iter().filter(|k| op_text(&c.op, k).is_empty()).map(|k| format!("`{}`", k)).collect();
    if !missing.is_empty() {
        return Err(format!("{} needs {}", op, missing.join(" and ")));
    }

    // check 4: its texts are the agent's own words, and hold nothing that must not be stored
    for (key, text) in texts(&c.op) {
        let web_ok = address_field(op, &key);
        if let Some(why) = text_problem(&key, &text, copies, web_ok) {
            return Err(why);
        }
    }
    let mut notes = Vec::new();
    if let Some(s) = &c.statement {
        if let Some(why) = text_problem("statement", s, copies, false) {
            return Err(why);
        }
        if let Err(why) = crate::decisions::statement_ok(s) {
            notes.push(format!("its statement is not used ({}); the decision says \"{}\"", why, default_statement(&input.run_name, &c.steps)));
        }
    }

    // check 3: a claim on one action, shown by a step about another, is pointed out (not refused)
    if let Some(on) = claim_action(ont, &c.op) {
        for n in &c.steps {
            let Some(step) = input.steps.iter().find(|s| s.n == *n) else { continue };
            if let Some(other) = ont.action(step.action.trim()) {
                if !other.name.eq_ignore_ascii_case(&on) {
                    notes.push(format!("step {} is about `{}`; the claim is on `{}`", n, other.name, on));
                }
            }
        }
    }
    Ok(if notes.is_empty() { None } else { Some(notes.join("; ")) })
}

/// The refusal for an op a claim may not use, naming `propose_patch` as the way to send it.
fn not_allowed(op: &str) -> String {
    let what = match op {
        "add_metric" | "add_variant" | "set_filter" | "set_metric" => "changes how a number is counted",
        "set_row" => "changes a row the space keeps",
        "set_owner" | "set_area_steward" | "set_source_info" => "changes who owns what",
        "add_area" | "rename_area" | "describe_area" | "move_to_area" | "order_areas" | "delete_area" => "changes the space's areas",
        "add_skip" | "remove_skip" => "changes when a guardrail may be skipped",
        "record_check" => "records a check a person made",
        "add_decision" => return "add_decision records a decision of its own, and a claim's decision comes from the run: send it with propose_patch instead".into(),
        _ => return format!("`{}` is not an op a claim may use ({}): send it with propose_patch instead", op, ALLOWED_OPS.join(", ")),
    };
    format!("{} {}, which a run doesn't teach: send it with propose_patch instead", op, what)
}

/// The fields each allowed op needs before it can be said in words (the first of each pair is
/// the field, `add_action` also reads `name`). `crate::patch` checks every field when it plans.
fn needs(op: &str) -> &'static [&'static str] {
    match op {
        "set_type_description" => &["type", "text"],
        "set_property_description" => &["type", "property", "text"],
        "set_relationship_description" => &["type", "relationship", "text"],
        "add_term" => &["term", "means"],
        "add_constraint" => &["applies_to", "name", "rule"],
        "set_approval" => &["action", "requires_approval_from"],
        "add_site_page" => &["connection", "page", "pattern"],
        "add_site_note" => &["connection", "note"],
        "set_source" => &["type", "connection"],
        "add_source" => &["connection", "kind"],
        "add_type" => &["name"],
        "add_property" => &["type", "property"],
        "add_relationship" => &["type", "name", "to"],
        "add_action" => &["action"],
        _ => &[],
    }
}

/// A field of the op, with the other spellings `add_action` has always taken (`name` for
/// `action`, `approval` for `requires_approval_from`).
fn op_text<'a>(op: &'a Json, k: &str) -> &'a str {
    let v = field(op, k);
    if !v.is_empty() || field(op, "op") != "add_action" {
        return v;
    }
    match k {
        "action" => field(op, "name"),
        "requires_approval_from" => field(op, "approval"),
        _ => v,
    }
}

/// The fields that are web addresses by nature: a website source's `url` and its pages'
/// patterns (a path, or a full address for another host of the same site). They may hold an
/// address, but never a query or a fragment, which can carry a session.
fn address_field(op: &str, key: &str) -> bool {
    matches!((op, key), ("add_source", "url") | ("add_source", "pages") | ("add_site_page", "pattern"))
}

/// The action a claim is on: its `action` (or `add_action`'s `name`), or an `applies_to` that
/// is an action in the space.
fn claim_action(ont: &Ontology, op: &Json) -> Option<String> {
    let a = op_text(op, "action");
    if !a.is_empty() {
        return Some(ont.action(a).map(|x| x.name.clone()).unwrap_or_else(|| a.to_string()));
    }
    let to = field(op, "applies_to");
    ont.action(to).filter(|_| !to.is_empty()).map(|x| x.name.clone())
}

/// Every text in the op, by the top-level field it is under: string values at any depth, and
/// the keys of nested maps (a property's name, a page's name).
fn texts(op: &Json) -> Vec<(String, String)> {
    fn walk(v: &Json, key: &str, out: &mut Vec<(String, String)>) {
        match v {
            Json::String(s) => out.push((key.to_string(), s.clone())),
            Json::Array(a) => a.iter().for_each(|x| walk(x, key, out)),
            Json::Object(o) => {
                for (k, x) in o {
                    out.push((key.to_string(), k.clone()));
                    walk(x, key, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(o) = op.as_object() {
        for (k, v) in o {
            walk(v, k, &mut out);
        }
    }
    out
}

/// Check 4 on one text: no address (unless the field is one by nature, and then no query), no
/// run of seven or more digits, nothing that looks like a secret, no more than eight words in a
/// row from a step. Says which field, never the text.
fn text_problem(key: &str, text: &str, copies: &StepWords, web_ok: bool) -> Option<String> {
    if has_email(text) {
        return Some(format!("`{}` holds an email address; name the person or their role instead", key));
    }
    if web_ok {
        if text.contains('?') || text.contains('#') {
            return Some(format!("`{}` holds an address with a query or a fragment (`?…`, `#…`), which can carry a session; send it without", key));
        }
    } else if has_web_address(text) {
        return Some(format!("`{}` holds an address; leave addresses out of what a run teaches", key));
    }
    if long_number(text) {
        return Some(format!("`{}` holds a run of {} or more digits, like a phone or an account number; leave it out", key, MAX_DIGITS));
    }
    if looks_secret(text) {
        return Some(format!("`{}` holds something that looks like a secret; leave it out", key));
    }
    if let Some(n) = copies.copied(text) {
        return Some(format!("`{}` copies more than {} words from step {}; say it in your own words", key, MAX_COPIED_WORDS, n));
    }
    None
}

/// What a claim saves, in words: "guardrail on send_newsletter: Large lists need approval
/// (block)", "description of Draft".
fn saves(op: &Json) -> String {
    let f = |k: &str| op_text(op, k);
    match f("op") {
        "set_type_description" => format!("description of {}", f("type")),
        "set_property_description" => format!("description of {}.{}", f("type"), f("property")),
        "set_relationship_description" => format!("description of the link {}.{}", f("type"), f("relationship")),
        "add_term" => format!("word \"{}\" for {}", f("term"), f("means")),
        "add_constraint" => format!("guardrail on {}: {} ({})", f("applies_to"), f("name"), severity(op)),
        "set_approval" => format!("who approves {}: {}", f("action"), f("requires_approval_from")),
        "add_site_page" => format!("page {} on {} ({})", f("page"), f("connection"), f("pattern")),
        "add_site_note" => format!("note on {}", f("connection")),
        "set_source" => format!("where {}'s rows live: {}{}", f("type"), f("connection"), if f("table").is_empty() { String::new() } else { format!(", {}", f("table")) }),
        "add_source" => format!("new source {} ({})", f("connection"), f("kind")),
        "add_type" => format!("new entity {}", f("name")),
        "add_property" => format!("new field {}.{}", f("type"), f("property")),
        "add_relationship" => format!("new link {}.{} to {}", f("type"), f("name"), f("to")),
        "add_action" => {
            let who = f("requires_approval_from");
            format!("new action {}{}", f("action"), if who.is_empty() { String::new() } else { format!(", approved by {}", who) })
        }
        other => other.to_string(),
    }
}

/// A guardrail's severity as `crate::patch` writes it: warn when none is given.
fn severity(op: &Json) -> String {
    let s = field(op, "severity").to_ascii_lowercase();
    if s.is_empty() { "warn".into() } else { s }
}

/// A claim that changes what agents may do needs the user's yes in the chat first: a blocking
/// guardrail, a change of who approves an action, or a new action that needs an approval. A
/// guardrail with no severity is a warning (patch's default), so it doesn't.
fn needs_yes(op: &Json) -> bool {
    match field(op, "op") {
        "add_constraint" => severity(op) == "block",
        "set_approval" => true,
        "add_action" => !op_text(op, "requires_approval_from").is_empty(),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// The decision each op carries
// ---------------------------------------------------------------------------

/// The decision each claim's op carries: by (the person the run was for; left out when `by` is
/// empty), at (the run's day), one `{kind: run, ref: "<run_name>#<step>"}` per cited step (a
/// list when more than one), and the claim's own statement if it passes the rules every
/// statement follows and check 4, else "Learned from step 14 of the run <run_name>.".
pub fn decision_for(input: &RunInput, claim: &Claim, by: &str) -> Json {
    let mut d = Map::new();
    if !by.trim().is_empty() {
        d.insert("by".into(), json!(by.trim()));
    }
    d.insert("at".into(), json!(input.run_at));
    let sources: Vec<Json> = claim.steps.iter().map(|n| json!({ "kind": RUN_KIND, "ref": format!("{}#{}", input.run_name, n) })).collect();
    match sources.as_slice() {
        [] => {}
        [one] => {
            d.insert("source".into(), one.clone());
        }
        _ => {
            d.insert("source".into(), Json::Array(sources));
        }
    }
    let copies = StepWords::new(&input.steps);
    let own = claim.statement.as_deref().filter(|s| crate::decisions::statement_ok(s).is_ok() && text_problem("statement", s, &copies, false).is_none());
    let statement = own.map(str::to_string).unwrap_or_else(|| default_statement(&input.run_name, &claim.steps));
    d.insert("statement".into(), json!(statement));
    Json::Object(d)
}

/// "Learned from step 14 of the run weekly newsletter, 5 Dec." / "Learned from steps 14 and 22
/// of the run …".
fn default_statement(run_name: &str, steps: &[u64]) -> String {
    let name = run_name.trim().trim_end_matches('.');
    match steps {
        [] => format!("Learned from the run {}.", name),
        [one] => format!("Learned from step {} of the run {}.", one, name),
        [rest @ .., last] => format!("Learned from steps {} and {} of the run {}.", rest.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "), last, name),
    }
}

// ---------------------------------------------------------------------------
// The user's answers, the dry run, what is saved
// ---------------------------------------------------------------------------

const WHO: &str = "Who was this run for? (a name or a role)";
const NEXT: &str = "Nothing was saved. Ask the user these questions in your own words, then call learn_run again with the same steps and claims, and `answers`: `by` (who the run was for) and `confirmed` (the numbers of the claims the user said yes to).";

/// The questions for the user: who the run was for (when `answers.by` is missing, or is not a
/// person or a team), and one per planned claim that needs a yes and isn't in `confirmed`.
pub fn questions(input: &RunInput, planned: &[Planned]) -> Vec<String> {
    let mut out = Vec::new();
    match input.answers.as_ref().map(|a| a.by.trim()).filter(|b| !b.is_empty()) {
        None => out.push(WHO.to_string()),
        Some(by) => {
            if let Err(why) = person_ok(by) {
                out.push(format!("{} The name given can't be used: {}.", WHO, why.trim_end_matches('.')));
            }
        }
    }
    let confirmed = confirmed_of(input);
    out.extend(planned.iter().filter(|p| p.needs_yes && !confirmed.contains(&p.n)).map(yes_question));
    out
}

/// The question for one claim that changes what agents may do.
fn yes_question(p: &Planned) -> String {
    let f = |k: &str| op_text(&p.op, k);
    match f("op") {
        "add_constraint" => format!("Claim {} adds a blocking guardrail on {}: {} (`{}`). Does that always hold?", p.n, f("applies_to"), f("name"), f("rule")),
        "set_approval" => format!("Claim {} changes who approves {} to {}. Is that right?", p.n, f("action"), f("requires_approval_from")),
        "add_action" => format!("Claim {} adds the action {}, which needs approval from {}. Is that right?", p.n, f("action"), f("requires_approval_from")),
        _ => format!("Claim {} saves {}. Is that right?", p.n, p.saves),
    }
}

/// The dry-run answer: nothing saved, what would be, what is refused, the questions, and what
/// to do next.
pub fn dry_run(input: &RunInput, planned: &[Planned], refused: &[Refused]) -> Json {
    let confirmed = confirmed_of(input);
    let would: Vec<Json> = planned
        .iter()
        .map(|p| {
            let mut j = json!({ "n": p.n, "saves": p.saves, "step": step_json(&p.steps) });
            if p.needs_yes && !confirmed.contains(&p.n) {
                j["needs"] = json!("the user's yes");
            }
            j
        })
        .collect();
    let refused_j: Vec<Json> = refused.iter().map(|r| json!({ "n": r.n, "why": r.why })).collect();
    // nothing can be saved: no point asking the user anything
    let (qs, next) = if planned.is_empty() {
        (Vec::new(), "Nothing was saved, and nothing can be: every claim was refused. Fix each claim as its refusal says, then call learn_run again.".to_string())
    } else {
        let qs = questions(input, planned);
        let next = if qs.is_empty() { "Nothing was saved. Call learn_run again with the same steps and claims, and `answers`.".to_string() } else { NEXT.to_string() };
        (qs, next)
    };
    let mut j = json!({ "saved": false, "would_save": would, "refused": refused_j, "questions": qs, "next": next });
    let notes: Vec<String> = planned.iter().filter_map(|p| p.note.as_ref().map(|n| format!("Claim {}: {}", p.n, n))).collect();
    if !notes.is_empty() {
        j["notes"] = json!(notes);
    }
    j
}

/// Which planned claims may be saved now: those that need no yes, and those in
/// `answers.confirmed`. The rest come back as "not saved: ask the user" entries.
pub fn ready(input: &RunInput, planned: Vec<Planned>) -> (Vec<Planned>, Vec<Refused>) {
    let confirmed = confirmed_of(input);
    let (ok, wait): (Vec<Planned>, Vec<Planned>) = planned.into_iter().partition(|p| !p.needs_yes || confirmed.contains(&p.n));
    let wait = wait.into_iter().map(|p| Refused { n: p.n, why: "not saved: ask the user first, since it changes what agents may do; if they say yes, send its number in `answers.confirmed`".into() }).collect();
    (ok, wait)
}

/// The cited steps only, in the run's order, each cut to its limits (80 characters of action,
/// 300 of result): what the proposal's record keeps. Uncited steps are dropped before anything
/// is written.
pub fn cited_steps(input: &RunInput, planned: &[Planned]) -> Vec<Step> {
    let cited: HashSet<u64> = planned.iter().flat_map(|p| p.steps.iter().copied()).collect();
    input.steps.iter().filter(|s| cited.contains(&s.n)).map(|s| Step { n: s.n, action: cut(&s.action, MAX_ACTION), result: cut(&s.result, MAX_RESULT) }).collect()
}

fn confirmed_of(input: &RunInput) -> &[usize] {
    input.answers.as_ref().map(|a| a.confirmed.as_slice()).unwrap_or(&[])
}

/// One cited step as its number, several as a list.
fn step_json(steps: &[u64]) -> Json {
    match steps {
        [one] => json!(one),
        many => json!(many),
    }
}

// ---------------------------------------------------------------------------
// Who the run was for
// ---------------------------------------------------------------------------

/// Words that are only ever an agent's name.
const AGENT_ALWAYS: [&str; 6] = ["chatgpt", "gpt", "copilot", "llm", "chatbot", "bot"];
/// Words that make an agent's name when nothing else is said: "Claude", "Claude Code", "the AI".
/// "Claude Martin" or "Shop assistant" is a person or a role.
const AGENT_ONLY: [&str; 11] = ["claude", "code", "gemini", "codex", "cursor", "ai", "assistant", "model", "openai", "anthropic", "agent"];

/// A decision's `by` is a person or a team (`crate::people::owner_ok`), never an agent; the
/// owner rule catches "an agent", and this also catches an agent's own name.
fn person_ok(by: &str) -> Result<String, String> {
    let name = crate::people::owner_ok(by)?;
    let low = name.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !matches!(*w, "a" | "an" | "the" | "my" | "our")).collect();
    let always = words.iter().any(|w| AGENT_ALWAYS.contains(w) || w.starts_with("gpt"));
    let only = !words.is_empty() && words.iter().all(|w| AGENT_ONLY.contains(w));
    if always || only {
        return Err("who decided is a person or a team, never an agent: name the person the run was for".into());
    }
    Ok(name)
}

// ---------------------------------------------------------------------------
// Text checks
// ---------------------------------------------------------------------------

/// A web address: anything with `://`, or `www.`.
fn has_web_address(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    low.contains("://") || low.contains("www.")
}

/// An email address: a word with something before an `@` and a dotted domain after it.
fn has_email(s: &str) -> bool {
    s.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        match w.split_once('@') {
            Some((local, domain)) => !local.is_empty() && domain.contains('.') && !domain.starts_with('.'),
            None => false,
        }
    })
}

/// Phone numbers as people write them: `+44 20 7946 0958`, `(555) 123-4567`, `555-123-4567`.
static PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+\d[\d\s().-]{5,}\d|\(\d{2,5}\)\s?\d[\d\s.-]{3,}\d|\b\d{3}[-. ]\d{3}[-. ]\d{4}\b").unwrap());

/// Seven or more digits in a row, or a phone number written with spaces, dashes or brackets
/// (a date like 2026-12-05 or a range like 1000-2000 is neither).
fn long_number(s: &str) -> bool {
    let mut run = 0;
    for c in s.chars() {
        run = if c.is_ascii_digit() { run + 1 } else { 0 };
        if run >= MAX_DIGITS {
            return true;
        }
    }
    PHONE.find_iter(s).any(|m| m.as_str().chars().filter(|c| c.is_ascii_digit()).count() >= MAX_DIGITS)
}

/// Something that looks like a password, a token or a key: the whole text or any word of it
/// (`crate::sheets::secret_value`), or a word that names a secret followed by a value
/// (`password: hunter2`, `token = …`; a plain `key:` is a table's key, not a secret).
fn looks_secret(s: &str) -> bool {
    if crate::sheets::secret_value(s).is_some() {
        return true;
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    const WRAP: [char; 13] = ['"', '\'', '`', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';'];
    if words.iter().any(|w| crate::sheets::secret_value(w.trim_matches(WRAP)).is_some()) {
        return true;
    }
    words.windows(2).any(|pair| {
        let (w, next) = (pair[0], pair[1]);
        let names = w.trim_end_matches([':', '=']);
        let says = (w.ends_with(':') || w.ends_with('=')) && !names.is_empty();
        says && !names.eq_ignore_ascii_case("key") && next != "=" && crate::sheets::secret_column(names).is_some()
    }) || words.windows(3).any(|w| w[1] == "=" && !w[0].eq_ignore_ascii_case("key") && crate::sheets::secret_column(w[0]).is_some())
}

/// The words of a text for the copy check: lower case, punctuation dropped.
fn copy_words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()).filter(|w| !w.is_empty()).collect()
}

/// Every run of nine words in the steps' actions and results, with the first step it is in.
struct StepWords {
    runs: HashMap<String, u64>,
}

impl StepWords {
    fn new(steps: &[Step]) -> StepWords {
        let mut runs = HashMap::new();
        for s in steps {
            for part in [&s.action, &s.result] {
                for w in copy_words(part).windows(MAX_COPIED_WORDS + 1) {
                    runs.entry(w.join(" ")).or_insert(s.n);
                }
            }
        }
        StepWords { runs }
    }

    /// The step a text copies more than eight words in a row from, if any.
    fn copied(&self, text: &str) -> Option<u64> {
        copy_words(text).windows(MAX_COPIED_WORDS + 1).find_map(|w| self.runs.get(&w.join(" ")).copied())
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn field<'a>(v: &'a Json, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim()
}

fn text_arg(obj: &Map<String, Json>, k: &str) -> String {
    obj.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
}

/// A step number: a whole number, or one written as text ("14").
fn number(v: &Json) -> Option<u64> {
    match v {
        Json::Number(n) => n.as_u64(),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A field name safe to repeat in a refusal.
fn plain_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 40 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_ontology;

    /// A made-up shop with two actions and a Draft, in a temp folder, one folder per call.
    fn shop() -> Ontology {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-run-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("ontology.yaml", "name: shop\n"),
            ("types/draft.yaml", "type: Draft\ndescription: A newsletter.\nproperties:\n  draft_id: { type: string, key: true }\n  subject: string\n"),
            ("actions/send_newsletter.yaml", "action: send_newsletter\ndescription: Send the newsletter to a list.\ninputs:\n  draft: Draft\n"),
            ("actions/publish_post.yaml", "action: publish_post\ndescription: Publish a post.\ninputs:\n  draft: Draft\n"),
        ];
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        load_ontology(&dir).unwrap().0
    }

    /// The spec's example call, without `answers`.
    fn example() -> Json {
        json!({
            "run_name": "weekly newsletter, 5 Dec",
            "run_at": "2026-12-05",
            "steps": [
                { "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" },
                { "n": 22, "action": "observe", "result": "Draft saved automatically (every 30s)" }
            ],
            "claims": [
                { "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "list_size <= 500", "severity": "block", "evidence_step": 14 },
                { "op": "set_type_description", "type": "Draft", "text": "A newsletter being written. It autosaves every 30 seconds.", "evidence_step": 22 }
            ],
            "reason": "Learned during the weekly newsletter run."
        })
    }

    fn with(mut args: Json, k: &str, v: Json) -> Json {
        args[k] = v;
        args
    }

    fn run(ont: &Ontology, args: &Json) -> (RunInput, Vec<Planned>, Vec<Refused>) {
        let input = parse(args).unwrap();
        let (p, r) = check(ont, &input);
        (input, p, r)
    }

    /// One claim (citing step 14 or 22 of the example) checked on its own.
    fn one_claim(ont: &Ontology, claim: Json) -> Result<Planned, String> {
        let args = with(example(), "claims", json!([claim]));
        let (_, mut p, mut r) = run(ont, &args);
        match (p.pop(), r.pop()) {
            (Some(p), None) => Ok(p),
            (None, Some(r)) => Err(r.why),
            other => panic!("one claim, one outcome: {:?}", other),
        }
    }

    #[test]
    fn the_example_without_answers_saves_nothing_and_asks_two_questions() {
        let ont = shop();
        let (input, planned, refused) = run(&ont, &example());
        assert!(refused.is_empty(), "{:?}", refused);
        assert_eq!(planned.len(), 2);
        let qs = questions(&input, &planned);
        assert_eq!(qs, vec![
            "Who was this run for? (a name or a role)".to_string(),
            "Claim 1 adds a blocking guardrail on send_newsletter: Large lists need approval (`list_size <= 500`). Does that always hold?".to_string(),
        ]);
        let j = dry_run(&input, &planned, &refused);
        assert_eq!(j["saved"], json!(false));
        assert_eq!(j["would_save"], json!([
            { "n": 1, "saves": "guardrail on send_newsletter: Large lists need approval (block)", "step": 14, "needs": "the user's yes" },
            { "n": 2, "saves": "description of Draft", "step": 22 }
        ]));
        assert_eq!(j["refused"], json!([]));
        assert_eq!(j["questions"].as_array().unwrap().len(), 2);
        assert!(j["next"].as_str().unwrap().starts_with("Nothing was saved. Ask the user these questions in your own words, then call learn_run again"));
        assert!(j.get("notes").is_none());
        // no `by` until the user names one
        assert!(planned[0].op["decided"].get("by").is_none());
        assert_eq!(input.reason.as_deref(), Some("Learned during the weekly newsletter run."));
    }

    #[test]
    fn with_answers_each_op_carries_a_decision_pointing_at_its_step_and_no_step_text() {
        let ont = shop();
        let args = with(example(), "answers", json!({ "by": "Sam", "confirmed": [1] }));
        let (input, planned, refused) = run(&ont, &args);
        assert!(refused.is_empty());
        assert!(questions(&input, &planned).is_empty());
        let (ready_now, waiting) = ready(&input, planned);
        assert!(waiting.is_empty());
        assert_eq!(ready_now.len(), 2);
        for (p, step) in ready_now.iter().zip([14, 22]) {
            let d = &p.op["decided"];
            assert_eq!(d["source"], json!({ "kind": "run", "ref": format!("weekly newsletter, 5 Dec#{}", step) }));
            assert_eq!(d["by"], json!("Sam"));
            assert_eq!(d["at"], json!("2026-12-05"));
            assert_eq!(d["statement"], json!(format!("Learned from step {} of the run weekly newsletter, 5 Dec.", step)));
            // the decision passes every rule but the unknown kind, which is kept as written (W139)
            let dec: crate::schema::Decision = serde_json::from_value(d.clone()).unwrap();
            let hard: Vec<String> = crate::decisions::problems(&dec).into_iter().filter(|p| !p.contains("kept as written")).collect();
            assert!(hard.is_empty(), "{:?}", hard);
            // no step text in the op, and none of the run's own fields
            let text = p.op.to_string();
            for s in &input.steps {
                assert!(!text.contains(&s.result), "step {}'s text is in {}", s.n, text);
            }
            for k in ["evidence_step", "evidence_steps", "statement", "steps"] {
                assert!(p.op.get(k).is_none(), "{} left on the op", k);
            }
        }
        assert_eq!(ready_now[0].op["op"], json!("add_constraint"));
        assert_eq!(ready_now[0].op["rule"], json!("list_size <= 500"));
    }

    #[test]
    fn a_claim_without_its_step_is_refused_and_the_other_still_plans() {
        let ont = shop();
        let mut args = example();
        args["claims"][0].as_object_mut().unwrap().remove("evidence_step");
        let (_, planned, refused) = run(&ont, &args);
        assert_eq!((planned.len(), refused.len()), (1, 1));
        assert_eq!((planned[0].n, refused[0].n), (2, 1));
        assert!(refused[0].why.contains("evidence_step"), "{}", refused[0].why);

        let mut args = example();
        args["claims"][1]["evidence_step"] = json!(31);
        let (_, planned, refused) = run(&ont, &args);
        assert_eq!((planned.len(), refused.len()), (1, 1));
        assert_eq!(refused[0].n, 2);
        assert!(refused[0].why.contains("step 31, which was not sent"), "{}", refused[0].why);

        // something that is not a step number cites nothing
        assert!(one_claim(&ont, json!({ "op": "set_type_description", "type": "Draft", "text": "A newsletter.", "evidence_step": "the refusal" })).unwrap_err().contains("evidence_step"));
    }

    #[test]
    fn a_blocking_guardrail_waits_for_the_users_yes_and_a_description_does_not() {
        let ont = shop();
        let args = with(example(), "answers", json!({ "by": "Sam", "confirmed": [] }));
        let (input, planned, _) = run(&ont, &args);
        let qs = questions(&input, &planned);
        assert_eq!(qs.len(), 1);
        assert!(qs[0].starts_with("Claim 1 adds a blocking guardrail on send_newsletter"));
        let (ready_now, waiting) = ready(&input, planned);
        assert_eq!(ready_now.iter().map(|p| p.n).collect::<Vec<_>>(), vec![2]);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].n, 1);
        assert!(waiting[0].why.starts_with("not saved: ask the user"), "{}", waiting[0].why);
    }

    #[test]
    fn what_needs_a_yes() {
        let ont = shop();
        let guard = |sev: Option<&str>| {
            let mut c = json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Small lists only", "rule": "list_size <= 500", "evidence_step": 14 });
            if let Some(s) = sev {
                c["severity"] = json!(s);
            }
            one_claim(&ont, c).unwrap()
        };
        assert!(guard(Some("block")).needs_yes);
        assert!(!guard(Some("warn")).needs_yes);
        // no severity is a warning, as patch writes it
        assert!(!guard(None).needs_yes);
        assert_eq!(guard(None).saves, "guardrail on send_newsletter: Small lists only (warn)");

        let p = one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": "Store manager", "evidence_step": 14 })).unwrap();
        assert!(p.needs_yes);
        let input = parse(&example()).unwrap();
        assert!(questions(&input, std::slice::from_ref(&p)).contains(&"Claim 1 changes who approves publish_post to Store manager. Is that right?".to_string()));

        let p = one_claim(&ont, json!({ "op": "add_action", "action": "schedule_post", "requires_approval_from": "Store manager", "evidence_step": 22 })).unwrap();
        assert!(p.needs_yes);
        assert_eq!(p.saves, "new action schedule_post, approved by Store manager");
        let p = one_claim(&ont, json!({ "op": "add_action", "name": "schedule_post", "approval": "Store manager", "evidence_step": 22 })).unwrap();
        assert!(p.needs_yes, "the old spellings count too");
        assert!(!one_claim(&ont, json!({ "op": "add_action", "action": "schedule_post", "evidence_step": 22 })).unwrap().needs_yes);
        assert!(!one_claim(&ont, json!({ "op": "add_term", "term": "issue", "means": "Draft", "evidence_step": 22 })).unwrap().needs_yes);
    }

    #[test]
    fn who_the_run_was_for_is_a_person_or_a_team_never_an_agent() {
        let ont = shop();
        let asks_who = |answers: Option<Json>| {
            let args = match answers {
                Some(a) => with(example(), "answers", a),
                None => example(),
            };
            let (input, planned, _) = run(&ont, &args);
            let qs = questions(&input, &planned);
            let asked = qs.iter().any(|q| q.starts_with("Who was this run for? (a name or a role)"));
            (asked, planned[1].op["decided"].get("by").cloned())
        };
        for by in ["", "Claude", "an agent", "Claude Code", "ChatGPT", "the AI", "sam@shop.example"] {
            let (asked, decided_by) = asks_who(Some(json!({ "by": by, "confirmed": [1] })));
            assert!(asked, "`{}` should be asked about", by);
            assert!(decided_by.is_none(), "`{}` must not decide", by);
        }
        assert!(asks_who(Some(json!({ "confirmed": [1] }))).0);
        assert!(asks_who(None).0);
        for by in ["Sam", "Store manager", "Growth team", "Claude Martin", "Shop assistant"] {
            let (asked, decided_by) = asks_who(Some(json!({ "by": by, "confirmed": [1] })));
            assert!(!asked, "`{}` is a person or a role", by);
            assert_eq!(decided_by, Some(json!(by)));
        }
    }

    #[test]
    fn a_step_with_an_address_or_a_secret_refuses_the_call_naming_only_its_number() {
        for (result, says) in [
            ("Opened https://shop.example/admin?session=abc", "holds an address"),
            ("Saw www.shop.example in the header", "holds an address"),
            ("Mailed sam@shop.example for a yes", "holds an address"),
            ("Signed in with ghp_abcdefghijklmnop1234", "looks like a secret"),
            ("The form said password: hunter2", "looks like a secret"),
        ] {
            let mut args = example();
            args["steps"][1]["result"] = json!(result);
            let e = parse(&args).unwrap_err();
            assert!(e.starts_with("step 22 ") && e.contains(says), "{}", e);
            for w in result.split_whitespace().filter(|w| w.len() > 4) {
                assert!(!e.contains(w), "the refusal repeats the step's text: {}", e);
            }
        }
        // a table's key is not a secret
        let mut args = example();
        args["steps"][1]["result"] = json!("Each row's key: draft_id");
        assert!(parse(&args).is_ok());
    }

    #[test]
    fn a_claim_may_not_copy_more_than_eight_words_from_a_step() {
        let ont = shop();
        let mut args = example();
        args["steps"][0]["result"] = json!("Refused because the list has more than five hundred people on it");
        let claim = |text: &str| {
            let mut a = args.clone();
            a["claims"] = json!([{ "op": "set_type_description", "type": "Draft", "text": text, "evidence_step": 14 }]);
            let (_, p, r) = run(&ont, &a);
            (p.len(), r.into_iter().next().map(|r| r.why))
        };
        // nine words in a row, whatever the case and punctuation
        let (n, why) = claim("THE list, has more than five hundred people on! So it waits.");
        assert_eq!(n, 0);
        assert!(why.unwrap().contains("copies more than 8 words from step 14"));
        // eight is fine
        assert_eq!(claim("Big sends: the list has more than five hundred people, so wait.").0, 1);
        // the statement is checked the same way
        let mut a = args.clone();
        a["claims"] = json!([{ "op": "set_type_description", "type": "Draft", "text": "A newsletter.", "evidence_step": 14, "statement": "Because the list has more than five hundred, it waits." }]);
        let (_, p, r) = run(&ont, &a);
        assert_eq!(p.len(), 1, "{:?}", r);
        a["claims"][0]["statement"] = json!("Refused because the list has more than five hundred people on it.");
        let (_, p, r) = run(&ont, &a);
        assert!(p.is_empty() && r[0].why.starts_with("`statement` copies"), "{:?}", r);
    }

    #[test]
    fn a_claim_holding_a_phone_number_an_address_or_a_secret_is_refused() {
        let ont = shop();
        let text = |t: &str| one_claim(&ont, json!({ "op": "set_type_description", "type": "Draft", "text": t, "evidence_step": 22 }));
        for t in ["Call 5551234567 before sending.", "Call +44 20 7946 0958 before sending.", "Call (555) 123-4567 first.", "Call 555-123-4567 first.", "Account 12345678 owns it."] {
            assert!(text(t).unwrap_err().contains("digits"), "{}", t);
        }
        for t in ["Sent on 2026-12-05, after 30 seconds.", "Lists of 1000-2000 people wait a day.", "Up to 500 people, or 999999 at most."] {
            assert!(text(t).is_ok(), "{}", t);
        }
        assert!(text("Drafts live at https://news.example/drafts").unwrap_err().contains("holds an address"));
        assert!(text("Ask sam@shop.example about drafts").unwrap_err().contains("email address"));
        assert!(text("Use the token sk_live_abcdefghijklmnop to send").unwrap_err().contains("secret"));
        let e = one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": "boss@shop.example", "evidence_step": 14 })).unwrap_err();
        assert!(e.starts_with("`requires_approval_from` holds an email address"), "{}", e);
        // a nested text is checked under its field
        let e = one_claim(&ont, json!({ "op": "add_type", "name": "Issue", "properties": { "phone": { "type": "string", "description": "Call 5551234567" } }, "evidence_step": 22 })).unwrap_err();
        assert!(e.starts_with("`properties` holds a run of 7 or more digits"), "{}", e);
    }

    #[test]
    fn a_site_address_may_be_a_sources_url_or_a_pages_pattern_but_never_with_a_query() {
        let ont = shop();
        let p = one_claim(&ont, json!({ "op": "add_source", "connection": "social", "kind": "website", "url": "https://social.example", "pages": { "posts": "/acme/posts/*", "help": "https://help.social.example/**" }, "evidence_step": 22 })).unwrap();
        assert_eq!(p.saves, "new source social (website)");
        assert!(one_claim(&ont, json!({ "op": "add_site_page", "connection": "social", "page": "inbox", "pattern": "https://social.example/acme/inbox/**", "evidence_step": 22 })).is_ok());
        let e = one_claim(&ont, json!({ "op": "add_source", "connection": "social", "kind": "website", "url": "https://social.example/?token=abc", "evidence_step": 22 })).unwrap_err();
        assert!(e.contains("query") && !e.contains("abc"), "{}", e);
        // anywhere else an address is refused
        assert!(one_claim(&ont, json!({ "op": "add_site_note", "connection": "social", "note": "Posts live under https://social.example/acme", "evidence_step": 22 })).unwrap_err().contains("holds an address"));
        assert!(one_claim(&ont, json!({ "op": "add_source", "connection": "social", "kind": "website", "description": "See www.social.example", "evidence_step": 22 })).unwrap_err().contains("holds an address"));
    }

    #[test]
    fn an_op_a_run_does_not_teach_is_refused_naming_propose_patch() {
        let ont = shop();
        let mut args = example();
        args["claims"][0] = json!({ "op": "add_metric", "metric": "sends", "evidence_step": 14 });
        let (_, planned, refused) = run(&ont, &args);
        assert_eq!(planned.len(), 1);
        assert_eq!(refused[0].why, "add_metric changes how a number is counted, which a run doesn't teach: send it with propose_patch instead");
        for op in ["set_owner", "add_skip", "record_check", "add_decision", "make_parent", "no_such_op"] {
            let e = one_claim(&ont, json!({ "op": op, "evidence_step": 14 })).unwrap_err();
            assert!(e.contains("propose_patch"), "{}: {}", op, e);
        }
        // the run gives the decision, and a claim is one op
        assert!(one_claim(&ont, json!({ "op": "add_term", "term": "issue", "means": "Draft", "decided": { "by": "Sam" }, "evidence_step": 22 })).unwrap_err().contains("own `decided`"));
        assert!(one_claim(&ont, json!({ "ops": [{ "op": "add_term" }], "evidence_step": 22 })).unwrap_err().contains("list of ops"));
        assert!(one_claim(&ont, json!("add a word")).unwrap_err().contains("not an op"));
        assert_eq!(one_claim(&ont, json!({ "op": "add_constraint", "applies_to": "send_newsletter", "evidence_step": 14 })).unwrap_err(), "add_constraint needs `name` and `rule`");
    }

    #[test]
    fn the_size_guards() {
        let ont = shop();
        let steps: Vec<Json> = (1..=201).map(|n| json!({ "n": n, "action": "observe", "result": "ok" })).collect();
        let e = parse(&with(example(), "steps", json!(steps))).unwrap_err();
        assert!(e.starts_with("at most 200 steps in one call; this one has 201"), "{}", e);
        let mut args = with(example(), "steps", json!(steps[..200]));
        args["claims"][0]["evidence_step"] = json!(14);
        args["claims"][1]["evidence_step"] = json!(22);
        assert!(parse(&args).is_ok());

        let claims: Vec<Json> = (0..21).map(|_| example()["claims"][1].clone()).collect();
        let e = parse(&with(example(), "claims", json!(claims))).unwrap_err();
        assert!(e.starts_with("at most 20 claims in one call; this one has 21"), "{}", e);
        assert!(parse(&with(example(), "claims", json!(claims[..20]))).is_ok());

        let steps: Vec<Json> = (1..=4).map(|n| json!({ "n": n, "action": "observe", "result": format!("look {}", n) })).collect();
        let args = with(with(example(), "steps", json!(steps)), "claims", json!([
            { "op": "add_term", "term": "issue", "means": "Draft", "evidence_step": [1, 2, 3, 4] },
            { "op": "add_term", "term": "edition", "means": "Draft", "evidence_steps": [1, 2, 3] }
        ]));
        let (_, planned, refused) = run(&ont, &args);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].why, "it cites 4 steps; a claim cites at most 3");
        assert_eq!(planned[0].op["decided"]["source"].as_array().unwrap().len(), 3);
        assert_eq!(planned[0].op["decided"]["statement"], json!("Learned from steps 1, 2 and 3 of the run weekly newsletter, 5 Dec."));
    }

    #[test]
    fn the_call_is_refused_in_words_when_its_run_or_steps_are_not_right() {
        let refused = |args: Json| parse(&args).unwrap_err();
        assert!(refused(with(example(), "run_name", json!(""))).starts_with("send `run_name`"));
        assert!(refused(with(example(), "run_name", json!("x".repeat(81)))).contains("at most 80 characters"));
        assert!(refused(with(example(), "run_name", json!("newsletter #5"))).contains("`#`"));
        assert!(refused(with(example(), "run_name", json!("see https://news.example"))).contains("holds an address"));
        assert!(refused(with(example(), "run_name", json!("Subject: weekly"))).contains("reads like part of a message"));
        assert!(refused(with(example(), "run_at", json!("5 Dec"))).contains("a date like 2026-12-05"));
        assert!(refused(with(example(), "run_at", json!(null))).starts_with("send `run_at`"));
        assert!(refused(with(example(), "steps", json!([]))).starts_with("send `steps`"));
        assert!(refused(with(example(), "claims", json!([]))).starts_with("send `claims`"));
        let step = |s: Json| refused(with(example(), "steps", json!([{ "n": 14, "action": "send_newsletter", "result": "ok" }, s])));
        assert_eq!(step(json!({ "n": 14, "action": "observe", "result": "again" })), "step 14 is sent twice; each step has its own number");
        assert!(step(json!({ "n": 22, "action": "a".repeat(81), "result": "ok" })).starts_with("step 22's `action` is at most 80 characters; this one is 81"));
        assert!(step(json!({ "n": 22, "action": "observe", "result": "r".repeat(301) })).starts_with("step 22's `result` is at most 300 characters; this one is 301"));
        assert!(step(json!({ "n": 22, "action": "observe", "result": "line one\nline two" })).contains("more than one line"));
        assert!(step(json!({ "n": 22, "result": "ok" })).starts_with("step 22 has no `action`"));
        assert!(step(json!({ "action": "observe" })).starts_with("entry 2 of `steps` has no `n`"));
        assert!(step(json!({ "n": 22, "action": "observe", "result": "ok", "screenshot": "…" })).contains("`screenshot`"));
        assert!(refused(with(example(), "reason", json!("Learned at https://news.example"))).contains("`reason` holds an address"));
        assert!(refused(with(example(), "answers", json!("Sam"))).starts_with("`answers` is {by, confirmed}"));
    }

    #[test]
    fn a_claim_on_one_action_shown_by_a_step_about_another_gets_a_note() {
        let ont = shop();
        let p = one_claim(&ont, json!({ "op": "add_constraint", "applies_to": "publish_post", "name": "Posts wait for a yes", "rule": "approved == true", "evidence_step": 14 })).unwrap();
        assert_eq!(p.note.as_deref(), Some("step 14 is about `send_newsletter`; the claim is on `publish_post`"));
        let p = one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": "Store manager", "evidence_step": 14 })).unwrap();
        assert!(p.note.is_some());
        // the same action, or a step that is not about an action, needs no note
        assert!(one_claim(&ont, json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Small lists", "rule": "list_size <= 500", "evidence_step": 14 })).unwrap().note.is_none());
        assert!(one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": "Store manager", "evidence_step": 22 })).unwrap().note.is_none());
        // a guardrail on an entity is not on an action
        assert!(one_claim(&ont, json!({ "op": "add_constraint", "applies_to": "Draft", "name": "Has a subject", "rule": "subject != ''", "evidence_step": 14 })).unwrap().note.is_none());
        // the dry run shows it, by claim
        let args = with(example(), "claims", json!([{ "op": "add_constraint", "applies_to": "publish_post", "name": "Posts wait for a yes", "rule": "approved == true", "evidence_step": 14 }]));
        let (input, planned, refused) = run(&ont, &args);
        assert_eq!(dry_run(&input, &planned, &refused)["notes"], json!(["Claim 1: step 14 is about `send_newsletter`; the claim is on `publish_post`"]));
    }

    #[test]
    fn the_decision_uses_the_claims_own_statement_when_it_follows_the_rules() {
        let ont = shop();
        let mut args = with(example(), "answers", json!({ "by": "Sam", "confirmed": [1] }));
        args["claims"][1]["statement"] = json!("Drafts autosave, so nothing is lost mid-edit.");
        args["claims"][0]["evidence_step"] = json!([14, 22]);
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[1].op["decided"]["statement"], json!("Drafts autosave, so nothing is lost mid-edit."));
        assert_eq!(planned[0].op["decided"]["source"], json!([
            { "kind": "run", "ref": "weekly newsletter, 5 Dec#14" },
            { "kind": "run", "ref": "weekly newsletter, 5 Dec#22" }
        ]));
        assert_eq!(planned[0].op["decided"]["statement"], json!("Learned from steps 14 and 22 of the run weekly newsletter, 5 Dec."));
        let (input, planned2, refused) = run(&ont, &args);
        assert_eq!(dry_run(&input, &planned2, &refused)["would_save"][0]["step"], json!([14, 22]));

        // one that breaks a statement's rules is not used, and the note says so
        args["claims"][1]["statement"] = json!("word ".repeat(70));
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[1].op["decided"]["statement"], json!("Learned from step 22 of the run weekly newsletter, 5 Dec."));
        assert!(planned[1].note.as_deref().unwrap().starts_with("its statement is not used (a decision's statement is at most 280 characters"));
    }

    #[test]
    fn only_the_cited_steps_are_kept_each_at_most_300_characters() {
        let ont = shop();
        let mut args = example();
        args["steps"] = json!([
            { "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" },
            { "n": 18, "action": "observe", "result": "The list picker scrolls" },
            { "n": 22, "action": "observe", "result": "Draft saved automatically (every 30s)" }
        ]);
        let (mut input, planned, _) = run(&ont, &args);
        let kept = cited_steps(&input, &planned);
        assert_eq!(kept.iter().map(|s| s.n).collect::<Vec<_>>(), vec![14, 22]);
        // a refused claim's step is not kept either
        let (ready_now, _) = ready(&input, planned.clone());
        assert_eq!(cited_steps(&input, &ready_now).iter().map(|s| s.n).collect::<Vec<_>>(), vec![22]);
        // whatever reaches it, a step is cut to its limits
        input.steps[2].result = "x".repeat(400);
        input.steps[2].action = "y".repeat(100);
        let kept = cited_steps(&input, &planned);
        assert_eq!(kept[1].result.chars().count(), 300);
        assert_eq!(kept[1].action.chars().count(), 80);
        assert_eq!(serde_json::to_value(&kept[0]).unwrap(), json!({ "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" }));
    }

    #[test]
    fn a_dry_run_where_every_claim_is_refused_asks_nothing() {
        let ont = shop();
        let args = with(example(), "claims", json!([{ "op": "add_metric", "metric": "sends", "evidence_step": 14 }]));
        let (input, planned, refused) = run(&ont, &args);
        let j = dry_run(&input, &planned, &refused);
        assert_eq!(j["would_save"], json!([]));
        assert_eq!(j["questions"], json!([]));
        assert_eq!(j["refused"][0]["n"], json!(1));
        assert!(j["next"].as_str().unwrap().contains("every claim was refused"));
    }

    #[test]
    fn what_each_allowed_op_saves_in_words() {
        let ont = shop();
        let saves_of = |c: Json| {
            let mut c = c;
            c["evidence_step"] = json!(22);
            one_claim(&ont, c).unwrap().saves
        };
        assert_eq!(saves_of(json!({ "op": "set_property_description", "type": "Draft", "property": "subject", "text": "The line readers see first." })), "description of Draft.subject");
        assert_eq!(saves_of(json!({ "op": "add_term", "term": "issue", "means": "Draft" })), "word \"issue\" for Draft");
        assert_eq!(saves_of(json!({ "op": "set_source", "type": "Draft", "connection": "social", "table": "drafts" })), "where Draft's rows live: social, drafts");
        assert_eq!(saves_of(json!({ "op": "add_site_note", "connection": "social", "note": "The account switcher is top right." })), "note on social");
        assert_eq!(saves_of(json!({ "op": "add_site_page", "connection": "social", "page": "posts", "pattern": "/acme/posts/*" })), "page posts on social (/acme/posts/*)");
        assert_eq!(saves_of(json!({ "op": "add_type", "name": "Issue" })), "new entity Issue");
        assert_eq!(saves_of(json!({ "op": "add_property", "type": "Draft", "property": "sent_at", "datatype": "datetime" })), "new field Draft.sent_at");
        assert_eq!(saves_of(json!({ "op": "add_relationship", "type": "Draft", "name": "issue", "to": "Issue" })), "new link Draft.issue to Issue");
        assert_eq!(ALLOWED_OPS.iter().filter(|op| needs(op).is_empty()).count(), 0, "every allowed op says what it needs");
    }
}
