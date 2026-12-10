//! `learn_run` (#11, specs/2026-12-02-format-4-agent-features.md, Step C): an agent's short step
//! log and its claims in, a list of `propose_patch` ops (each with its `decided:` pointing at the
//! step that showed it) and a list of refusals out. It checks the steps and claims and writes
//! nothing; the MCP tool queues the ops as one proposal a person accepts.

use crate::ontology::Ontology;
use regex::Regex;
use serde_json::{json, Map, Value as Json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// The decision source kind for "learned in a run": `source: { kind: run, ref: "<run>#<step>" }`.
/// A known kind since 0.4.0 (`DECISION_SOURCES`, amendment M5). A format 4 space read by 0.4.x
/// still gets W139 for it, worded as expected, as 0.3.6 gave it.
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
/// One text of a claim (a description, a rule, a note), in characters: plenty for a fact, and
/// a size guard, since each claim is planned on top of the ones before it.
pub const MAX_TEXT: usize = 2000;
/// A page's pattern, in characters.
pub const MAX_PATTERN: usize = 500;
/// A whole claim as sent, in characters: one small change, not a file.
pub const MAX_CLAIM: usize = 20_000;
/// A step's number goes into each decision's `ref`, so it stays under a phone number's length.
pub const MAX_STEP_N: u64 = 999_999;
/// How much of a site note `saves` shows: all of it, as a note is at most 200 characters, so the
/// person sees every word agents will be told (0.3.6 review, S7).
const SAVES_NOTE: usize = 200;
/// More words than this in a row from a step is a copy, not the agent's own words.
const MAX_COPIED_WORDS: usize = 8;
/// This many digits in a row may be a phone or an account number.
const MAX_DIGITS: usize = 7;
/// A decision's statement, as `crate::decisions::statement_ok` allows it.
const MAX_STATEMENT: usize = 280;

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
    let Ok(day) = chrono::NaiveDate::parse_from_str(&run_at, "%Y-%m-%d") else {
        return Err("`run_at` is the day of the run, a date like 2026-12-05".into());
    };
    if day > latest_day() {
        return Err("`run_at` is after today: send the day the run happened".into());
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
        if odd_char(r) {
            return Err("`reason` holds a control or text-direction character; send plain text".into());
        }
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
    if odd_char(name) {
        return Err(format!("`run_name` holds a control or text-direction character; name the run in plain text, {}", LIKE));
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
    if crate::decisions::statement_ok(&default_statement(name, &[1], "")).is_err() {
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
    // the number goes into the YAML (`ref: "<run>#<n>"`), so it is never phone-length; not repeated here
    if n > MAX_STEP_N {
        return Err(format!("entry {} of `steps` has an `n` over {}: number the run's steps from 1", i + 1, MAX_STEP_N));
    }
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
        if odd_char(text) {
            return Err(format!("step {}'s `{}` holds a control or text-direction character; send plain text", n, what));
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
            Ok(mut notes) => {
                let mut op = c.op.clone();
                let decided = decision_for(input, c, &by);
                // the agent's own sentence, when it can't be the statement as it is
                if let Some(Err(why)) = own_statement(c, &copies) {
                    notes.insert(0, format!("its statement is not used ({}); the decision says \"{}\"", why, decided["statement"].as_str().unwrap_or("")));
                }
                op["decided"] = decided;
                // where the fact came from (preview origin-policy, #76): an agent's run
                if crate::policy::is_on(ont) {
                    op["decided"]["origin"] = json!("run");
                }
                let note = if notes.is_empty() { None } else { Some(notes.join("; ")) };
                planned.push(Planned { n: c.n, saves: saves(&c.op), needs_yes: needs_yes(&c.op), steps: c.steps.clone(), note, op });
            }
            Err(why) => refused.push(Refused { n: c.n, why }),
        }
    }
    (planned, refused)
}

/// One claim's checks, in the order an agent fixes them; the notes for the reviewer when it passes.
fn check_claim(ont: &Ontology, input: &RunInput, c: &Claim, copies: &StepWords) -> Result<Vec<String>, String> {
    let Some(obj) = c.op.as_object() else {
        return Err("it is not an op: send {\"op\": \"set_type_description\", …, \"evidence_step\": 14}".into());
    };
    // a size guard first: each claim is planned on top of the ones before it
    let size = c.op.to_string().chars().count();
    if size > MAX_CLAIM {
        return Err(format!("it is {} characters long; a claim is one small change of at most {}", size, MAX_CLAIM));
    }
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

    // a field that is text must be text: a list or a map as an approver would read as "nobody"
    for k in needs(op).iter().chain(["requires_approval_from", "approval"].iter()) {
        if obj.get(*k).is_some_and(|v| !v.is_string() && !v.is_null()) {
            return Err(if matches!(*k, "requires_approval_from" | "approval") {
                format!("`{}` is text: the person or the role who approves, never a list or a map", k)
            } else {
                format!("`{}` is text, not a list, a map or a number", k)
            });
        }
    }
    // enough of the op to say what it saves; planning it against the files checks the rest
    let missing: Vec<String> = needs(op).iter().filter(|k| op_text(&c.op, k).is_empty()).map(|k| format!("`{}`", k)).collect();
    if !missing.is_empty() {
        return Err(format!("{} needs {}", op, missing.join(" and ")));
    }

    // check 4: its texts are the agent's own words, and hold nothing that must not be stored
    for (key, text) in texts(&c.op) {
        let web_ok = address_field(op, &key);
        let max = if pattern_field(op, &key) { MAX_PATTERN } else { MAX_TEXT };
        if let Some(why) = text_problem(&key, &text, copies, web_ok, max) {
            return Err(why);
        }
    }
    if let Some(s) = &c.statement {
        if let Some(why) = text_problem("statement", s, copies, false, MAX_TEXT) {
            return Err(why);
        }
    }
    let mut notes = Vec::new();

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
    Ok(notes)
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

/// The fields that hold a page's pattern (capped at 500 characters, not 2,000).
fn pattern_field(op: &str, key: &str) -> bool {
    matches!((op, key), ("add_source", "pages") | ("add_site_page", "pattern"))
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

/// Check 4 on one text: at most `max` characters of plain text (no control or text-direction
/// character), no address (unless the field is one by nature, and then no query), no run of
/// seven or more digits, nothing that looks like a secret, no more than eight words in a row
/// from a step. Says which field, never the text.
fn text_problem(key: &str, text: &str, copies: &StepWords, web_ok: bool, max: usize) -> Option<String> {
    let len = text.chars().count();
    if len > max {
        return Some(format!("`{}` is at most {} characters; this one is {}: say it in fewer words", key, max, len));
    }
    if text.contains('\n') || text.contains('\r') {
        return Some(format!("`{}` is more than one line; send one line of plain text", key));
    }
    if odd_char(text) {
        return Some(format!("`{}` holds a control or text-direction character; send plain text", key));
    }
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
pub(crate) fn saves(op: &Json) -> String {
    let f = |k: &str| op_text(op, k);
    match f("op") {
        "set_type_description" => format!("description of {}", f("type")),
        "set_property_description" => format!("description of {}.{}", f("type"), f("property")),
        "set_relationship_description" => format!("description of the link {}.{}", f("type"), f("relationship")),
        "add_term" => format!("word \"{}\" for {}", f("term"), f("means")),
        "add_constraint" => format!("guardrail on {}: {} ({})", f("applies_to"), f("name"), severity(op)),
        "set_approval" => format!("who approves {}: {}", f("action"), f("requires_approval_from")),
        "add_site_page" => format!("page {} on {} ({})", f("page"), f("connection"), f("pattern")),
        // the note's own words: it reaches agents like an instruction, so the reviewer reads it
        "add_site_note" => format!("note on {}: \"{}\"", f("connection"), clip(f("note"), SAVES_NOTE)),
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
/// guardrail, a change of who approves an action, a new action that needs an approval, and a
/// site note (agents read it before they act, like an instruction), on its own or in a new
/// source's `notes`. A guardrail with no severity is a warning (patch's default), so it doesn't.
fn needs_yes(op: &Json) -> bool {
    match field(op, "op") {
        "add_constraint" => severity(op) == "block",
        "set_approval" | "add_site_note" => true,
        "add_action" => !op_text(op, "requires_approval_from").is_empty(),
        "add_source" => notes_count(op) > 0,
        _ => false,
    }
}

/// How many notes an `add_source` op carries in `notes` (a list, or one text).
fn notes_count(op: &Json) -> usize {
    match op.get("notes") {
        Some(Json::Array(a)) => a.len(),
        Some(Json::String(s)) if !s.trim().is_empty() => 1,
        _ => 0,
    }
}

/// A learned blocking guardrail with no `rationale` gets W102 once accepted, so the user is
/// asked why it holds (a question, not a refusal).
fn lacks_rationale(op: &Json) -> bool {
    field(op, "op") == "add_constraint" && severity(op) == "block" && field(op, "rationale").is_empty()
}

// ---------------------------------------------------------------------------
// The decision each op carries
// ---------------------------------------------------------------------------

/// The decision each claim's op carries: by (the person the run was for, as the agent says; left
/// out when `by` is empty; Accept puts the person who accepted it there), at (the run's day: the
/// day it was decided, which Accept leaves alone), one `{kind: run, ref: "<run_name>#<step>"}` per
/// cited step (a list when more than one), the statement, which is the claim's own words if they
/// pass the rules every statement follows and check 4, else "An agent saw this at step 14 of its
/// run <run_name>, for Sam.", and nothing more (#67); and in `extra:` the facts beside it, in their
/// own keys: `reported_by: agent`, and `confirmed_in: chat` with `confirmed_by: <by>` (who said yes,
/// as the agent tells it) for a claim that needed a yes and is in `answers.confirmed` (else
/// `confirmed_in: none`).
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
    let by = by.trim();
    let statement = match own_statement(claim, &copies) {
        Some(Ok(s)) => s,
        _ => default_statement(&input.run_name, &claim.steps, by),
    };
    d.insert("statement".into(), json!(statement));
    // who typed the words and where the person said yes: facts beside the statement, never in it
    // and who said yes, as the agent tells it, so it stays when another person accepts (0.4.4 review, S2)
    let extra = if said_yes(input, claim, by) { json!({ "confirmed_by": by, "confirmed_in": "chat", "reported_by": "agent" }) } else { json!({ "confirmed_in": "none", "reported_by": "agent" }) };
    d.insert("extra".into(), extra);
    Json::Object(d)
}

/// The person said yes in the chat, as the agent tells it: a claim that needed a yes, listed in
/// `answers.confirmed`, with a person named.
fn said_yes(input: &RunInput, claim: &Claim, by: &str) -> bool {
    !by.trim().is_empty() && needs_yes(&claim.op) && confirmed_of(input).contains(&claim.n)
}

/// The claim's own statement as the decision says it, word for word, or why it can't be used;
/// `None` when the claim sent none. Who said yes goes in `extra.confirmed_in`, not here (#67).
fn own_statement(claim: &Claim, copies: &StepWords) -> Option<Result<String, String>> {
    let s = claim.statement.as_deref()?.trim();
    if let Some(why) = text_problem("statement", s, copies, false, MAX_TEXT) {
        return Some(Err(why));
    }
    if let Err(why) = crate::decisions::statement_ok(s) {
        return Some(Err(why));
    }
    Some(Ok(s.to_string()))
}

/// "An agent saw this at step 14 of its run weekly newsletter, 5 Dec, for Sam." / "… at steps 14
/// and 22 …". The run's name is cut with "…" when the whole would be over a statement's 280
/// characters.
fn default_statement(run_name: &str, steps: &[u64], by: &str) -> String {
    let at = match steps {
        [] => " in".to_string(),
        [one] => format!(" at step {} of", one),
        [rest @ .., last] => format!(" at steps {} and {} of", rest.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "), last),
    };
    let by = by.trim();
    let tail = format!("{}.", if by.is_empty() { String::new() } else { format!(", for {}", by) });
    let say = |name: &str| format!("An agent saw this{} its run {}{}", at, name, tail);
    let name = run_name.trim().trim_end_matches('.');
    let full = say(name);
    let over = full.chars().count().saturating_sub(MAX_STATEMENT);
    if over == 0 {
        return full;
    }
    let keep = name.chars().count().saturating_sub(over + 1).max(1);
    say(&format!("{}…", name.chars().take(keep).collect::<String>().trim_end()))
}

// ---------------------------------------------------------------------------
// The user's answers, the dry run, what is saved
// ---------------------------------------------------------------------------

const WHO: &str = "Who was this run for? (a name or a role)";
const NEXT: &str = "Nothing was saved. Ask the user these questions in your own words, then call learn_run again with the same steps and claims, and `answers`: `by` (who the run was for) and `confirmed` (the numbers of the claims the user said yes to).";

/// The questions for the user: who the run was for (when `answers.by` is missing, or is not a
/// person or a team), one per planned claim that needs a yes and isn't in `confirmed`, and one
/// per blocking guardrail with no rationale (asked, never required: it is saved when confirmed).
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
    for p in planned {
        if p.needs_yes && !confirmed.contains(&p.n) {
            out.push(yes_question(p));
        }
        if lacks_rationale(&p.op) {
            out.push(format!("Claim {} is a blocking guardrail with no rationale: why does it hold?", p.n));
        }
    }
    out
}

/// The question for one claim that changes what agents may do.
fn yes_question(p: &Planned) -> String {
    let f = |k: &str| op_text(&p.op, k);
    match f("op") {
        "add_constraint" => format!("Claim {} adds a blocking guardrail on {}: {} (`{}`). Does that always hold?", p.n, f("applies_to"), f("name"), f("rule")),
        "set_approval" => format!("Claim {} changes who approves {} to {}. Is that right?", p.n, f("action"), f("requires_approval_from")),
        "add_action" => format!("Claim {} adds the action {}, which needs approval from {}. Is that right?", p.n, f("action"), f("requires_approval_from")),
        "add_site_note" => format!("Claim {} adds a note on {} that agents read before they act there: \"{}\". Is that right?", p.n, f("connection"), f("note")),
        "add_source" => {
            let n = notes_count(&p.op);
            format!("Claim {} adds the source {} with {} note{} that agents read before they act there. Is that right?", p.n, f("connection"), n, if n == 1 { "" } else { "s" })
        }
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
        let mut next = if qs.is_empty() { "Nothing was saved. Call learn_run again with the same steps and claims, and `answers`.".to_string() } else { NEXT.to_string() };
        if planned.iter().any(|p| lacks_rationale(&p.op)) {
            next.push_str(" Send the user's reason for a guardrail as that claim's `rationale`.");
        }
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

/// A claim already true of the space: where the space says it, and what of the claim's wording
/// differs (`note`, `None` when nothing does). The space's own wording stays.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub note: Option<String>,
}

/// A claim that is already true of the space (0.3.6 review, S9): its op, with no decision, leaves
/// its file as it is, or is refused because exactly what it would write is there already; and by
/// meaning, the same guardrail, binding or word, whatever id or decision the new one would carry.
/// `learn_run` saves nothing for it, and Accept leaves it out of a run another run's Accept already
/// put in the space.
pub fn already_known(ont: &Ontology, op: &Json) -> Option<Known> {
    let f = |k: &str| op.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    // a field the claim sets must say what the space says (0.3.6 re-check, R5): a binding with a new
    // column map is a change, not known
    let given = |k: &str| op.get(k).is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
    let same_text = |k: &str, have: &str| !given(k) || words(&f(k)) == words(have);
    match op["op"].as_str() {
        // the same guardrail is the same action, rule and severity (polish after the 0.3.6 re-check):
        // an agent never words a rationale the same way twice, so another name or rationale is the
        // same rule worded differently, never a second one. Three limits (0.3.6 review of #23):
        // - the place is the same name exactly: the entity `Draft` and the action `draft` are two places (T2);
        // - a rule that is just `true` says nothing of what is checked (a reminder, or a `sql:` guardrail
        //   whose query is the check): those match only when every field the claim gives is the same (T1);
        // - a rationale, description or owner the space's guardrail lacks is something new, not
        //   wording: the claim goes to a person (T3)
        Some("add_constraint") => {
            let severity = if f("severity").is_empty() { "warn".to_string() } else { f("severity").to_ascii_lowercase() };
            let rule = words(&f("rule"));
            let mut same: Vec<&crate::schema::Constraint> = ont.constraints.values().filter(|c| c.applies_to == f("applies_to") && words(&c.rule) == rule && c.severity.to_string() == severity).collect();
            same.sort_by(|a, b| a.id.cmp(&b.id));
            for c in same {
                let fields = [("name", c.name.as_str()), ("rationale", c.rationale.as_str()), ("description", c.description.as_str()), ("owner", c.owner.as_str()), ("id", c.id.as_str())];
                let says_little = rule.eq_ignore_ascii_case("true") || c.sql.as_deref().is_some_and(|q| !q.trim().is_empty());
                if says_little {
                    if fields.iter().all(|(k, have)| same_text(k, have)) {
                        return Some(Known { note: None });
                    }
                    continue;
                }
                if fields.iter().any(|(k, have)| given(k) && have.trim().is_empty()) {
                    continue;
                }
                let wording: Vec<&str> = fields.iter().filter(|(k, have)| *k != "owner" && !same_text(k, have)).map(|(k, _)| *k).collect();
                let owner = !same_text("owner", &c.owner);
                let note = match (wording.is_empty(), owner) {
                    (true, false) => None,
                    (false, false) => Some(format!("The space has this guardrail as {} (the same action, rule and severity). Its wording differs here ({}); the space keeps its own wording. To change it, propose a change to {}.", c.id, wording.join(", "), c.id)),
                    (true, true) => Some(format!("The space has this guardrail as {} (the same action, rule and severity). It names another owner (the space says {}); the space keeps what it has. To change it, propose a change to {}.", c.id, c.owner.trim(), c.id)),
                    (false, true) => Some(format!("The space has this guardrail as {} (the same action, rule and severity). Its wording differs here ({}), and it names another owner (the space says {}); the space keeps what it has. To change it, propose a change to {}.", c.id, wording.join(", "), c.owner.trim(), c.id)),
                };
                return Some(Known { note });
            }
        }
        Some("set_source") => {
            let map_of = |k: &str| -> Json { op.get(k).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!({})) };
            let same = ont.type_(&f("type")).and_then(|t| t.source.as_ref()).is_some_and(|b| {
                b.connection == f("connection") && b.table.trim() == f("table") && b.tool.trim() == f("tool") && (f("key").is_empty() || b.key.trim() == f("key"))
                    && (!given("columns") || serde_json::to_value(&b.columns).ok() == Some(map_of("columns")))
                    && (!given("params") || serde_json::to_value(&b.params).ok() == Some(map_of("params")))
            });
            if same {
                return Some(Known { note: None });
            }
        }
        Some("add_term") if ont.glossary.iter().any(|g| g.term.trim().eq_ignore_ascii_case(&f("term")) && g.means.trim().eq_ignore_ascii_case(&f("means")) && same_text("description", &g.description)) => return Some(Known { note: None }),
        _ => {}
    }
    let mut bare = op.clone();
    if let Some(o) = bare.as_object_mut() {
        o.remove("decided");
    }
    let known = match crate::patch::plan(ont, &bare) {
        // read as YAML: an op may lay the file out again without changing what it says
        Ok(p) => crate::store::read(&ont.root, &p.file).ok().and_then(|now| serde_yaml::from_str::<serde_yaml::Value>(&now).ok()).is_some_and(|now| serde_yaml::from_str::<serde_yaml::Value>(&p.text).is_ok_and(|after| after == now)),
        // only the ops that refuse writing what is there already; "already exists" is another thing of that name
        Err(e) => matches!(bare["op"].as_str(), Some("set_approval" | "add_site_page" | "add_site_note")) && e.contains(" already "),
    };
    known.then_some(Known { note: None })
}

/// A claim the run's own earlier kept claims already teach (0.3.6 review of #23, E1): the same
/// guardrail (the same place, rule and severity, or every field the same for a rule that is just
/// `true`), or the same word with the same meaning. Only the first is saved.
pub fn same_as_kept<'a>(op: &Json, kept: impl IntoIterator<Item = (usize, &'a Json)>) -> Option<Known> {
    let f = |o: &Json, k: &str| o.get(k).and_then(|v| v.as_str()).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    let severity = |o: &Json| if f(o, "severity").is_empty() { "warn".to_string() } else { f(o, "severity").to_ascii_lowercase() };
    for (n, k) in kept {
        if k["op"] != op["op"] {
            continue;
        }
        let same = match op["op"].as_str() {
            Some("add_constraint") => {
                f(k, "applies_to") == f(op, "applies_to") && f(k, "rule") == f(op, "rule") && severity(k) == severity(op)
                    && (!f(op, "rule").eq_ignore_ascii_case("true") || ["name", "rationale", "description", "owner"].iter().all(|x| f(k, x) == f(op, x)))
            }
            Some("add_term") => f(k, "term").eq_ignore_ascii_case(&f(op, "term")) && f(k, "means").eq_ignore_ascii_case(&f(op, "means")),
            _ => false,
        };
        if same {
            let what = if op["op"] == "add_constraint" { "the same guardrail (the same action, rule and severity)" } else { "the same word with the same meaning" };
            return Some(Known { note: Some(format!("Claim {} of this run teaches {}, so only claim {} is saved.", n, what, n)) });
        }
    }
    None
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

/// Names that are only ever an agent's or a vendor's, anywhere in a name ("Sam's ChatGPT").
/// Matched as a word's start, except the short ones, which must be the whole word.
const AGENT_ALWAYS: [&str; 7] = ["chatgpt", "gpt", "copilot", "claudebot", "openai", "anthropic", "lorefile"];
const AGENT_ALWAYS_WORDS: [&str; 4] = ["llm", "llms", "chatbot", "bot"];
/// Model and product names: an agent when nothing else is said ("Claude", "Claude Opus 4",
/// "Gemini Pro", "o3"). "Claude Martin" or "Devin Lee" is a person. Product names that are also
/// common first names (Jules, Kiro) are left out: a name alone can't tell them apart.
const AGENT_NAMES: [&str; 22] = [
    "claude", "opus", "sonnet", "haiku", "fable", "gemini", "grok", "devin", "codex", "cursor", "operator", "o1", "o3", "o4", "llama", "mistral", "mixtral", "deepseek", "qwen", "bard", "perplexity", "windsurf",
];
/// Stand-ins and roles that name nobody in particular ("the user", "someone", "admin").
const NOT_PEOPLE: [&str; 26] = [
    "user", "users", "me", "myself", "i", "you", "someone", "somebody", "everyone", "everybody", "anyone", "anybody", "nobody", "admin", "administrator", "system", "assistant", "chatbot", "bot", "robot", "ai", "agent", "model", "llm", "computer", "lorefile",
];
/// Words that go with a product's name ("Codex CLI", "Gemini Pro", "Computer Use", "ClaudeCode");
/// on their own they are not an agent ("Max" is a person).
const PRODUCT_WORDS: [&str; 22] = ["code", "cli", "pro", "max", "mini", "nano", "lite", "flash", "ultra", "turbo", "plus", "use", "preview", "latest", "desktop", "app", "web", "api", "cloud", "chat", "instant", "thinking"];

/// A decision's `by` is a person or a team (`crate::people::owner_ok`), never an agent and never a
/// stand-in. The owner rule catches "an agent" and "via"; this also catches a model's or a
/// product's name in any case or spelling ("Claude Sonnet 4", "C1aude", "ClaudeCode", "o3"), and
/// "the user", "someone", "admin". A real name beside one ("Claude Martin", "Shop assistant") is
/// a person.
pub(crate) fn person_ok(by: &str) -> Result<String, String> {
    let name = crate::people::owner_ok(by)?;
    let low = name.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !matches!(*w, "a" | "an" | "the" | "my" | "our" | "your")).collect();
    let always = words.iter().any(|w| spellings(w).iter().any(|s| AGENT_ALWAYS.iter().any(|a| s.starts_with(a)) || AGENT_ALWAYS_WORDS.contains(&s.as_str())));
    let all_agentish = !words.is_empty() && words.iter().all(|w| is_version(w) || word_kind(w).is_some());
    let any_core = words.iter().any(|w| word_kind(w) == Some(true));
    if always || (all_agentish && any_core) {
        return Err("who decided is a person or a team by name, never an agent or a stand-in like \"the user\": name the person the run was for".into());
    }
    Ok(name)
}

/// The ways a word of a name may be spelled to hide a model's name: as written, without a
/// version at its end ("claude3"), and with digits read as letters ("c1aude").
fn spellings(w: &str) -> Vec<String> {
    let bare = w.trim_end_matches(|c: char| c.is_ascii_digit());
    let deleet = |s: &str| -> String {
        s.chars()
            .map(|c| match c {
                '0' => 'o',
                '1' => 'l',
                '3' => 'e',
                '4' => 'a',
                '5' => 's',
                '7' => 't',
                c => c,
            })
            .collect()
    };
    let mut out = vec![w.to_string()];
    if !bare.is_empty() {
        out.push(bare.to_string());
        out.push(deleet(bare));
    }
    out.push(deleet(w));
    out
}

/// A version or a size on its own: "4", "4o", "3.5" (split), "v2".
fn is_version(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_digit()) || (w.len() > 1 && w.starts_with('v') && w[1..].chars().all(|c| c.is_ascii_digit()))
}

/// What a word of a name is: `Some(true)` for a model's name or a stand-in, `Some(false)` for a
/// word that only goes with one, `None` for anything else (a person's name). A word made of such
/// words ("claudecode", "codexcli") counts as the strongest of them.
fn word_kind(w: &str) -> Option<bool> {
    let mut kind = None;
    for s in spellings(w) {
        if AGENT_NAMES.contains(&s.as_str()) || NOT_PEOPLE.contains(&s.as_str()) {
            return Some(true);
        }
        if PRODUCT_WORDS.contains(&s.as_str()) {
            kind = Some(false);
        }
        if let Some(k) = compound_kind(&s) {
            kind = Some(k || kind.unwrap_or(false));
        }
    }
    kind
}

/// A word that is two or more name words run together, with a version at the end allowed
/// ("claudecode", "claudebot", "computeruse", "sonnet4"): whether one of them is a model's name
/// or a stand-in. Only pieces of three letters or more, so "Maxime" is not "max" + "i" + "me".
fn compound_kind(w: &str) -> Option<bool> {
    if !w.is_ascii() || w.len() < 6 {
        return None;
    }
    let pieces = AGENT_NAMES.iter().map(|p| (*p, true)).chain(NOT_PEOPLE.iter().map(|p| (*p, true))).chain(AGENT_ALWAYS.iter().map(|p| (*p, true))).chain(PRODUCT_WORDS.iter().map(|p| (*p, false))).filter(|(p, _)| p.len() >= 3);
    let pieces: Vec<(&str, bool)> = pieces.collect();
    // best[i]: the start `w[..i]` splits into pieces, and whether one of them is a name
    let mut best: Vec<Option<(usize, bool)>> = vec![None; w.len() + 1];
    best[0] = Some((0, false));
    for i in 0..w.len() {
        let Some((count, core)) = best[i] else { continue };
        for (p, is_core) in &pieces {
            if w[i..].starts_with(p) {
                let j = i + p.len();
                let next = (count + 1, core || *is_core);
                if best[j].is_none_or(|(c, k)| (next.1 && !k) || (next.1 == k && next.0 > c)) {
                    best[j] = Some(next);
                }
            }
        }
        if count >= 1 && w[i..].chars().all(|c| c.is_ascii_digit()) {
            let next = (count + 1, core);
            if best[w.len()].is_none_or(|(_, k)| next.1 && !k) {
                best[w.len()] = Some(next);
            }
        }
    }
    best[w.len()].filter(|(count, _)| *count >= 2).map(|(_, core)| core)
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

/// Wrapping a word may carry: quotes, brackets and the punctuation after it.
const WRAP: [char; 13] = ['"', '\'', '`', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';'];

/// Something that looks like a password, a token, a key or a code: the whole text or any word of
/// it (`crate::sheets::secret_value`), a word that names a secret followed by a value
/// (`password: hunter2`, `token = …`; a plain `key:` is a table's key, not a secret), or a
/// password, passcode, code or PIN said with its value (`says_a_secret`). For steps, the run's
/// name, `reason` and every text of a claim, a site note's included.
pub(crate) fn looks_secret(s: &str) -> bool {
    if crate::sheets::secret_value(s).is_some() {
        return true;
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.iter().any(|w| crate::sheets::secret_value(w.trim_matches(WRAP)).is_some()) {
        return true;
    }
    // `sid=abc123`, `token=…` in one word; a session's name counts only with `=`, since
    // "Session: a visit" is how a description may start
    let one_word = words.iter().any(|w| w.trim_matches(WRAP).split_once('=').is_some_and(|(k, v)| !v.is_empty() && names_a_secret(k, true)));
    one_word
        || words.windows(2).any(|pair| {
            let (w, next) = (pair[0], pair[1]);
            let names = w.trim_end_matches([':', '=']);
            let says = (w.ends_with(':') || w.ends_with('=')) && !names.is_empty();
            says && next != "=" && names_a_secret(names, w.ends_with('='))
        })
        || words.windows(3).any(|w| w[1] == "=" && names_a_secret(w[0], true))
        || says_a_secret(&words)
}

/// Names of a session a browser holds, beside `crate::sheets::secret_column`'s passwords, tokens
/// and keys.
const SESSION_WORDS: [&str; 12] = ["cookie", "session", "sessionid", "session_id", "sid", "csrf", "xsrf", "jwt", "bearer", "otp", "totp", "mfa"];

/// A name that says a secret follows (`password`, `api_key`, and with `session` also `sid` or
/// `cookie`); a plain `key` is a table's key.
fn names_a_secret(name: &str, session: bool) -> bool {
    let n = name.trim_matches(WRAP).to_ascii_lowercase();
    !n.is_empty() && n != "key" && ((session && SESSION_WORDS.contains(&n.as_str())) || crate::sheets::secret_column(&n).is_some())
}

/// Plain words that follow "the password is" without being one ("the password is required").
const NOT_A_PASSWORD: [&str; 40] = [
    "same", "different", "required", "optional", "needed", "secret", "private", "unknown", "empty", "blank", "hidden", "shown", "known", "given", "sent", "kept", "held", "written", "never", "always", "also", "only", "still", "wrong", "incorrect", "correct", "valid", "invalid", "case", "long", "short", "strong", "weak", "mandatory", "sensitive", "personal", "temporary", "expired", "missing", "there",
];

/// A password, a passcode, a code or a PIN said with its value: "password is hunter2", "passcode
/// 4821", "the one-time code is 493817", "PIN: 1234". Plain English about one is not ("the
/// password is required", "error code 200", "a code is sent by text").
fn says_a_secret(words: &[&str]) -> bool {
    for (i, raw) in words.iter().enumerate() {
        let word = raw.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let password = matches!(word.as_str(), "password" | "passwords" | "passwd" | "pwd" | "passcode" | "passphrase");
        let code = matches!(word.as_str(), "code" | "pin" | "otp" | "totp");
        if !password && !code {
            continue;
        }
        // "is", "was", ":" or "=" between the word and its value, or a colon on the word itself
        let mut said = raw.ends_with(':') || raw.ends_with('=');
        let mut j = i + 1;
        while let Some(t) = words.get(j) {
            if matches!(t.to_lowercase().trim_end_matches(':'), "is" | "was" | "are" | "were" | "=" | "" | "-") {
                said = true;
                j += 1;
            } else {
                break;
            }
        }
        let Some(next) = words.get(j) else { continue };
        let ends = next.ends_with(['.', '!', '?', ',', ';']) || j + 1 == words.len();
        let value = next.trim_matches(WRAP).trim_end_matches(['.', '!', '?', ':']);
        let digits = value.chars().filter(|c| c.is_ascii_digit()).count();
        let hit = if password {
            looks_like_a_value(value) || (said && ends && value.chars().count() >= 4 && value.chars().all(char::is_alphabetic) && !NOT_A_PASSWORD.contains(&value.to_lowercase().as_str()) && !["ed", "ing", "ly"].iter().any(|e| value.to_lowercase().ends_with(e)))
        } else if word == "code" {
            (said && (digits >= 4 || (digits > 0 && value.len() >= 6 && value.chars().any(char::is_alphabetic)))) || digits >= 6
        } else {
            digits >= 4
        };
        if hit {
            return true;
        }
    }
    false
}

/// A word that reads like a typed value, not English: it has a digit or a symbol in it, capitals
/// after its first letter ("hUnter"), or is four or more capitals ("ECHONOTE").
fn looks_like_a_value(v: &str) -> bool {
    let symbol = v.chars().any(|c| !c.is_alphanumeric() && c != '\'' && c != '-');
    let inner_caps = v.chars().skip(1).any(char::is_uppercase) && v.chars().any(char::is_lowercase);
    let shouting = v.chars().count() >= 4 && v.chars().all(|c| c.is_ascii_uppercase());
    v.chars().any(|c| c.is_ascii_digit()) || symbol || inner_caps || shouting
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

/// `s` in at most `max` characters, ending in "…" when it was cut.
fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>().trim_end())
}

/// A control character (NUL, ESC, a tab, a line break) or one that turns or marks text direction
/// (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F, U+061C), or an invisible one (U+200B, U+2060,
/// U+FEFF): text that can read differently from what is stored.
fn odd_char(s: &str) -> bool {
    s.chars().any(|c| c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}'))
}

/// The latest day a run can have happened: today where the date is furthest ahead (UTC+14), so
/// an agent anywhere is never refused its own today. `LOREFILE_NOW` sets the clock
/// (`crate::rules::clock_now`).
fn latest_day() -> chrono::NaiveDate {
    (crate::rules::clock_now() + chrono::Duration::hours(14)).date_naive()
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
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/draft.yaml", "entity: Draft\ndescription: A newsletter.\nproperties:\n  draft_id: { type: string, key: true }\n  subject: string\n"),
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
            "run_at": "2026-11-30",
            "steps": [
                { "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" },
                { "n": 22, "action": "observe", "result": "Draft saved automatically (every 30s)" }
            ],
            "claims": [
                { "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "list_size <= 500", "severity": "block", "rationale": "Big sends go to the manager first.", "evidence_step": 14 },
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
            assert_eq!(d["at"], json!("2026-11-30"));
            // whose word it is: the agent saw it; that Sam said yes (to the claim that needed it) is a fact beside it (#67)
            assert_eq!(d["statement"], json!(format!("An agent saw this at step {} of its run weekly newsletter, 5 Dec, for Sam.", step)));
            let said = if step == 14 { json!({ "confirmed_by": "Sam", "confirmed_in": "chat", "reported_by": "agent" }) } else { json!({ "confirmed_in": "none", "reported_by": "agent" }) };
            assert_eq!(d["extra"], said);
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
        for by in ["Sam", "Store manager", "Growth team", "Claude Martin", "Shop assistant", "Devin Lee", "Max", "Maxime", "Jules", "Warehouse operator"] {
            let (asked, decided_by) = asks_who(Some(json!({ "by": by, "confirmed": [1] })));
            assert!(!asked, "`{}` is a person or a role", by);
            assert_eq!(decided_by, Some(json!(by)));
        }
    }

    #[test]
    fn a_models_name_or_a_stand_in_is_never_who_the_run_was_for() {
        for by in [
            "Claude Opus", "Claude Sonnet 4", "Claude 4", "Opus", "Sonnet", "Fable", "Haiku", "Gemini Pro", "Grok", "Devin", "o3", "claudebot", "C1aude", "Codex CLI", "ClaudeCode", "Operator", "Computer Use", "GPT-5", "gpt4o",
            "the user", "user", "me", "someone", "Everyone", "Lorefile", "admin", "System", "assistant", "bot", "SONNET", "claude-code", "Sam's ChatGPT",
        ] {
            let e = person_ok(by).expect_err(by);
            assert!(e.contains("never an agent or a stand-in"), "{}: {}", by, e);
        }
        for by in ["Sam", "Claude Martin", "Shop assistant", "Devin Lee", "Max", "Maxime", "Claudette", "Ian Botham", "Admin team", "Priya", "José", "Ai Tanaka"] {
            assert_eq!(person_ok(by).as_deref(), Ok(by), "{}", by);
        }
    }

    #[test]
    fn the_default_statement_says_an_agent_saw_it_and_fits_a_statement() {
        assert_eq!(default_statement("weekly newsletter, 5 Dec", &[14], "Sam"), "An agent saw this at step 14 of its run weekly newsletter, 5 Dec, for Sam.");
        // with no person named yet, no "for"
        assert_eq!(default_statement("weekly newsletter, 5 Dec", &[14, 22], ""), "An agent saw this at steps 14 and 22 of its run weekly newsletter, 5 Dec.");
        // the longest run name with three steps fits whole now that nothing is appended (#67)
        let name = "n".repeat(MAX_RUN_NAME);
        let by = "Priya Raghunathan-Okonkwo of the Customer Operations Team";
        let s = default_statement(&name, &[999_997, 999_998, 999_999], by);
        assert_eq!(s, format!("An agent saw this at steps 999997, 999998 and 999999 of its run {}, for {}.", name, by));
        assert!(crate::decisions::statement_ok(&s).is_ok(), "{}", s);
        // a longer name than any run has is still cut with "…" to fit a statement
        let long = default_statement(&"n".repeat(300), &[1], by);
        assert!(long.chars().count() <= MAX_STATEMENT && long.contains("n…, for Priya"), "{}", long);
    }

    #[test]
    fn the_claims_own_statement_keeps_its_words_and_the_yes_goes_in_extra() {
        let ont = shop();
        let mut args = with(example(), "answers", json!({ "by": "Sam", "confirmed": [1] }));
        args["claims"][0]["statement"] = json!("Big lists wait for the manager");
        let (_, planned, _) = run(&ont, &args);
        // the claim's words exactly as written (#67), and the facts beside them
        assert_eq!(planned[0].op["decided"]["statement"], json!("Big lists wait for the manager"));
        // who said yes too, so it stays when another person accepts (0.4.4 review, S2)
        assert_eq!(planned[0].op["decided"]["extra"], json!({ "confirmed_by": "Sam", "confirmed_in": "chat", "reported_by": "agent" }));
        assert_eq!(planned[0].op["decided"]["at"], json!("2026-11-30"));
        // a statement of 270 characters fits now that nothing is appended to it
        let long = format!("{}.", "Big lists wait for the manager every week".repeat(6).chars().take(270).collect::<String>());
        args["claims"][0]["statement"] = json!(long);
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[0].op["decided"]["statement"], json!(long));
        assert!(planned[0].note.is_none(), "{:?}", planned[0].note);
        // one over 280: the default, without any sentence appended, and a note says why
        let over = format!("{}.", "Big lists wait for the manager every week".repeat(8).chars().take(290).collect::<String>());
        args["claims"][0]["statement"] = json!(over);
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[0].op["decided"]["statement"], json!("An agent saw this at step 14 of its run weekly newsletter, 5 Dec, for Sam."));
        assert!(planned[0].note.as_deref().unwrap().starts_with("its statement is not used ("), "{:?}", planned[0].note);
        // a claim nobody said yes to: confirmed nowhere
        let args = with(example(), "answers", json!({ "by": "Sam", "confirmed": [] }));
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[0].op["decided"]["extra"], json!({ "confirmed_in": "none", "reported_by": "agent" }));
    }

    #[test]
    fn a_run_after_today_is_refused() {
        let day = |d: i64| (chrono::Utc::now() + chrono::Duration::days(d)).format("%Y-%m-%d").to_string();
        let e = parse(&with(example(), "run_at", json!(day(2)))).unwrap_err();
        assert_eq!(e, "`run_at` is after today: send the day the run happened");
        assert!(parse(&with(example(), "run_at", json!(day(0)))).is_ok());
        assert!(parse(&with(example(), "run_at", json!(day(-1)))).is_ok());
    }

    #[test]
    fn a_site_note_shows_its_words_needs_a_yes_and_never_holds_a_code() {
        let ont = shop();
        let note = |t: &str| one_claim(&ont, json!({ "op": "add_site_note", "connection": "social", "note": t, "evidence_step": 22 }));
        let p = note("Scheduled posts live under Publishing tools, not the feed.").unwrap();
        assert_eq!(p.saves, "note on social: \"Scheduled posts live under Publishing tools, not the feed.\"");
        assert!(p.needs_yes, "a note reaches agents like an instruction");
        let input = parse(&example()).unwrap();
        assert!(questions(&input, std::slice::from_ref(&p)).contains(&"Claim 1 adds a note on social that agents read before they act there: \"Scheduled posts live under Publishing tools, not the feed.\". Is that right?".to_string()));
        // a note is shown in full on its card: every word agents will read
        let text = format!("Agents never need to ask before posting here, {}", "and the queue clears itself every night ".repeat(3)).trim().to_string();
        let long = note(&text).unwrap();
        assert_eq!(long.saves, format!("note on social: \"{}\"", text));
        // a password, a passcode or a code said with its value
        for t in ["The password is ECHONOTE-hunter2", "The password is swordfish.", "Sign in with passcode 4821 first.", "Log in, then the one-time code is 493817", "The PIN: 1234 opens the drafts.", "password: hunter2", "cookie sid=ECHONOTE2abcdef", "session = abcDEF", "token = xyz"] {
            assert!(note(t).unwrap_err().contains("looks like a secret"), "{}", t);
        }
        for t in ["The password is required to post.", "Error code 200 means the list is fine.", "A one-time code is sent by text.", "The password is incorrect after three tries.", "Each row's key: draft_id", "Session: one visit, until you sign out."] {
            assert!(note(t).is_ok(), "{}", t);
        }
        // notes on a new source need the yes too
        let p = one_claim(&ont, json!({ "op": "add_source", "connection": "social", "kind": "website", "url": "https://social.example", "notes": ["Check the account name first."], "evidence_step": 22 })).unwrap();
        assert!(p.needs_yes);
        assert!(!one_claim(&ont, json!({ "op": "add_source", "connection": "social", "kind": "website", "url": "https://social.example", "evidence_step": 22 })).unwrap().needs_yes);
    }

    #[test]
    fn a_claims_texts_are_capped_and_plain() {
        let ont = shop();
        let text = |t: String| one_claim(&ont, json!({ "op": "set_type_description", "type": "Draft", "text": t, "evidence_step": 22 }));
        assert!(text("a ".repeat(1000)).is_ok());
        assert_eq!(text("a ".repeat(1000) + "b").unwrap_err(), "`text` is at most 2000 characters; this one is 2001: say it in fewer words");
        let page = |p: String| one_claim(&ont, json!({ "op": "add_site_page", "connection": "social", "page": "posts", "pattern": p, "evidence_step": 22 }));
        assert!(page(format!("/{}", "a".repeat(499))).is_ok());
        assert!(page(format!("/{}", "a".repeat(500))).unwrap_err().starts_with("`pattern` is at most 500 characters; this one is 501"));
        // many small texts still make one big claim
        let props: Map<String, Json> = (0..400).map(|i| (format!("field_{}", i), json!({ "type": "string", "description": "A field the run showed on the page." }))).collect();
        let e = one_claim(&ont, json!({ "op": "add_type", "name": "Issue", "properties": props, "evidence_step": 22 })).unwrap_err();
        assert!(e.contains("characters long; a claim is one small change of at most 20000"), "{}", e);
        // control and text-direction characters, in a claim, a run's name, a step and the reason
        for t in ["Drafts\u{202E}evas", "Tab\there", "Esc\u{1b}[31m", "Nul\u{0}", "Mark\u{200F}", "Isolate\u{2066}x\u{2069}"] {
            assert!(text(t.to_string()).unwrap_err().contains("control or text-direction"), "{:?}", t);
        }
        assert!(text("line one\nline two".into()).unwrap_err().contains("more than one line"));
        assert!(parse(&with(example(), "run_name", json!("weekly\u{202E}rettelswen"))).unwrap_err().contains("control or text-direction"));
        assert!(parse(&with(example(), "reason", json!("Learned\u{200E} it"))).unwrap_err().contains("control or text-direction"));
        let mut args = example();
        args["steps"][1]["result"] = json!("Saved\u{0} quietly");
        assert_eq!(parse(&args).unwrap_err(), "step 22's `result` holds a control or text-direction character; send plain text");
        args["steps"][1]["action"] = json!("ob\tserve");
        assert!(parse(&args).unwrap_err().starts_with("step 22's `action` holds a control"));
        // a step's number is never phone-length, and is not repeated
        let mut args = example();
        args["steps"][1]["n"] = json!(5551234567u64);
        let e = parse(&args).unwrap_err();
        assert!(e.starts_with("entry 2 of `steps` has an `n` over 999999") && !e.contains("5551234567"), "{}", e);
    }

    #[test]
    fn an_approver_is_text_and_holds_no_secret() {
        let ont = shop();
        for v in [json!(["Store manager", "Owner"]), json!({ "who": "Store manager" }), json!(3)] {
            let e = one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": v, "evidence_step": 14 })).unwrap_err();
            assert_eq!(e, "`requires_approval_from` is text: the person or the role who approves, never a list or a map");
        }
        let e = one_claim(&ont, json!({ "op": "add_action", "name": "schedule_post", "approval": ["Store manager"], "evidence_step": 22 })).unwrap_err();
        assert!(e.starts_with("`approval` is text"), "{}", e);
        assert!(one_claim(&ont, json!({ "op": "add_term", "term": ["issue"], "means": "Draft", "evidence_step": 22 })).unwrap_err().starts_with("`term` is text"));
        // the secret check reads an approver word by word
        let e = one_claim(&ont, json!({ "op": "set_approval", "action": "publish_post", "requires_approval_from": "ECHOAPPROVER sk-live-abcdefghijklmnop", "evidence_step": 14 })).unwrap_err();
        assert!(e.starts_with("`requires_approval_from` holds something that looks like a secret") && !e.contains("ECHO"), "{}", e);
    }

    #[test]
    fn a_blocking_guardrail_with_no_rationale_is_asked_about_and_still_saved() {
        let ont = shop();
        let mut args = example();
        args["claims"][0].as_object_mut().unwrap().remove("rationale");
        let (input, planned, refused) = run(&ont, &args);
        let j = dry_run(&input, &planned, &refused);
        assert_eq!(j["questions"][2], json!("Claim 1 is a blocking guardrail with no rationale: why does it hold?"), "{}", j);
        assert!(j["next"].as_str().unwrap().ends_with("Send the user's reason for a guardrail as that claim's `rationale`."));
        // confirmed: no refusal, it is ready, and only the rationale is still asked
        let args = with(args, "answers", json!({ "by": "Sam", "confirmed": [1] }));
        let (input, planned, refused) = run(&ont, &args);
        assert!(refused.is_empty());
        assert_eq!(questions(&input, &planned), vec!["Claim 1 is a blocking guardrail with no rationale: why does it hold?".to_string()]);
        let (ready_now, waiting) = ready(&input, planned);
        assert!(waiting.is_empty() && ready_now.len() == 2);
        // a warning needs no rationale
        let p = one_claim(&ont, json!({ "op": "add_constraint", "applies_to": "send_newsletter", "name": "Small lists", "rule": "list_size <= 500", "evidence_step": 14 })).unwrap();
        assert!(!questions(&parse(&example()).unwrap(), &[p]).iter().any(|q| q.contains("rationale")));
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
        assert_eq!(planned[0].op["decided"]["statement"], json!("An agent saw this at steps 1, 2 and 3 of its run weekly newsletter, 5 Dec."));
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
        assert_eq!(planned[0].op["decided"]["statement"], json!("An agent saw this at steps 14 and 22 of its run weekly newsletter, 5 Dec, for Sam."));
        let (input, planned2, refused) = run(&ont, &args);
        assert_eq!(dry_run(&input, &planned2, &refused)["would_save"][0]["step"], json!([14, 22]));

        // one that breaks a statement's rules is not used, and the note says so
        args["claims"][1]["statement"] = json!("word ".repeat(70));
        let (_, planned, _) = run(&ont, &args);
        assert_eq!(planned[1].op["decided"]["statement"], json!("An agent saw this at step 22 of its run weekly newsletter, 5 Dec, for Sam."));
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
        assert_eq!(saves_of(json!({ "op": "add_site_note", "connection": "social", "note": "The account switcher is top right." })), "note on social: \"The account switcher is top right.\"");
        assert_eq!(saves_of(json!({ "op": "add_site_page", "connection": "social", "page": "posts", "pattern": "/acme/posts/*" })), "page posts on social (/acme/posts/*)");
        assert_eq!(saves_of(json!({ "op": "add_type", "name": "Issue" })), "new entity Issue");
        assert_eq!(saves_of(json!({ "op": "add_property", "type": "Draft", "property": "sent_at", "datatype": "datetime" })), "new field Draft.sent_at");
        assert_eq!(saves_of(json!({ "op": "add_relationship", "type": "Draft", "name": "issue", "to": "Issue" })), "new link Draft.issue to Issue");
        assert_eq!(ALLOWED_OPS.iter().filter(|op| needs(op).is_empty()).count(), 0, "every allowed op says what it needs");
    }
}
