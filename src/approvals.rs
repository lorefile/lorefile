//! Who approves an action and who may ask for it (format 5 spec, part A): picking the entry of
//! `approvals:` that applies, `nobody`, a `when` that can't be worked out, and the caller check.
//! Filled by build step 5a; wired by step 8.
//!
//! Pure logic: nothing here reads a file, a row or a connection. The check hands in a closure that
//! works out one `when` against the action's inputs, and the names it knows (the action's
//! `may_be_called_by`, the functions its `does:` can pick, the `caller` argument, a name a person
//! bound to the connection). `validate` hands in a closure that says which names a rule reads. What comes back is
//! the answer's fields (`requires_approval_from`, `approval`, `caller`) and the lines of E040, W159
//! and W160, in words.

use crate::schema::{ActionDef, Approval, FunctionDef, NOBODY};
use serde::Serialize;

/// The most entries an `approvals:` list may hold (E040).
pub const MAX_ENTRIES: usize = 20;

/// The words `caller.known_by` takes in a check's answer. The list is closed for 0.4.x. From 0.4.2,
/// `said` is the agent's own word (the `caller` argument), and `connection` is a name a person bound
/// to the connection, which the agent can't change: an OAuth connection's "Acts as", a named
/// token's `--as`, or `lorefile mcp --as`.
#[cfg_attr(not(test), allow(dead_code))] // the closed list STABILITY.md names; held to the enum by a test
pub const KNOWN_BY: [&str; 2] = ["said", "connection"];

// ---------------------------------------------------------------------------------------------
// Picking the entry (spec A3, option A)
// ---------------------------------------------------------------------------------------------

/// The entry of an action's `approvals:` that applies to one set of inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its place in the list, counted from 1 as people count.
    pub number: usize,
    /// How many entries the list has.
    pub of: usize,
    /// The names that approve, trimmed, in the order written; empty for `nobody`.
    pub by: Vec<String>,
    /// Its rule, trimmed; `None` for an entry with no `when` ("otherwise").
    pub when: Option<String>,
    /// `requires_approval_from`'s text: the names joined with " and ", nothing for nobody. A list of
    /// one entry with no `when` keeps its `by` exactly as written (`Approval::words`), so an action
    /// `migrate` moved answers byte for byte as it did in format 4.
    pub text: String,
}

/// Which entry of an action's `approvals:` applies, for one set of inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The action has no `approvals:`: nobody approves, and there is no entry to name.
    NoList,
    /// The first entry whose `when` holds.
    Applies(Entry),
    /// Every entry has a `when` and none holds: nobody approves ("none of 3 entries applies").
    NoneApplies { of: usize },
    /// Entry `entry`'s `when` can't be worked out from what was given: fetch `fields`. Lorefile stops
    /// here and never tries a later entry, which could name a lesser approver.
    Unknown { entry: usize, of: usize, when: String, fields: Vec<String> },
}

/// An entry's `when`, trimmed; an empty one counts as none.
fn when_of(a: &Approval) -> Option<&str> {
    a.when.as_deref().map(str::trim).filter(|w| !w.is_empty())
}

/// The word `nobody`, in any capitals, with spaces around it.
pub fn is_nobody(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(NOBODY)
}

/// The entry that applies (spec A3, option A): the first whose `when` holds. An entry with no
/// `when` (or an empty one) always holds, so it means "otherwise". `eval` works out one `when`
/// against the action's inputs: `Ok(true)` or `Ok(false)`, or `Err` with the names of the fields
/// it needs and wasn't given (empty when it can't say). A `when` that can't be worked out stops
/// the pick there: the answer is unknown, and no later entry is tried.
///
/// The shop's refund, `amount < 50` → nobody, `amount <= 500` → Store manager, then Owner: 300
/// picks entry 2 of 3, the Store manager.
pub fn pick<F>(list: &[Approval], mut eval: F) -> Pick
where
    F: FnMut(&str) -> Result<bool, Vec<String>>,
{
    if list.is_empty() {
        return Pick::NoList;
    }
    let of = list.len();
    for (i, a) in list.iter().enumerate() {
        let when = when_of(a);
        let holds = match when {
            None => true,
            Some(w) => match eval(w) {
                Ok(h) => h,
                Err(fields) => {
                    let mut once: Vec<String> = Vec::new();
                    for f in fields.into_iter().map(|f| f.trim().to_string()).filter(|f| !f.is_empty()) {
                        if !once.contains(&f) {
                            once.push(f);
                        }
                    }
                    return Pick::Unknown { entry: i + 1, of, when: w.to_string(), fields: once };
                }
            },
        };
        if holds {
            let text = if of == 1 && when.is_none() { Approval::words(list) } else { a.names().join(" and ") };
            return Pick::Applies(Entry { number: i + 1, of, by: a.names(), when: when.map(str::to_string), text });
        }
    }
    Pick::NoneApplies { of }
}

// ---------------------------------------------------------------------------------------------
// The answer's fields (spec A4)
// ---------------------------------------------------------------------------------------------

/// The check's `approval` field (spec A4): `{ by[], entry, of, when }`. `by` is empty when nobody
/// approves; `entry` is `null` when no entry applies; `when` is `null` for "otherwise". The four
/// keys are always there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalAnswer {
    pub by: Vec<String>,
    pub entry: Option<usize>,
    pub of: usize,
    pub when: Option<String>,
}

impl Pick {
    /// The answer field `requires_approval_from`: the name that applies, or names joined with
    /// " and ", or nothing (nobody, no entry applies, no list, or unknown). One entry with no `when`
    /// keeps its `by` as written, byte for byte.
    pub fn requires_approval_from(&self) -> String {
        match self {
            Pick::Applies(e) => e.text.clone(),
            _ => String::new(),
        }
    }

    /// The answer field `approval`. `None` when the action has no `approvals:` (format 4 had no such
    /// field either), and when the pick is unknown: the verdict is unknown then, and its reason
    /// (`unknown_reason`) names the entry and the fields.
    pub fn answer(&self) -> Option<ApprovalAnswer> {
        match self {
            Pick::Applies(e) => Some(ApprovalAnswer { by: e.by.clone(), entry: Some(e.number), of: e.of, when: e.when.clone() }),
            Pick::NoneApplies { of } => Some(ApprovalAnswer { by: Vec::new(), entry: None, of: *of, when: None }),
            Pick::NoList | Pick::Unknown { .. } => None,
        }
    }

    /// Where the answer came from, as the check's approver line says it in brackets: "entry 2 of 3:
    /// amount <= 500", "entry 3 of 3: otherwise", "always" (one entry with no `when`), "none of 3
    /// entries applies", "entry 2 of 3 could not be worked out", "no approvals".
    #[cfg_attr(not(test), allow(dead_code))] // A2's approver line, for a later screen; read by the tests
    pub fn place(&self) -> String {
        match self {
            Pick::NoList => "no approvals".into(),
            Pick::Applies(e) if e.of == 1 && e.when.is_none() => "always".into(),
            Pick::Applies(e) => format!("entry {} of {}: {}", e.number, e.of, e.when.as_deref().unwrap_or("otherwise")),
            Pick::NoneApplies { of: 1 } => "its one entry does not apply".into(),
            Pick::NoneApplies { of } => format!("none of {} entries applies", of),
            Pick::Unknown { entry, of, .. } => format!("entry {} of {} could not be worked out", entry, of),
        }
    }

    /// The approver line: "Store manager (entry 2 of 3: amount <= 500)", "nobody (entry 1 of 3:
    /// amount < 50)", "nobody (none of 3 entries applies)", "unknown (entry 2 of 3 could not be
    /// worked out)".
    #[cfg_attr(not(test), allow(dead_code))] // A2's approver line, for a later screen; read by the tests
    pub fn words(&self) -> String {
        let who = match self {
            Pick::Unknown { .. } => "unknown".to_string(),
            p if p.requires_approval_from().is_empty() => NOBODY.to_string(),
            p => p.requires_approval_from(),
        };
        format!("{} ({})", who, self.place())
    }

    /// Why the verdict is unknown, when the pick is: "refund_order's approver could not be worked
    /// out: entry 2 of 3 (`order.total <= 500`) reads `order.total`, which was not given. Fetch it
    /// with your own connector and pass it inline. No later entry is used in its place."
    #[cfg_attr(not(test), allow(dead_code))] // the check asks `unknown_reason_given`; read by the tests
    pub fn unknown_reason(&self, action: &str) -> Option<String> {
        self.unknown_reason_given(action, &[])
    }

    /// `unknown_reason`, knowing which of the action's inputs may be left out (`optional`): when
    /// every name the `when` wanted is one of them, the reason says so, and says that a guardrail
    /// reads it as null while an approver's `when` never does (0.4.0 review, N6), so the two lines
    /// of the answer agree.
    pub fn unknown_reason_given(&self, action: &str, optional: &[String]) -> Option<String> {
        let Pick::Unknown { entry, of, when, fields } = self else { return None };
        let quoted: Vec<String> = fields.iter().map(|f| format!("`{}`", f)).collect();
        let left_out = !fields.is_empty() && fields.iter().all(|f| optional.iter().any(|o| o == f));
        let (why, fetch) = match quoted.len() {
            // an `app(…)` the `when` calls is the app's to give, or to put right: no field helps
            0 => match app_in_when(when) {
                Some(why) => why,
                None => ("could not be evaluated with what was given".to_string(), "Pass the fields it reads inline".to_string()),
            },
            1 if left_out => (format!("reads {}, an optional input that was not given", quoted[0]), "A guardrail reads a missing optional input as null, but an approver's `when` never does, so a lesser approver is never named: pass it inline".to_string()),
            _ if left_out => (format!("reads {}, optional inputs that were not given", and_list(&quoted)), "A guardrail reads a missing optional input as null, but an approver's `when` never does, so a lesser approver is never named: pass them inline".to_string()),
            1 => (format!("reads {}, which was not given", quoted[0]), "Fetch it with your own connector and pass it inline".to_string()),
            _ => (format!("reads {}, which were not given", and_list(&quoted)), "Fetch them with your own connector and pass them inline".to_string()),
        };
        Some(format!("{}'s approver could not be worked out: entry {} of {} (`{}`) {}. {}. No later entry is used in its place.", action, entry, of, when, why, fetch))
    }
}

/// Why a `when` that calls `app(…)` could not be worked out, and what fixes it: a function this copy of
/// Lorefile wasn't given, or one that gave no value. `None` for a `when` that calls none.
fn app_in_when(when: &str) -> Option<(String, String)> {
    let names: Vec<String> = crate::rules::compile(when).ok().map(|p| crate::rules::app_calls(&p)).unwrap_or_default().into_iter().flatten().collect();
    let given = crate::rules::app_function_names();
    let call = |n: &str| format!("app(\"{}\")", n);
    if let Some(n) = names.iter().find(|n| !given.contains(n)) {
        return Some((format!("reads {}, which this copy of Lorefile wasn't given", call(n)), "The app that runs Lorefile must give it; fetching data won't help".to_string()));
    }
    let first = names.first()?;
    Some((format!("reads {}, which gave no value", call(first)), "That is the app's function to put right, not the data: check again when it answers".to_string()))
}

// ---------------------------------------------------------------------------------------------
// The caller check (spec A5, A6, amendment M1)
// ---------------------------------------------------------------------------------------------

/// How the check knows who is asking (spec A6, amendment M1, #42): `said` is the `caller` argument,
/// taken as said (stdio, the CLI, the agent token); `connection` is a name a person bound to the
/// connection, which the agent can't change (an OAuth connection's "Acts as", `lorefile mcp --as`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KnownBy {
    Said,
    Connection,
}

impl KnownBy {
    /// Its word in the answer: one of `KNOWN_BY`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn word(self) -> &'static str {
        match self {
            KnownBy::Said => KNOWN_BY[0],
            KnownBy::Connection => KNOWN_BY[1],
        }
    }
}

/// The check's `caller` field (spec A4): `{ name, known_by, allowed }`, and for a caller the host
/// verified (#73) `verified_by` and `verified_at`, after them. `known_by` stays one of `KNOWN_BY`: a
/// verified caller is a name bound to the connection (`connection`); the word `host` waits for 0.5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CallerAnswer {
    pub name: String,
    pub known_by: KnownBy,
    pub allowed: bool,
    /// Who verified the caller (`lorefile::Verified::verified_by`): a plain label the host chose.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
    /// When the host verified it, RFC 3339 in UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
}

impl CallerAnswer {
    /// The check's caller line: "support-agent may call this action (as said)", "support-agent may
    /// not call this action (the name a person gave this connection)".
    pub fn words(&self) -> String {
        let how = match (self.known_by, &self.verified_by) {
            (KnownBy::Said, _) => "as said".to_string(),
            (KnownBy::Connection, Some(verified_by)) => format!("verified by {}", verified_by),
            (KnownBy::Connection, None) => "the name a person gave this connection".to_string(),
        };
        format!("{} {} this action ({})", self.name, if self.allowed { "may call" } else { "may not call" }, how)
    }
}

/// What the caller check adds to a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Nothing stops this caller.
    Pass,
    /// This caller may not ask, or no agent may.
    Fail,
    /// The action is limited and nobody said who is asking.
    Unknown,
}

impl Verdict {
    /// "pass", "fail" or "unknown", as a check's verdict says it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
            Verdict::Unknown => "unknown",
        }
    }
}

/// The caller check's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerCheck {
    pub verdict: Verdict,
    /// The answer's `caller` field; `None` when nobody said who is asking.
    pub caller: Option<CallerAnswer>,
    /// Why it fails or is unknown, in the spec's words.
    pub reason: Option<String>,
    /// A `caller` argument the connection's bound name overrode: `caller "billing-agent" ignored:
    /// this connection is support-agent`; or one a connection with no name may not give: `caller
    /// "support-agent" ignored. This connection acts as no caller: …`.
    pub note: Option<String>,
    /// No agent may do it (`may_be_called_by: [nobody]` on the action, or on a function its `does:`
    /// picks): a person does it by hand. The word agents know for it is "never".
    pub never: bool,
}

/// Two caller names are one when they match without regard to capitals or spaces (spec A5):
/// "Support Agent" and "supportagent", " SUPPORT-agent " and "support-agent".
pub fn same_name(a: &str, b: &str) -> bool {
    let key = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    key(a) == key(b)
}

/// "Acts as", as a person types it (#42): trimmed; empty is none; `nobody` and anything
/// `caller_name_ok` refuses is an error in one sentence. The name needn't be on any list yet: a
/// person may bind first and write the action later.
pub fn acts_as(text: &str) -> Result<Option<String>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if is_nobody(t) {
        return Err("`nobody` means no agent at all. Leave \"Acts as\" empty for a connection that acts as no caller.".into());
    }
    caller_name_ok(t)?;
    Ok(Some(t.to_string()))
}

/// `--as`, as `lorefile mcp` and `lorefile token add` take it: `acts_as`, with the command line's
/// words for `nobody` (the page's say to leave a field empty).
pub fn acts_as_flag(text: &str) -> Result<Option<String>, String> {
    if is_nobody(text.trim()) {
        return Err(NOBODY_AS_FLAG.into());
    }
    acts_as(text)
}

/// What `--as nobody` is told.
pub const NOBODY_AS_FLAG: &str = "`nobody` means no agent at all. Leave out --as to act as no caller.";

/// A caller's name, as `set_callers` takes it (spec A5: it follows the rule for an owner's name, and
/// an agent's name is what it is): at most 60 characters of letters, digits, spaces and `. - ' _ &
/// /`, never an address.
pub fn caller_name_ok(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.contains('@') {
        return Err(format!("`{}` is an address. A caller is an agent's name, as the agent says it (\"support-agent\")", n));
    }
    if n.chars().count() > 60 {
        return Err("a caller's name is at most 60 characters".into());
    }
    if !n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\'' | '_' | '&' | '/')) {
        return Err(format!("`{}`: a caller's name uses letters, digits, spaces and . - ' _ & / only", n));
    }
    Ok(())
}

/// A `may_be_called_by` that says no agent may do it: it holds `nobody`. `[nobody]` beside a name
/// is E040; until it is fixed, `nobody` wins.
pub fn never(may_be_called_by: &[String]) -> bool {
    may_be_called_by.iter().any(|n| is_nobody(n))
}

/// A caller list as the messages write it: "[support-agent, billing-agent]".
fn listed(list: &[String]) -> String {
    format!("[{}]", list.iter().map(|n| n.trim()).collect::<Vec<_>>().join(", "))
}

/// Who is asking, and whether they may (spec A5, A6, amendment M1).
///
/// - `functions` are the functions the action's `does:` can pick whose list format 5 honours (the
///   caller must be in every list given, the action's and each function's). A format 4 space on
///   disk passes none: a function's list changes a verdict only once the space is format 5 (E4).
/// - `said` is the `caller` argument; `connection` is a name a person bound to the connection (an
///   OAuth connection's "Acts as", `lorefile mcp --as`). A bound name wins over a different
///   `caller` argument, with a note. Empty text counts as not given.
/// - `unnamed` is set for a connection a person approved without a name (#42): its `caller` is never
///   taken, with a note, and the words end the fail's reason and the note.
/// - `[nobody]` fails whoever asks. No list anywhere: any caller, echoed. A limited action with no
///   caller is unknown, or fails for a connection with no name. A caller not in a list fails.
pub fn check_caller(action: &ActionDef, functions: &[&FunctionDef], said: Option<&str>, connection: Option<&str>, unnamed: Option<&str>) -> CallerCheck {
    let given = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (said, connection, unnamed) = (given(said), given(connection), given(unnamed));
    let mut note = None;
    let who: Option<(String, KnownBy)> = match (connection, said) {
        (Some(c), s) => {
            if let Some(s) = s.filter(|s| !same_name(s, &c)) {
                note = Some(format!("caller \"{}\" ignored: this connection is {}", s, c));
            }
            Some((c, KnownBy::Connection))
        }
        (None, Some(s)) => match &unnamed {
            // a connection a person gave no name is never taken at its word
            Some(u) => {
                note = Some(format!("caller \"{}\" ignored. {}", s, u));
                None
            }
            None => Some((s, KnownBy::Said)),
        },
        (None, None) => None,
    };
    let answer = |allowed: bool| who.as_ref().map(|(name, known_by)| CallerAnswer { name: name.clone(), known_by: *known_by, allowed, verified_by: None, verified_at: None });
    let done = |verdict: Verdict, allowed: bool, reason: Option<String>, never: bool| CallerCheck { verdict, caller: answer(allowed), reason, note: note.clone(), never };

    // no agent may do it, whoever asks
    if never(&action.may_be_called_by) {
        return done(Verdict::Fail, false, Some(format!("{} is never done by an agent: its may_be_called_by is [nobody]. A person does it by hand.", action.name)), true);
    }
    if let Some(f) = functions.iter().find(|f| never(&f.may_be_called_by)) {
        return done(Verdict::Fail, false, Some(format!("{} does {}, which no agent may call: its may_be_called_by is [nobody]. A person does it by hand.", action.name, f.name)), true);
    }
    let limits: Vec<&FunctionDef> = functions.iter().copied().filter(|f| !f.may_be_called_by.is_empty()).collect();
    if action.may_be_called_by.is_empty() && limits.is_empty() {
        return done(Verdict::Pass, true, None, false);
    }
    let Some((name, _)) = &who else {
        let mut parts: Vec<String> = Vec::new();
        if !action.may_be_called_by.is_empty() {
            parts.push(format!("{} is limited to {}", action.name, listed(&action.may_be_called_by)));
        }
        for f in &limits {
            if parts.is_empty() {
                parts.push(format!("{} does {}, which is limited to {}", action.name, f.name, listed(&f.may_be_called_by)));
            } else {
                parts.push(format!("{}, which it does, to {}", f.name, listed(&f.may_be_called_by)));
            }
        }
        // nothing the agent can pass helps a connection with no name: it fails, and says who can fix it
        if let Some(u) = &unnamed {
            return done(Verdict::Fail, false, Some(format!("{}. {}", parts.join(", and "), u)), false);
        }
        return done(Verdict::Unknown, false, Some(format!("{}. Say who is asking: pass `caller`.", parts.join(", and "))), false);
    };
    if !action.may_be_called_by.is_empty() && !action.may_be_called_by.iter().any(|n| same_name(n, name)) {
        return done(Verdict::Fail, false, Some(format!("{} is not in may_be_called_by {}", name, listed(&action.may_be_called_by))), false);
    }
    if let Some(f) = limits.iter().find(|f| !f.may_be_called_by.iter().any(|n| same_name(n, name))) {
        return done(Verdict::Fail, false, Some(format!("{} is not in may_be_called_by {} on {}, the function {} does", name, listed(&f.may_be_called_by), f.name, action.name)), false);
    }
    done(Verdict::Pass, true, None, false)
}

// ---------------------------------------------------------------------------------------------
// What a check adds (build step 8)
// ---------------------------------------------------------------------------------------------

/// Who is asking, as a check is told (spec A5, A6, amendment M1, #42): the `caller` argument (stdio,
/// the CLI's `--caller`, the agent token: taken as said), and a name a person bound to the
/// connection (an OAuth connection's "Acts as", `lorefile mcp --as`), which the agent can't change.
#[derive(Debug, Clone, Default)]
pub struct Asker {
    pub said: Option<String>,
    pub connection: Option<String>,
    /// Set for a connection a person approved without a caller name: `said` is not taken for it.
    /// The words say what it is and where a person names it; they end the fail's reason and the note.
    pub unnamed: Option<String>,
    /// Set when the host verified `connection` (#73: `lorefile::Inputs::verified`, a server's
    /// `identify` hook): who verified it and when, said in the answer beside the name.
    pub verified: Option<HostVerified>,
}

/// Who verified a caller and when (#73): `verified_by` is a plain label the host chose
/// (`acme-sign-in`), never a token Lorefile checks; the time is RFC 3339 in UTC. The name itself
/// is the connection's (`Asker::connection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostVerified {
    pub verified_by: String,
    pub at: String,
}

/// What a check adds for who approves and who may ask: the entry that applies, and the caller
/// check against the action's list and, in a space that is format 5 on disk, the list of each
/// function its `does:` picks.
#[derive(Debug, Clone)]
pub struct Gate {
    pub pick: Pick,
    pub caller: CallerCheck,
    /// The action's inputs that may be left out (`Client?`): what the unknown reason says of one a
    /// `when` wanted.
    pub optional: Vec<String>,
}

impl Gate {
    /// Why the gate alone stops the check (a caller that may not ask, or no agent may): `None`
    /// when it doesn't.
    pub fn fails(&self) -> Option<&str> {
        (self.caller.verdict == Verdict::Fail).then_some(self.caller.reason.as_deref().unwrap_or_default())
    }

    /// Why the gate alone leaves the check unknown, each a sentence: nobody said who is asking on a
    /// limited action, or the approver's `when` could not be worked out.
    pub fn unknowns(&self, action: &str) -> Vec<String> {
        let mut out = Vec::new();
        if self.caller.verdict == Verdict::Unknown {
            out.extend(self.caller.reason.clone());
        }
        out.extend(self.pick.unknown_reason_given(action, &self.optional));
        out
    }
}

/// The functions an action's `does:` picks for one set of inputs (spec A5): the first step whose
/// `when` holds (a step with no `when` always holds). A `when` that can't be worked out takes that
/// step's function and every later one's, so a caller must be in each list that might apply.
pub fn picked_functions<'o, F>(functions: &'o indexmap::IndexMap<String, FunctionDef>, action: &ActionDef, mut eval: F) -> Vec<&'o FunctionDef>
where
    F: FnMut(&str) -> Result<bool, Vec<String>>,
{
    let steps = action.does_steps().unwrap_or_default();
    let mut names: Vec<&str> = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let when = s.when.trim();
        match if when.is_empty() { Ok(true) } else { eval(when) } {
            Ok(true) => {
                names.push(&s.function);
                break;
            }
            Ok(false) => {}
            Err(_) => {
                names.extend(steps[i..].iter().map(|s| s.function.as_str()));
                break;
            }
        }
    }
    let mut out: Vec<&FunctionDef> = Vec::new();
    for n in names {
        if let Some(f) = functions.get(n) {
            if !out.iter().any(|o| o.name == f.name) {
                out.push(f);
            }
        }
    }
    out
}

/// Who approves and who may ask, for one check. `eval` works out a `when` against the inputs (an
/// approval's, and a `does:` step's). `format_5_on_disk` is true only for a space that is format 5
/// on disk: there a function's own `may_be_called_by` limits the caller too (spec A5, E4). A format
/// 4 space read in memory keeps its old verdict, and its old answer: its one approver is its text as
/// written, the word `Nobody` too, as 0.3.x answered it (0.4.0 review, E7).
pub fn gate<F>(functions: &indexmap::IndexMap<String, FunctionDef>, action: &ActionDef, who: &Asker, format_5_on_disk: bool, mut eval: F) -> Gate
where
    F: FnMut(&str) -> Result<bool, Vec<String>>,
{
    let mut pick = pick(&action.approvals, &mut eval);
    if !format_5_on_disk {
        if let Pick::Applies(e) = &mut pick {
            if e.of == 1 && e.when.is_none() {
                e.text = Approval::words_for_format_4(&action.approvals, action.file.starts_with("uses/pack-"));
            }
        }
    }
    let picked = if format_5_on_disk { picked_functions(functions, action, &mut eval) } else { Vec::new() };
    let mut caller = check_caller(action, &picked, who.said.as_deref(), who.connection.as_deref(), who.unnamed.as_deref());
    // a caller the host verified (#73): the connection's name, with who verified it and when
    if let (Some(v), Some(c)) = (&who.verified, caller.caller.as_mut()) {
        if c.known_by == KnownBy::Connection {
            c.verified_by = Some(v.verified_by.clone());
            c.verified_at = Some(v.at.clone());
        }
    }
    let optional = action.inputs.iter().filter(|(_, w)| crate::schema::InputSpec::parse(w).optional).map(|(n, _)| n.clone()).collect();
    Gate { pick, caller, optional }
}

/// The check's approver line as the CLI prints it, from the answer's two fields: "approval: Store
/// manager" for one entry with no `when`; "approval: Store manager (entry 2 of 3: amount <= 500)";
/// "approval: nobody (none of 3 entries applies)", and "approval: nobody (its one entry does not
/// apply)" when a list of one entry with a `when` doesn't hold (spec A3: the answer says so; 0.4.0
/// review, N7). `None` when there is nothing to say: no approvals, or one entry that names no one.
#[cfg_attr(not(test), allow(dead_code))] // for `main.rs`'s check (the lead wires it); read by the tests
pub fn approval_line(requires_approval_from: &str, approval: Option<&ApprovalAnswer>) -> Option<String> {
    let who = if requires_approval_from.is_empty() { NOBODY.to_string() } else { requires_approval_from.to_string() };
    match approval {
        Some(a) if a.of > 1 || a.when.is_some() || a.entry.is_none() => {
            let at = match (a.entry, a.of) {
                (Some(n), of) => format!("entry {} of {}: {}", n, of, a.when.as_deref().unwrap_or("otherwise")),
                (None, 1) => "its one entry does not apply".to_string(),
                (None, of) => format!("none of {} entries applies", of),
            };
            Some(format!("approval: {} ({})", who, at))
        }
        _ if !requires_approval_from.is_empty() => Some(format!("approval: {}", requires_approval_from)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// The words (spec A7, A8)
// ---------------------------------------------------------------------------------------------

/// One entry in words: "Store manager when amount <= 500", "Owner otherwise", "nobody when amount
/// < 50", "Deal Desk and VP Sales when deal.value > 250000".
pub fn entry_words(a: &Approval) -> String {
    let names = a.names();
    let who = if names.is_empty() { NOBODY.to_string() } else { names.join(" and ") };
    match when_of(a) {
        Some(w) => format!("{} when {}", who, w),
        None => format!("{} otherwise", who),
    }
}

/// The fields an action's `when`s read, once each in the order written: `amount`, `deal.value`.
fn when_fields(list: &[Approval]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in list.iter().filter_map(when_of) {
        let Ok(p) = crate::rules::compile(w) else { continue };
        let fields = crate::rules::field_reads(&p);
        for v in crate::rules::variables_of(&p) {
            let off: Vec<String> = fields.iter().filter(|(n, _)| *n == v).map(|(n, f)| format!("{}.{}", n, f)).collect();
            for f in if off.is_empty() { vec![v] } else { off } {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// Who approves, as `summary` says it (spec A8, M7): one entry with no `when` is its `by` as
/// written ("Store manager"), as format 4 said it; a list that picks by its inputs names who may
/// approve and what decides it, "nobody, Store manager or Owner, by amount" ("refund_order
/// (approval by amount)"); nothing when nobody ever approves.
pub fn summary_words(action: &ActionDef) -> String {
    let list = &action.approvals;
    if let [one] = list.as_slice() {
        if when_of(one).is_none() {
            // as the loader worked it out: a format 4 space read in memory says `Nobody` as 0.3.x
            // did (`Approval::words_as_written`, 0.4.0 review E7)
            return if action.requires_approval_from.is_empty() { Approval::words(list) } else { action.requires_approval_from.clone() };
        }
    }
    if list.iter().all(|a| a.names().is_empty()) {
        return String::new();
    }
    let mut who: Vec<String> = Vec::new();
    for a in list {
        let n = if a.names().is_empty() { NOBODY.to_string() } else { a.names().join(" and ") };
        if !who.contains(&n) {
            who.push(n);
        }
    }
    if list.iter().all(|a| when_of(a).is_some()) && !who.iter().any(|w| w == NOBODY) {
        who.push(NOBODY.to_string());
    }
    let who = match who.as_slice() {
        [rest @ .., last] if !rest.is_empty() => format!("{} or {}", rest.join(", "), last),
        _ => who.join(""),
    };
    match when_fields(list).as_slice() {
        [] => who,
        fields => format!("{}, by {}", who, and_list(fields)),
    }
}

/// `describe(action)`'s `approvals` (spec A8): each entry as written (`when`, and `by` as a name or
/// a list), with its words: "Store manager when amount <= 500", "Owner otherwise".
pub fn describe_entries(list: &[Approval]) -> serde_json::Value {
    serde_json::Value::Array(
        list.iter()
            .map(|a| {
                let mut j = serde_json::to_value(a).unwrap_or(serde_json::Value::Null);
                j["words"] = serde_json::Value::String(entry_words(a));
                j
            })
            .collect(),
    )
}

/// What agents may do with an action, in the three words they know (spec A7), before any check:
/// "never: no agent may do it; a person does it by hand", "run: no one approves", "ask first: Store
/// manager", or by its inputs, "run when amount < 50; ask first: Store manager when amount <= 500;
/// ask first: Owner otherwise".
pub fn agents_words(action: &ActionDef) -> String {
    if never(&action.may_be_called_by) {
        return "never: no agent may do it (may_be_called_by: [nobody]); a person does it by hand".into();
    }
    let list = &action.approvals;
    let one = |a: &Approval| -> String {
        let names = a.names();
        if names.is_empty() { "run".to_string() } else { format!("ask first: {}", names.join(" and ")) }
    };
    match list.as_slice() {
        [] => "run: no one approves".into(),
        [a] if when_of(a).is_none() && a.names().is_empty() => "run: no one approves".into(),
        [a] if when_of(a).is_none() => format!("ask first: {}", Approval::words(list)),
        many => {
            let mut parts: Vec<String> = many
                .iter()
                .map(|a| match when_of(a) {
                    Some(w) => format!("{} when {}", one(a), w),
                    None => format!("{} otherwise", one(a)),
                })
                .collect();
            if many.iter().all(|a| when_of(a).is_some()) {
                parts.push("run otherwise".into());
            }
            parts.join("; ")
        }
    }
}

/// The three words agents already know (spec A7). No key holds them: they are read from
/// `approvals:` and `may_be_called_by: [nobody]`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))] // A7's word for one check; describe and the page say it before any check (`agents_words`)
pub enum Word {
    /// No approver applies.
    Run,
    /// An approver applies: who, as `requires_approval_from` says it.
    AskFirst(String),
    /// `may_be_called_by: [nobody]`: no agent may do it.
    Never,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Word {
    /// "run", "ask_first" or "never", as the landscape comparison wrote them.
    pub fn key(&self) -> &'static str {
        match self {
            Word::Run => "run",
            Word::AskFirst(_) => "ask_first",
            Word::Never => "never",
        }
    }

    /// "run", "ask first: Store manager", "never".
    pub fn text(&self) -> String {
        match self {
            Word::Run => "run".into(),
            Word::AskFirst(who) => format!("ask first: {}", who),
            Word::Never => "never".into(),
        }
    }
}

/// The word for one check (spec A7): never when no agent may do it (`CallerCheck::never`, or
/// `never(&action.may_be_called_by)`), ask first when an approver applies, run when none does.
/// `None` when who approves can't be worked out. Say "run" only when the check itself passes.
#[cfg_attr(not(test), allow(dead_code))]
pub fn word(never: bool, pick: &Pick) -> Option<Word> {
    if never {
        return Some(Word::Never);
    }
    match pick {
        Pick::Unknown { .. } => None,
        p => {
            let who = p.requires_approval_from();
            Some(if who.is_empty() { Word::Run } else { Word::AskFirst(who) })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The checks for `validate` (E040, W159, W160)
// ---------------------------------------------------------------------------------------------

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last),
    }
}

/// A name that reads as an agent's: a word "agent" or "bot" in it ("support-agent", "RefundBot",
/// "Slack bot"), or a last word ending in "agent" ("supportagent"). "Talbot" is a person.
fn names_an_agent(name: &str) -> bool {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut after_small = false;
    for c in name.chars() {
        // a word ends at anything not a letter or digit, and where a capital follows a small letter
        if (!c.is_alphanumeric() || (c.is_uppercase() && after_small)) && !word.is_empty() {
            words.push(std::mem::take(&mut word).to_lowercase());
        }
        if c.is_alphanumeric() {
            word.push(c);
        }
        after_small = c.is_lowercase();
    }
    if !word.is_empty() {
        words.push(word.to_lowercase());
    }
    words.iter().any(|w| matches!(w.as_str(), "agent" | "agents" | "bot" | "bots")) || words.last().is_some_and(|w| w.ends_with("agent"))
}

/// The lines for one `may_be_called_by` list, an action's or a function's (`owner` is its name):
/// E040 for an empty name or `nobody` beside a name, W160 for an address.
pub fn caller_list_problems(owner: &str, list: &[String]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let names: Vec<&str> = list.iter().map(|n| n.trim()).collect();
    if names.iter().any(|n| n.is_empty()) {
        out.push(("E040", format!("`may_be_called_by` on {} has an empty name. Write each caller's name, or `[nobody]` for no agent.", owner)));
    }
    let others: Vec<&str> = names.iter().copied().filter(|n| !n.is_empty() && !is_nobody(n)).collect();
    if names.iter().any(|n| is_nobody(n)) && !others.is_empty() {
        out.push(("E040", format!("`may_be_called_by` on {} says `nobody` beside {}. `nobody` stands alone: it means no agent at all.", owner, others.join(", "))));
    }
    for n in others.iter().filter(|n| n.contains('@')) {
        out.push(("W160", format!("`may_be_called_by` on {} names an address ({}). A caller is an agent's name, as the agent says it (\"support-agent\").", owner, n)));
    }
    out
}

/// E040: `approvals:` or `may_be_called_by:` that can't work. A `when` that doesn't parse (or is
/// past a rule's length or depth) or reads something other than the action's inputs; an entry
/// with no `by`, or an empty name in it; `nobody` beside a name in `by` or in `may_be_called_by`;
/// more than 20 entries.
///
/// `inputs` are the action's input names. `reads` says which names a rule reads, each as written
/// (`amount`, `order.total`; the part before the first dot must be an input), or why it doesn't
/// parse.
pub fn e040<R>(action: &ActionDef, inputs: &[String], reads: R) -> Vec<(&'static str, String)>
where
    R: Fn(&str) -> Result<Vec<String>, String>,
{
    let mut out = Vec::new();
    let list = &action.approvals;
    if list.len() > MAX_ENTRIES {
        out.push(("E040", format!("{} has {} `approvals` entries; a list holds {} at most.", action.name, list.len(), MAX_ENTRIES)));
    }
    for (i, a) in list.iter().enumerate() {
        let at = format!("`approvals` entry {} on {}", i + 1, action.name);
        if let Some(w) = when_of(a) {
            match reads(w) {
                Err(e) => out.push(("E040", format!("{}: its `when` does not parse: {}", at, e))),
                Ok(names) => {
                    let mut stray: Vec<String> = Vec::new();
                    for n in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                        let head = n.split('.').next().unwrap_or(n);
                        let shown = format!("`{}`", n);
                        if !inputs.iter().any(|i| i == head) && !stray.contains(&shown) {
                            stray.push(shown);
                        }
                    }
                    if !stray.is_empty() {
                        let have = if inputs.is_empty() { "it has no inputs".to_string() } else { format!("its inputs are {}", inputs.join(", ")) };
                        out.push(("E040", format!("{} reads {}; {}.", at, and_list(&stray), have)));
                    }
                }
            }
        }
        let all = a.by.all();
        let names: Vec<&str> = all.iter().map(|n| n.trim()).collect();
        if names.iter().all(|n| n.is_empty()) {
            out.push(("E040", format!("{} has no `by`. Write who approves: a name, a list of names, or `nobody`.", at)));
            continue;
        }
        if names.iter().any(|n| n.is_empty()) {
            out.push(("E040", format!("{} has an empty name in `by`.", at)));
        }
        let others: Vec<&str> = names.iter().copied().filter(|n| !n.is_empty() && !is_nobody(n)).collect();
        if names.iter().any(|n| is_nobody(n)) && !others.is_empty() {
            out.push(("E040", format!("{} says `nobody` beside {} in `by`. `nobody` stands alone.", at, others.join(", "))));
        }
    }
    out.extend(caller_list_problems(&action.name, &action.may_be_called_by).into_iter().filter(|(code, _)| *code == "E040"));
    out
}

/// W159: an `approvals:` list that doesn't say what happens otherwise (its last entry has a
/// `when`, and none lacks one), or an entry that can never apply (it follows one with no `when`).
pub fn w159(action: &ActionDef) -> Vec<(&'static str, String)> {
    let list = &action.approvals;
    let mut out = Vec::new();
    match list.iter().position(|a| when_of(a).is_none()) {
        None if !list.is_empty() => out.push((
            "W159",
            format!("The last `approvals` entry on {} has a `when`, so the list doesn't say who approves otherwise; when no entry holds, nobody does. End it with an entry with no `when` (`by: nobody` if that is meant).", action.name),
        )),
        None => {}
        Some(k) => {
            for i in k + 1..list.len() {
                out.push(("W159", format!("`approvals` entry {} on {} can never apply: entry {} has no `when`, so it always applies first.", i + 1, action.name, k + 1)));
            }
        }
    }
    out
}

/// A word people write for "no one approves" that is not the kept word, so it reads as someone's
/// name: `none`, `n/a`, `no one` (and `no-one`, `noone`), in any capitals. W160 says to write
/// `nobody` (0.4.0 review, E7).
pub fn no_one_word(name: &str) -> bool {
    matches!(name.trim().to_ascii_lowercase().as_str(), "none" | "n/a" | "no one" | "no-one" | "noone")
}

/// W160: a `by` name that is a word for no one other than `nobody`, an address, an agent's name, or
/// reads as a sentence (`migrate::reads_as_sentence`, the test `migrate` lists it with); a
/// `may_be_called_by` name that is an address.
pub fn w160(action: &ActionDef) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let one = action.approvals.len() == 1;
    for (i, a) in action.approvals.iter().enumerate() {
        let at = if one { format!("`by` on {}", action.name) } else { format!("`by` in entry {} on {}", i + 1, action.name) };
        for n in a.by.all().iter().map(|n| n.trim()).filter(|n| !n.is_empty() && !is_nobody(n)) {
            if no_one_word(n) {
                out.push(("W160", format!("{} says `{}`, which reads as someone's name, so the check would name `{}` as the approver. Write `nobody` if no one approves.", at, n, n)));
            } else if n.contains('@') {
                out.push(("W160", format!("{} is an address ({}), not a name. Write the person or team who approves, as owners are written (\"Finance team\").", at, n)));
            } else if names_an_agent(n) {
                out.push(("W160", format!("{} names an agent ({}). An agent never approves: write the person or team who does.", at, n)));
            } else if crate::migrate::reads_as_sentence(n) {
                out.push(("W160", format!("{} reads as a sentence, not a name. Split it into entries with `when:` so the check can name the one that applies.", at)));
            }
        }
    }
    out.extend(caller_list_problems(&action.name, &action.may_be_called_by).into_iter().filter(|(code, _)| *code == "W160"));
    out
}

/// Every E040, W159 and W160 line for one action, in that order. A function's own
/// `may_be_called_by` is checked with `caller_list_problems`.
pub fn problems<R>(action: &ActionDef, inputs: &[String], reads: R) -> Vec<(&'static str, String)>
where
    R: Fn(&str) -> Result<Vec<String>, String>,
{
    let mut out = e040(action, inputs, reads);
    out.extend(w159(action));
    out.extend(w160(action));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexmap::IndexMap;
    use serde_json::{json, Value as Json};

    /// An `approvals:` list, as a file writes it.
    fn list(yaml: &str) -> Vec<Approval> {
        serde_yaml::from_str(yaml).unwrap()
    }

    /// The shop's refund: nobody under 50, the Store manager up to 500, the Owner above.
    fn shop() -> Vec<Approval> {
        list("- when: amount < 50\n  by: nobody\n- when: amount <= 500\n  by: Store manager\n- by: Owner\n")
    }

    /// An action, as a file writes it.
    fn action(yaml: &str) -> ActionDef {
        serde_yaml::from_str(yaml).unwrap()
    }

    fn refund(extra: &str) -> ActionDef {
        action(&format!("action: refund_order\ninputs:\n  order: Order\n  amount: number\n{}", extra))
    }

    fn function(name: &str, callers: &[&str]) -> FunctionDef {
        FunctionDef { name: name.into(), may_be_called_by: callers.iter().map(|c| c.to_string()).collect(), ..Default::default() }
    }

    /// Works out a `when` with the real rule language against these inputs, as the check will: the
    /// names it reads and wasn't given (`amount`, `order.total`) are the fields to fetch.
    fn given(inputs: Json) -> impl FnMut(&str) -> Result<bool, Vec<String>> {
        let vars: IndexMap<String, Json> = inputs.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        move |when| {
            let p = crate::rules::compile(when).map_err(|_| Vec::new())?;
            let mut missing: Vec<String> = crate::rules::variables_of(&p).into_iter().filter(|v| !vars.contains_key(v)).collect();
            for (n, f) in crate::rules::field_reads(&p) {
                if vars.get(&n).and_then(|o| o.as_object()).is_some_and(|o| !o.contains_key(&f)) {
                    missing.push(format!("{}.{}", n, f));
                }
            }
            if !missing.is_empty() {
                return Err(missing);
            }
            crate::rules::eval(&p, &vars).map_err(|_| Vec::new())
        }
    }

    /// The names a rule reads, as `validate` will say them: `order.total` where a field is read off
    /// a name, the bare name otherwise.
    fn reads(rule: &str) -> Result<Vec<String>, String> {
        let p = crate::rules::compile(rule)?;
        let fields = crate::rules::field_reads(&p);
        Ok(crate::rules::variables_of(&p)
            .into_iter()
            .flat_map(|v| {
                let off: Vec<String> = fields.iter().filter(|(n, _)| *n == v).map(|(n, f)| format!("{}.{}", n, f)).collect();
                if off.is_empty() { vec![v] } else { off }
            })
            .collect())
    }

    fn inputs_of(a: &ActionDef) -> Vec<String> {
        a.inputs.keys().cloned().collect()
    }

    fn codes(lines: &[(&'static str, String)]) -> Vec<&'static str> {
        lines.iter().map(|(c, _)| *c).collect()
    }

    // --- picking ---------------------------------------------------------------------------

    #[test]
    fn the_shops_three_tiers_name_nobody_the_store_manager_and_the_owner() {
        let tiers = shop();
        let p = pick(&tiers, given(json!({"amount": 30})));
        assert_eq!(p, Pick::Applies(Entry { number: 1, of: 3, by: vec![], when: Some("amount < 50".into()), text: String::new() }));
        assert_eq!(p.requires_approval_from(), "");
        assert_eq!(p.words(), "nobody (entry 1 of 3: amount < 50)");
        assert_eq!(serde_json::to_value(p.answer()).unwrap(), json!({"by": [], "entry": 1, "of": 3, "when": "amount < 50"}));

        let p = pick(&tiers, given(json!({"amount": 300})));
        assert_eq!(p.requires_approval_from(), "Store manager");
        assert_eq!(p.words(), "Store manager (entry 2 of 3: amount <= 500)");
        // the spec's answer, word for word (A4)
        assert_eq!(serde_json::to_value(p.answer()).unwrap(), json!({"by": ["Store manager"], "entry": 2, "of": 3, "when": "amount <= 500"}));

        let p = pick(&tiers, given(json!({"amount": 900})));
        assert_eq!(p.requires_approval_from(), "Owner");
        assert_eq!(p.place(), "entry 3 of 3: otherwise");
        assert_eq!(serde_json::to_value(p.answer()).unwrap(), json!({"by": ["Owner"], "entry": 3, "of": 3, "when": null}));
    }

    #[test]
    fn the_first_entry_that_holds_wins() {
        let l = list("- when: amount > 100\n  by: Owner\n- when: amount > 10\n  by: Store manager\n- by: Clerk\n");
        // 500 holds for entries 1 and 2: the first one applies
        let Pick::Applies(e) = pick(&l, given(json!({"amount": 500}))) else { panic!("an entry applies") };
        assert_eq!((e.number, e.by), (1, vec!["Owner".to_string()]));
        let Pick::Applies(e) = pick(&l, given(json!({"amount": 50}))) else { panic!("an entry applies") };
        assert_eq!((e.number, e.text.as_str()), (2, "Store manager"));
    }

    #[test]
    fn no_entry_holds_and_nobody_approves() {
        let l = list("- when: amount > 1000\n  by: Owner\n- when: amount > 500\n  by: Store manager\n- when: amount > 100\n  by: Shift lead\n");
        let p = pick(&l, given(json!({"amount": 20})));
        assert_eq!(p, Pick::NoneApplies { of: 3 });
        assert_eq!(p.requires_approval_from(), "");
        assert_eq!(p.place(), "none of 3 entries applies");
        assert_eq!(p.words(), "nobody (none of 3 entries applies)");
        assert_eq!(serde_json::to_value(p.answer()).unwrap(), json!({"by": [], "entry": null, "of": 3, "when": null}));
        assert_eq!(word(false, &p), Some(Word::Run));
        assert_eq!(pick(&l[..1], given(json!({"amount": 20}))).place(), "its one entry does not apply");
    }

    #[test]
    fn an_entry_after_an_otherwise_is_never_used() {
        let l = list("- by: Store manager\n- when: amount > 0\n  by: Owner\n");
        let mut asked = 0;
        let mut ev = given(json!({"amount": 900}));
        let p = pick(&l, |w| {
            asked += 1;
            ev(w)
        });
        let Pick::Applies(e) = p else { panic!("the otherwise applies") };
        assert_eq!((e.number, e.of, e.text.as_str(), e.when), (1, 2, "Store manager", None));
        assert_eq!(asked, 0, "no `when` after the otherwise is worked out");
    }

    #[test]
    fn an_empty_when_always_holds() {
        let l = list("- when: '  '\n  by: Owner\n- by: Clerk\n");
        let Pick::Applies(e) = pick(&l, |_| panic!("an empty `when` is never worked out")) else { panic!("entry 1 applies") };
        assert_eq!((e.number, e.when), (1, None));
    }

    #[test]
    fn unknown_stops_at_the_entry_and_names_the_fields() {
        let l = list("- when: amount < 50\n  by: nobody\n- when: order.total <= 500\n  by: Store manager\n- by: Owner\n");
        let mut asked: Vec<String> = Vec::new();
        let mut ev = given(json!({"amount": 300, "order": {"id": 1042}}));
        let p = pick(&l, |w| {
            asked.push(w.to_string());
            ev(w)
        });
        assert_eq!(p, Pick::Unknown { entry: 2, of: 3, when: "order.total <= 500".into(), fields: vec!["order.total".into()] });
        assert_eq!(asked, vec!["amount < 50", "order.total <= 500"], "entry 3 (the Owner) is never reached");
        assert_eq!(p.requires_approval_from(), "", "no lesser approver is named");
        assert_eq!(p.answer(), None);
        assert_eq!(word(false, &p), None);
        assert_eq!(p.words(), "unknown (entry 2 of 3 could not be worked out)");
        assert_eq!(
            p.unknown_reason("refund_order").unwrap(),
            "refund_order's approver could not be worked out: entry 2 of 3 (`order.total <= 500`) reads `order.total`, which was not given. Fetch it with your own connector and pass it inline. No later entry is used in its place."
        );
        // a missing input, the same way
        let p = pick(&shop(), given(json!({"order": {"id": 1042}})));
        assert_eq!(p, Pick::Unknown { entry: 1, of: 3, when: "amount < 50".into(), fields: vec!["amount".into()] });
        // several fields, said once each; and none named
        let p = pick(&l[1..2], |_| Err(vec!["order.total".into(), "order.total".into(), "amount".into()]));
        assert!(p.unknown_reason("refund_order").unwrap().contains("reads `order.total` and `amount`, which were not given. Fetch them"));
        let p = pick(&l[1..2], |_| Err(Vec::new()));
        assert!(p.unknown_reason("refund_order").unwrap().contains("could not be evaluated with what was given"));
        assert_eq!(pick(&shop(), given(json!({"amount": 30}))).unknown_reason("refund_order"), None);
    }

    #[test]
    fn one_entry_with_no_when_keeps_its_text_byte_for_byte() {
        let sentence = "Nobody under $50; Store manager up to $500; Owner above";
        let l = vec![Approval { when: None, by: crate::schema::OneOrMany::One(sentence.into()) }];
        let p = pick(&l, |_| panic!("no `when` to work out"));
        assert_eq!(p.requires_approval_from(), sentence);
        assert_eq!(p.place(), "always");
        assert_eq!(word(false, &p).unwrap().text(), format!("ask first: {}", sentence));
        // a list of names: each approves
        let p = pick(&list("- by: [Finance, Legal]\n"), |_| Ok(true));
        assert_eq!(p.requires_approval_from(), "Finance and Legal");
        assert_eq!(serde_json::to_value(p.answer()).unwrap(), json!({"by": ["Finance", "Legal"], "entry": 1, "of": 1, "when": null}));
        // `nobody` alone: nothing, and an empty `by`
        let p = pick(&list("- by: nobody\n"), |_| Ok(true));
        assert_eq!((p.requires_approval_from(), p.answer().unwrap().by), (String::new(), Vec::<String>::new()));
        assert_eq!(word(false, &p), Some(Word::Run));
    }

    #[test]
    fn no_approvals_is_no_entry_and_no_field() {
        let p = pick(&[], |_| panic!("nothing to work out"));
        assert_eq!(p, Pick::NoList);
        assert_eq!((p.requires_approval_from(), p.answer()), (String::new(), None));
        assert_eq!(p.words(), "nobody (no approvals)");
        assert_eq!(word(false, &p), Some(Word::Run));
    }

    // --- callers ---------------------------------------------------------------------------

    #[test]
    fn no_list_anywhere_lets_any_caller_and_echoes_it() {
        let a = refund("");
        let c = check_caller(&a, &[], Some("marketing-agent"), None, None);
        assert_eq!((c.verdict, c.reason, c.note, c.never), (Verdict::Pass, None, None, false));
        assert_eq!(serde_json::to_value(c.caller.unwrap()).unwrap(), json!({"name": "marketing-agent", "known_by": "said", "allowed": true}));
        let c = check_caller(&a, &[], None, None, None);
        assert_eq!((c.verdict, c.caller), (Verdict::Pass, None));
        // a function with no list limits nothing
        let f = function("issue_refund", &[]);
        assert_eq!(check_caller(&a, &[&f], None, None, None).verdict, Verdict::Pass);
    }

    #[test]
    fn a_limited_action_passes_the_right_caller_fails_the_wrong_one_and_is_unknown_with_none() {
        let a = refund("may_be_called_by: [support-agent]\n");
        let c = check_caller(&a, &[], Some("support-agent"), None, None);
        assert_eq!((c.verdict, c.reason.as_deref()), (Verdict::Pass, None));
        assert_eq!(c.caller.as_ref().unwrap().words(), "support-agent may call this action (as said)");

        let c = check_caller(&a, &[], Some("marketing-agent"), None, None);
        assert_eq!(c.verdict, Verdict::Fail);
        assert_eq!(c.reason.as_deref(), Some("marketing-agent is not in may_be_called_by [support-agent]"));
        assert_eq!(serde_json::to_value(c.caller.unwrap()).unwrap(), json!({"name": "marketing-agent", "known_by": "said", "allowed": false}));

        // no caller, and an empty one, alike
        for none in [None, Some("  ")] {
            let c = check_caller(&a, &[], none, None, None);
            assert_eq!(c.verdict, Verdict::Unknown);
            assert_eq!(c.reason.as_deref(), Some("refund_order is limited to [support-agent]. Say who is asking: pass `caller`."));
            assert_eq!(c.caller, None);
        }
    }

    #[test]
    fn nobody_means_no_agent_may_do_it() {
        let a = refund("may_be_called_by: [nobody]\n");
        for said in [Some("support-agent"), None] {
            let c = check_caller(&a, &[], said, None, None);
            assert_eq!((c.verdict, c.never), (Verdict::Fail, true));
            assert_eq!(c.reason.as_deref(), Some("refund_order is never done by an agent: its may_be_called_by is [nobody]. A person does it by hand."));
            assert_eq!(word(c.never, &pick(&shop(), given(json!({"amount": 30})))), Some(Word::Never));
        }
        assert!(never(&["Nobody ".to_string()]));
        assert!(!never(&["support-agent".to_string()]));
        // a function no agent may call makes the action "never" too
        let f = function("issue_refund", &["nobody"]);
        let c = check_caller(&refund(""), &[&f], Some("support-agent"), None, None);
        assert_eq!((c.verdict, c.never), (Verdict::Fail, true));
        assert_eq!(c.reason.as_deref(), Some("refund_order does issue_refund, which no agent may call: its may_be_called_by is [nobody]. A person does it by hand."));
    }

    #[test]
    fn a_caller_in_the_actions_list_and_not_the_functions_fails() {
        let a = refund("may_be_called_by: [support-agent, billing-agent]\n");
        let f = function("issue_refund", &["billing-agent"]);
        let c = check_caller(&a, &[&f], Some("support-agent"), None, None);
        assert_eq!(c.verdict, Verdict::Fail);
        assert_eq!(c.reason.as_deref(), Some("support-agent is not in may_be_called_by [billing-agent] on issue_refund, the function refund_order does"));
        assert_eq!(check_caller(&a, &[&f], Some("billing-agent"), None, None).verdict, Verdict::Pass);
        // in the function's and not the action's
        let c = check_caller(&refund("may_be_called_by: [support-agent]\n"), &[&f], Some("billing-agent"), None, None);
        assert_eq!(c.reason.as_deref(), Some("billing-agent is not in may_be_called_by [support-agent]"));
        // a format 4 space on disk passes no function: the action's list alone counts
        assert_eq!(check_caller(&a, &[], Some("support-agent"), None, None).verdict, Verdict::Pass);
    }

    #[test]
    fn a_functions_list_limits_the_action_with_no_caller() {
        let f = function("issue_refund", &["billing-agent"]);
        let c = check_caller(&refund(""), &[&f], None, None, None);
        assert_eq!(c.verdict, Verdict::Unknown);
        assert_eq!(c.reason.as_deref(), Some("refund_order does issue_refund, which is limited to [billing-agent]. Say who is asking: pass `caller`."));
        let c = check_caller(&refund("may_be_called_by: [support-agent]\n"), &[&f], None, None, None);
        assert_eq!(c.reason.as_deref(), Some("refund_order is limited to [support-agent], and issue_refund, which it does, to [billing-agent]. Say who is asking: pass `caller`."));
    }

    #[test]
    fn a_connections_name_wins_over_the_caller_argument_with_a_note() {
        let a = refund("may_be_called_by: [support-agent]\n");
        let c = check_caller(&a, &[], Some("support-agent"), Some("ChatGPT"), None);
        assert_eq!(c.verdict, Verdict::Fail);
        assert_eq!(serde_json::to_value(c.caller.as_ref().unwrap()).unwrap(), json!({"name": "ChatGPT", "known_by": "connection", "allowed": false}));
        assert_eq!(c.note.as_deref(), Some("caller \"support-agent\" ignored: this connection is ChatGPT"));
        assert_eq!(c.reason.as_deref(), Some("ChatGPT is not in may_be_called_by [support-agent]"));
        assert_eq!(c.caller.unwrap().words(), "ChatGPT may not call this action (the name a person gave this connection)");
        // a list that names the connection lets it in; the same name in other capitals is no note
        let a = refund("may_be_called_by: [chatgpt]\n");
        let c = check_caller(&a, &[], Some("Chat GPT"), Some("ChatGPT"), None);
        assert_eq!((c.verdict, c.note), (Verdict::Pass, None));
        // the connection's name alone is enough
        let c = check_caller(&a, &[], None, Some("ChatGPT"), None);
        assert_eq!((c.verdict, c.caller.unwrap().known_by.word()), (Verdict::Pass, "connection"));
    }

    /// What `oauth::UNNAMED` says; held here so this module needs nothing from `cli`.
    const UNNAMED: &str = "This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections.";

    #[test]
    fn a_connection_with_no_name_fails_a_limited_action_and_is_never_taken_at_its_word() {
        let a = refund("may_be_called_by: [support-agent]\n");
        let c = check_caller(&a, &[], Some("support-agent"), None, Some(UNNAMED));
        assert_eq!((c.verdict, c.never), (Verdict::Fail, false));
        assert_eq!(c.caller, None, "nobody Lorefile can name is asking");
        assert_eq!(c.reason.as_deref(), Some("refund_order is limited to [support-agent]. This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections."));
        assert_eq!(c.note.as_deref(), Some("caller \"support-agent\" ignored. This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections."));
        // with no `caller` at all: the same fail, and no note
        let c = check_caller(&a, &[], None, None, Some(UNNAMED));
        assert_eq!((c.verdict, c.caller, c.note), (Verdict::Fail, None, None));
        assert!(c.reason.unwrap().ends_with(UNNAMED));
        // a name a person bound wins: `unnamed` only matters when there is none
        let c = check_caller(&a, &[], Some("billing-agent"), Some("support-agent"), Some(UNNAMED));
        assert_eq!((c.verdict, c.note.as_deref()), (Verdict::Pass, Some("caller \"billing-agent\" ignored: this connection is support-agent")));
        assert_eq!(c.caller.unwrap().words(), "support-agent may call this action (the name a person gave this connection)");
    }

    #[test]
    fn a_connection_with_no_name_passes_an_action_with_no_limit_and_answers_no_caller() {
        let a = refund("");
        let c = check_caller(&a, &[], Some("support-agent"), None, Some(UNNAMED));
        assert_eq!((c.verdict, c.caller, c.reason, c.never), (Verdict::Pass, None, None, false));
        assert_eq!(c.note.as_deref(), Some("caller \"support-agent\" ignored. This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections."));
        let c = check_caller(&a, &[], None, None, Some(UNNAMED));
        assert_eq!((c.verdict, c.caller, c.note), (Verdict::Pass, None, None));
        // a function with no list limits nothing
        let f = function("issue_refund", &[]);
        assert_eq!(check_caller(&a, &[&f], Some("x"), None, Some(UNNAMED)).verdict, Verdict::Pass);
    }

    #[test]
    fn nobody_still_fails_first_for_a_connection_with_no_name() {
        let c = check_caller(&refund("may_be_called_by: [nobody]\n"), &[], Some("support-agent"), None, Some(UNNAMED));
        assert_eq!((c.verdict, c.never), (Verdict::Fail, true));
        assert_eq!(c.reason.as_deref(), Some("refund_order is never done by an agent: its may_be_called_by is [nobody]. A person does it by hand."));
        let f = function("issue_refund", &["nobody"]);
        let c = check_caller(&refund(""), &[&f], None, None, Some(UNNAMED));
        assert_eq!((c.verdict, c.never), (Verdict::Fail, true));
    }

    #[test]
    fn a_limited_function_fails_a_connection_with_no_name_too() {
        let f = function("issue_refund", &["billing-agent"]);
        let c = check_caller(&refund(""), &[&f], Some("billing-agent"), None, Some(UNNAMED));
        assert_eq!((c.verdict, c.caller, c.never), (Verdict::Fail, None, false));
        assert_eq!(c.reason.as_deref(), Some("refund_order does issue_refund, which is limited to [billing-agent]. This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections."));
        // through the gate, as a check builds it
        let fs = functions(&[function("issue_refund", &["billing-agent"])]);
        let a = refund("does: issue_refund\n");
        let who = Asker { said: Some("billing-agent".into()), unnamed: Some(UNNAMED.into()), ..Default::default() };
        let g = gate(&fs, &a, &who, true, given(json!({"amount": 30})));
        assert!(g.fails().unwrap().ends_with(UNNAMED));
        assert!(g.unknowns("refund_order").is_empty(), "a fail, not an unknown: nothing the agent passes helps");
    }

    #[test]
    fn without_unnamed_every_answer_is_0_4_1s() {
        // a limited action with no caller stays unknown and asks for `caller`
        let a = refund("may_be_called_by: [support-agent]\n");
        let c = check_caller(&a, &[], None, None, None);
        assert_eq!(c.verdict, Verdict::Unknown);
        assert_eq!(c.reason.as_deref(), Some("refund_order is limited to [support-agent]. Say who is asking: pass `caller`."));
        // the caller is taken as said
        let c = check_caller(&a, &[], Some("support-agent"), None, None);
        assert_eq!((c.verdict, c.caller.unwrap().known_by), (Verdict::Pass, KnownBy::Said));
        // an empty `unnamed` is none
        let c = check_caller(&a, &[], Some("support-agent"), None, Some("  "));
        assert_eq!((c.verdict, c.note), (Verdict::Pass, None));
    }

    #[test]
    fn acts_as_takes_a_callers_name_and_refuses_nobody_an_address_and_61_characters() {
        assert_eq!(acts_as("  support-agent "), Ok(Some("support-agent".to_string())));
        assert_eq!(acts_as("Support Agent"), Ok(Some("Support Agent".to_string())));
        assert_eq!(acts_as(""), Ok(None));
        assert_eq!(acts_as("   "), Ok(None));
        assert_eq!(acts_as(&"a".repeat(60)).map(|n| n.map(|n| n.len())), Ok(Some(60)));
        for nobody in ["nobody", " NoBody "] {
            assert_eq!(acts_as(nobody), Err("`nobody` means no agent at all. Leave \"Acts as\" empty for a connection that acts as no caller.".to_string()));
        }
        assert!(acts_as("maya@shop.example").unwrap_err().contains("is an address"));
        assert_eq!(acts_as(&"a".repeat(61)), Err("a caller's name is at most 60 characters".to_string()));
        assert!(acts_as("\"><script>").unwrap_err().contains("letters, digits, spaces"));
    }

    #[test]
    fn caller_names_compare_without_capitals_or_spaces() {
        assert!(same_name("Support Agent", "supportagent"));
        assert!(same_name(" SUPPORT-agent ", "support-agent"));
        assert!(!same_name("support agent", "support-agent"), "a hyphen is not a space");
        let a = refund("may_be_called_by: [Support Agent]\n");
        assert_eq!(check_caller(&a, &[], Some("supportagent"), None, None).verdict, Verdict::Pass);
        let f = function("issue_refund", &["Support Agent"]);
        assert_eq!(check_caller(&refund(""), &[&f], Some("support  AGENT"), None, None).verdict, Verdict::Pass);
    }

    #[test]
    fn known_by_is_one_of_two_closed_words() {
        assert_eq!(serde_json::to_value(KnownBy::Said).unwrap(), json!(KNOWN_BY[0]));
        assert_eq!(serde_json::to_value(KnownBy::Connection).unwrap(), json!(KNOWN_BY[1]));
        assert_eq!([KnownBy::Said.word(), KnownBy::Connection.word()], KNOWN_BY);
        assert_eq!([Verdict::Pass.word(), Verdict::Fail.word(), Verdict::Unknown.word()], ["pass", "fail", "unknown"]);
    }

    /// #73: a caller the host verified is still `known_by: connection` (the word `host` waits for
    /// 0.5); the answer says who verified it and when, after the three fields, and a `caller` the
    /// agent passes is ignored with the usual note. A said caller never carries the two fields.
    #[test]
    fn a_verified_caller_is_a_connection_with_who_verified_it_and_when() {
        let a = action("action: refund_order\ninputs:\n  amount: number\nmay_be_called_by: [support-agent]\n");
        let at = "2026-12-07T14:02:11Z".to_string();
        let who = Asker { said: Some("billing-agent".into()), connection: Some("support-agent".into()), verified: Some(HostVerified { verified_by: "acme-sign-in".into(), at: at.clone() }), ..Default::default() };
        let g = gate(&IndexMap::new(), &a, &who, true, given(json!({"amount": 300})));
        let c = g.caller.caller.clone().unwrap();
        assert_eq!((c.known_by, c.allowed, c.verified_by.as_deref(), c.verified_at.as_deref()), (KnownBy::Connection, true, Some("acme-sign-in"), Some(at.as_str())));
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"name":"support-agent","known_by":"connection","allowed":true,"verified_by":"acme-sign-in","verified_at":"2026-12-07T14:02:11Z"}"#);
        assert_eq!(c.words(), "support-agent may call this action (verified by acme-sign-in)");
        assert_eq!(g.caller.note.as_deref(), Some("caller \"billing-agent\" ignored: this connection is support-agent"));
        // the verified fact rides on a connection only: a said caller is as before
        let said = Asker { said: Some("support-agent".into()), verified: Some(HostVerified { verified_by: "acme-sign-in".into(), at }), ..Default::default() };
        let c = gate(&IndexMap::new(), &a, &said, true, given(json!({"amount": 300}))).caller.caller.unwrap();
        assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"name":"support-agent","known_by":"said","allowed":true}"#);
    }

    // --- words -----------------------------------------------------------------------------

    #[test]
    fn one_entry_in_words() {
        let l = shop();
        assert_eq!(l.iter().map(entry_words).collect::<Vec<_>>(), ["nobody when amount < 50", "Store manager when amount <= 500", "Owner otherwise"]);
        let deal = list("- when: deal.value > 250000 && deal.discount_pct > 20\n  by: [Deal Desk, VP Sales]\n");
        assert_eq!(entry_words(&deal[0]), "Deal Desk and VP Sales when deal.value > 250000 && deal.discount_pct > 20");
    }

    #[test]
    fn the_three_words_agents_know() {
        let l = shop();
        let run = word(false, &pick(&l, given(json!({"amount": 30})))).unwrap();
        let ask = word(false, &pick(&l, given(json!({"amount": 300})))).unwrap();
        assert_eq!((run.key(), run.text()), ("run", "run".to_string()));
        assert_eq!((ask.key(), ask.text()), ("ask_first", "ask first: Store manager".to_string()));
        assert_eq!((Word::Never.key(), Word::Never.text()), ("never", "never".to_string()));
        let both = word(false, &pick(&list("- by: [Finance, Legal]\n"), |_| Ok(true))).unwrap();
        assert_eq!(both.text(), "ask first: Finance and Legal");
    }

    // --- E040 ------------------------------------------------------------------------------

    #[test]
    fn a_clean_action_has_no_lines() {
        let a = refund("may_be_called_by: [support-agent]\napprovals:\n  - when: amount < 50\n    by: nobody\n  - when: order.total <= 500\n    by: Store manager\n  - by: [Owner, Finance team]\n");
        assert_eq!(problems(&a, &inputs_of(&a), reads), vec![]);
        assert_eq!(problems(&refund(""), &inputs_of(&refund("")), reads), vec![]);
    }

    #[test]
    fn e040_a_when_that_reads_something_other_than_the_inputs_in_the_specs_words() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - when: ordr.total <= 500\n    by: Store manager\n  - by: Owner\n");
        assert_eq!(e040(&a, &inputs_of(&a), reads), vec![("E040", "`approvals` entry 2 on refund_order reads `ordr.total`; its inputs are order, amount.".to_string())]);
        // several, said once each; and an action with no inputs
        let a = refund("approvals:\n  - when: amt > 5 && amt < 50 && ordr.total > 0\n    by: Owner\n");
        assert_eq!(e040(&a, &inputs_of(&a), reads)[0].1, "`approvals` entry 1 on refund_order reads `amt` and `ordr.total`; its inputs are order, amount.");
        let bare = action("action: close_till\napprovals:\n  - when: amount > 0\n    by: Owner\n");
        assert_eq!(e040(&bare, &[], reads)[0].1, "`approvals` entry 1 on close_till reads `amount`; it has no inputs.");
    }

    #[test]
    fn e040_a_when_that_does_not_parse_or_is_too_long() {
        let a = refund("approvals:\n  - when: 'amount <= '\n    by: Store manager\n  - by: Owner\n");
        let lines = e040(&a, &inputs_of(&a), reads);
        assert_eq!(codes(&lines), ["E040"]);
        assert!(lines[0].1.starts_with("`approvals` entry 1 on refund_order: its `when` does not parse: "), "{}", lines[0].1);
        // past a rule's length (E009's limit), refused the same way
        let long = format!("amount > 0{}", " && amount > 0".repeat(400));
        let mut a = refund("");
        a.approvals = vec![Approval { when: Some(long), by: crate::schema::OneOrMany::One("Owner".into()) }];
        let lines = e040(&a, &inputs_of(&a), reads);
        assert!(lines[0].1.contains("does not parse: it is ") && lines[0].1.contains("characters long"), "{}", lines[0].1);
    }

    #[test]
    fn e040_an_entry_with_no_by() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: ''\n  - by: []\n  - by: [Owner, ' ']\n");
        assert_eq!(
            e040(&a, &inputs_of(&a), reads).into_iter().map(|(_, m)| m).collect::<Vec<_>>(),
            [
                "`approvals` entry 1 on refund_order has no `by`. Write who approves: a name, a list of names, or `nobody`.",
                "`approvals` entry 2 on refund_order has no `by`. Write who approves: a name, a list of names, or `nobody`.",
                "`approvals` entry 3 on refund_order has an empty name in `by`.",
            ]
        );
    }

    #[test]
    fn e040_nobody_beside_a_name_in_by() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: [Nobody, Store manager]\n  - by: Owner\n");
        assert_eq!(e040(&a, &inputs_of(&a), reads), vec![("E040", "`approvals` entry 1 on refund_order says `nobody` beside Store manager in `by`. `nobody` stands alone.".to_string())]);
    }

    #[test]
    fn e040_nobody_beside_a_name_in_may_be_called_by() {
        let a = refund("may_be_called_by: [nobody, support-agent]\n");
        assert_eq!(e040(&a, &inputs_of(&a), reads), vec![("E040", "`may_be_called_by` on refund_order says `nobody` beside support-agent. `nobody` stands alone: it means no agent at all.".to_string())]);
        // and on a function's own list; an empty name too
        assert_eq!(codes(&caller_list_problems("issue_refund", &["billing-agent".into(), "NOBODY".into()])), ["E040"]);
        assert_eq!(caller_list_problems("issue_refund", &["".into()])[0].1, "`may_be_called_by` on issue_refund has an empty name. Write each caller's name, or `[nobody]` for no agent.");
        assert_eq!(caller_list_problems("issue_refund", &["nobody".into()]), vec![]);
    }

    #[test]
    fn e040_more_than_20_entries() {
        let entries = |n: usize| (1..=n).map(|i| format!("  - when: amount < {}\n    by: Owner\n", i * 10)).collect::<String>();
        let a = refund(&format!("approvals:\n{}  - by: Owner\n", entries(20)));
        assert_eq!(e040(&a, &inputs_of(&a), reads), vec![("E040", "refund_order has 21 `approvals` entries; a list holds 20 at most.".to_string())]);
        let a = refund(&format!("approvals:\n{}  - by: Owner\n", entries(19)));
        assert_eq!(e040(&a, &inputs_of(&a), reads), vec![]);
    }

    // --- W159 ------------------------------------------------------------------------------

    #[test]
    fn w159_the_last_entry_has_a_when() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - when: amount <= 500\n    by: Store manager\n");
        assert_eq!(
            w159(&a),
            vec![("W159", "The last `approvals` entry on refund_order has a `when`, so the list doesn't say who approves otherwise; when no entry holds, nobody does. End it with an entry with no `when` (`by: nobody` if that is meant).".to_string())]
        );
        assert_eq!(w159(&refund("approvals:\n  - by: Owner\n")), vec![]);
        assert_eq!(w159(&refund("")), vec![]);
        assert_eq!(w159(&refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - by: Owner\n")), vec![]);
    }

    #[test]
    fn w159_an_entry_after_an_otherwise_can_never_apply() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - by: Store manager\n  - when: amount > 500\n    by: Owner\n  - by: Finance team\n");
        assert_eq!(
            w159(&a).into_iter().map(|(_, m)| m).collect::<Vec<_>>(),
            [
                "`approvals` entry 3 on refund_order can never apply: entry 2 has no `when`, so it always applies first.",
                "`approvals` entry 4 on refund_order can never apply: entry 2 has no `when`, so it always applies first.",
            ]
        );
    }

    // --- W160 ------------------------------------------------------------------------------

    #[test]
    fn w160_a_by_that_reads_as_a_sentence() {
        let a = refund("approvals:\n  - by: Nobody under $50; Store manager up to $500; Owner above\n");
        assert_eq!(w160(&a), vec![("W160", "`by` on refund_order reads as a sentence, not a name. Split it into entries with `when:` so the check can name the one that applies.".to_string())]);
        let a = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - by: the Owner signs off when the till is short\n");
        assert_eq!(w160(&a)[0].1, "`by` in entry 2 on refund_order reads as a sentence, not a name. Split it into entries with `when:` so the check can name the one that applies.");
    }

    #[test]
    fn w160_an_address_in_by() {
        let a = refund("approvals:\n  - by: finance@shop.example\n");
        assert_eq!(w160(&a), vec![("W160", "`by` on refund_order is an address (finance@shop.example), not a name. Write the person or team who approves, as owners are written (\"Finance team\").".to_string())]);
    }

    #[test]
    fn w160_an_agent_in_by() {
        for agent in ["refund-agent", "RefundBot", "Slack bot", "supportagent", "orders_bot"] {
            let a = refund(&format!("approvals:\n  - by: {}\n", agent));
            assert_eq!(w160(&a), vec![("W160", format!("`by` on refund_order names an agent ({}). An agent never approves: write the person or team who does.", agent))], "{}", agent);
        }
        for person in ["Store manager", "Talbot", "Finance team", "Owner"] {
            assert_eq!(w160(&refund(&format!("approvals:\n  - by: {}\n", person))), vec![], "{}", person);
        }
    }

    #[test]
    fn w160_an_address_in_may_be_called_by() {
        let a = refund("may_be_called_by: [support-agent, orders@shop.example]\n");
        assert_eq!(w160(&a), vec![("W160", "`may_be_called_by` on refund_order names an address (orders@shop.example). A caller is an agent's name, as the agent says it (\"support-agent\").".to_string())]);
        // all three codes, in order, from one call
        let a = refund("may_be_called_by: [nobody, bot@shop.example]\napprovals:\n  - when: amount < 50\n    by: refund-bot\n");
        assert_eq!(codes(&problems(&a, &inputs_of(&a), reads)), ["E040", "W159", "W160", "W160"]);
    }

    // --- what a check adds (build step 8) ---------------------------------------------------

    fn functions(fs: &[FunctionDef]) -> indexmap::IndexMap<String, FunctionDef> {
        fs.iter().map(|f| (f.name.clone(), f.clone())).collect()
    }

    #[test]
    fn the_function_does_picks_for_these_inputs_is_the_one_whose_list_counts() {
        let fs = functions(&[function("print_report", &[]), function("send_report_email", &["reporting-agent"])]);
        let a = action("action: send_report\ninputs: { report: Report }\ndoes:\n  - { when: 'report.kind == \"paper\"', function: print_report }\n  - { function: send_report_email }\n");
        let names = |v: Vec<&FunctionDef>| v.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(picked_functions(&fs, &a, given(json!({"report": {"kind": "paper"}})))), ["print_report"]);
        assert_eq!(names(picked_functions(&fs, &a, given(json!({"report": {"kind": "mail"}})))), ["send_report_email"]);
        // a `when` that can't be worked out takes that step and every later one
        assert_eq!(names(picked_functions(&fs, &a, given(json!({"report": {}})))), ["print_report", "send_report_email"]);
        // one name, and no `does:`
        assert_eq!(names(picked_functions(&fs, &action("action: a\ndoes: send_report_email\n"), |_| Ok(true))), ["send_report_email"]);
        assert!(picked_functions(&fs, &action("action: a\n"), |_| Ok(true)).is_empty());
    }

    #[test]
    fn the_gate_honours_a_functions_list_only_when_told_the_space_is_format_5() {
        let fs = functions(&[function("issue_refund", &["billing-agent"])]);
        let a = refund("does: issue_refund\napprovals:\n  - when: amount <= 500\n    by: Store manager\n  - by: Owner\n");
        let who = Asker { said: Some("support-agent".into()), ..Default::default() };
        let g = gate(&fs, &a, &who, true, given(json!({"amount": 300})));
        assert_eq!((g.pick.requires_approval_from(), g.caller.verdict), ("Store manager".to_string(), Verdict::Fail));
        assert!(g.fails().unwrap().contains("support-agent is not in may_be_called_by [billing-agent] on issue_refund"));
        let g = gate(&fs, &a, &who, false, given(json!({"amount": 300})));
        assert_eq!((g.caller.verdict, g.fails()), (Verdict::Pass, None), "a format 4 space keeps its verdict");
        // unknowns: nobody said who asks, and an approver that can't be worked out, each a sentence
        let g = gate(&fs, &a, &Asker::default(), true, given(json!({})));
        assert_eq!(g.unknowns("refund_order").len(), 2, "{:?}", g.unknowns("refund_order"));
        assert!(g.unknowns("refund_order")[0].ends_with("Say who is asking: pass `caller`."));
    }

    #[test]
    fn summary_words_name_who_may_approve_and_by_what() {
        assert_eq!(summary_words(&refund(&format!("approvals:\n{}", "  - when: amount < 50\n    by: nobody\n  - when: amount <= 500\n    by: Store manager\n  - by: Owner\n"))), "nobody, Store manager or Owner, by amount");
        // one entry with no `when`: as format 4 said it, byte for byte
        assert_eq!(summary_words(&refund("approvals:\n  - by: Nobody under $50; Owner above\n")), "Nobody under $50; Owner above");
        // nobody ever approves: nothing; no "otherwise": nobody is named
        assert_eq!(summary_words(&refund("approvals:\n  - by: nobody\n")), "");
        assert_eq!(summary_words(&refund("")), "");
        assert_eq!(summary_words(&refund("approvals:\n  - when: order.total > 500\n    by: [Owner, Finance]\n")), "Owner and Finance or nobody, by order.total");
    }

    #[test]
    fn describe_gives_each_entry_as_written_with_its_words_and_agents_the_three_words() {
        let a = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - by: [Owner, Finance]\n");
        assert_eq!(describe_entries(&a.approvals), json!([{ "when": "amount < 50", "by": "nobody", "words": "nobody when amount < 50" }, { "by": ["Owner", "Finance"], "words": "Owner and Finance otherwise" }]));
        assert_eq!(agents_words(&a), "run when amount < 50; ask first: Owner and Finance otherwise");
        assert_eq!(agents_words(&refund("approvals:\n  - when: amount > 500\n    by: Owner\n")), "ask first: Owner when amount > 500; run otherwise");
        assert_eq!(agents_words(&refund("approvals:\n  - by: Store manager\n")), "ask first: Store manager");
        assert_eq!(agents_words(&refund("")), "run: no one approves");
        assert!(agents_words(&refund("may_be_called_by: [nobody]\napprovals:\n  - by: Owner\n")).starts_with("never: no agent may do it"));
    }

    #[test]
    fn a_callers_name_is_a_name_never_an_address() {
        assert!(caller_name_ok("support-agent").is_ok() && caller_name_ok("Claude Code").is_ok());
        assert!(caller_name_ok("ops@shop.example").unwrap_err().contains("is an address"));
        assert!(caller_name_ok("bad<name>").is_err());
        assert!(caller_name_ok(&"a".repeat(61)).is_err());
    }

    // --- the PR #27 reviews --------------------------------------------------------------------

    #[test]
    fn e7_a_format_4_space_answers_its_one_approver_as_written_nobody_too() {
        let a = refund("approvals:\n  - by: Nobody\n");
        let functions = IndexMap::new();
        // format 4 read in memory: the text as 0.3.x answered it
        let g = gate(&functions, &a, &Asker::default(), false, given(json!({"amount": 30})));
        assert_eq!(g.pick.requires_approval_from(), "Nobody");
        // format 5 on disk: the kept word, so no one approves
        let g = gate(&functions, &a, &Asker::default(), true, given(json!({"amount": 30})));
        assert_eq!(g.pick.requires_approval_from(), "");
        assert_eq!(g.pick.answer().unwrap().by, Vec::<String>::new());
        // a list that picks by its inputs answers the same either way
        let tiers = refund("approvals:\n  - when: amount < 50\n    by: nobody\n  - by: Owner\n");
        assert_eq!(gate(&functions, &tiers, &Asker::default(), false, given(json!({"amount": 30}))).pick.requires_approval_from(), "");
        // summary: as the loader worked it out
        let mut four = refund("approvals:\n  - by: Nobody\n");
        four.requires_approval_from = Approval::words_as_written(&four.approvals);
        assert_eq!(summary_words(&four), "Nobody");
        assert_eq!(summary_words(&refund("approvals:\n  - by: Nobody\n")), "");
    }

    #[test]
    fn e7_none_n_a_and_no_one_are_w160_and_say_write_nobody() {
        for word in ["none", "None", "N/A", "n/a", "no one", "No-one", "noone"] {
            assert!(no_one_word(word), "{}", word);
            let a = refund(&format!("approvals:\n  - by: \"{}\"\n", word));
            let w = w160(&a);
            assert_eq!(w, vec![("W160", format!("`by` on refund_order says `{}`, which reads as someone's name, so the check would name `{}` as the approver. Write `nobody` if no one approves.", word, word))], "{}", word);
        }
        for word in ["nobody", "Nobody", "Nobody.", "Noel", "nonesuch"] {
            assert!(!no_one_word(word), "{}", word);
        }
        assert!(w160(&refund("approvals:\n  - by: nobody\n")).is_empty());
    }

    #[test]
    fn n6_an_optional_input_a_when_reads_is_said_to_be_optional() {
        let a = action("action: goodwill\ninputs:\n  amount: number\n  reason: string?\napprovals:\n  - when: 'reason == \"goodwill\"'\n    by: nobody\n  - by: Owner\n");
        let g = gate(&IndexMap::new(), &a, &Asker::default(), true, given(json!({"amount": 5})));
        assert_eq!(g.optional, vec!["reason".to_string()]);
        assert_eq!(
            g.unknowns("goodwill"),
            vec!["goodwill's approver could not be worked out: entry 1 of 2 (`reason == \"goodwill\"`) reads `reason`, an optional input that was not given. A guardrail reads a missing optional input as null, but an approver's `when` never does, so a lesser approver is never named: pass it inline. No later entry is used in its place.".to_string()]
        );
        // a field of a row that was given, as before
        let p = pick(&list("- when: order.total <= 500\n  by: Store manager\n- by: Owner\n"), given(json!({"order": {"id": 1}})));
        assert!(p.unknown_reason_given("refund_order", &["reason".to_string()]).unwrap().contains("which was not given. Fetch it with your own connector"));
    }

    #[test]
    fn n7_the_approval_line_says_when_no_entry_applies() {
        let line = |r: &str, a: Option<ApprovalAnswer>| approval_line(r, a.as_ref());
        assert_eq!(line("", Some(ApprovalAnswer { by: vec![], entry: None, of: 1, when: None })).as_deref(), Some("approval: nobody (its one entry does not apply)"));
        assert_eq!(line("", Some(ApprovalAnswer { by: vec![], entry: None, of: 3, when: None })).as_deref(), Some("approval: nobody (none of 3 entries applies)"));
        assert_eq!(line("Store manager", Some(ApprovalAnswer { by: vec!["Store manager".into()], entry: Some(2), of: 3, when: Some("amount <= 500".into()) })).as_deref(), Some("approval: Store manager (entry 2 of 3: amount <= 500)"));
        assert_eq!(line("Owner", Some(ApprovalAnswer { by: vec!["Owner".into()], entry: Some(3), of: 3, when: None })).as_deref(), Some("approval: Owner (entry 3 of 3: otherwise)"));
        assert_eq!(line("Store manager", Some(ApprovalAnswer { by: vec!["Store manager".into()], entry: Some(1), of: 1, when: None })).as_deref(), Some("approval: Store manager"));
        assert_eq!(line("Nobody", Some(ApprovalAnswer { by: vec![], entry: Some(1), of: 1, when: None })).as_deref(), Some("approval: Nobody"));
        assert_eq!(line("", Some(ApprovalAnswer { by: vec![], entry: Some(1), of: 1, when: None })), None);
        assert_eq!(line("", None), None);
        // the action the engineer found printing nothing: one entry with a `when` that doesn't hold
        let p = pick(&list("- when: amount > 10\n  by: Owner\n"), given(json!({"amount": 5})));
        assert_eq!(approval_line(&p.requires_approval_from(), p.answer().as_ref()).as_deref(), Some("approval: nobody (its one entry does not apply)"));
    }

    #[test]
    fn n8_the_caller_line_says_as_said_and_nothing_about_keys() {
        let c = CallerAnswer { name: "support-agent".into(), known_by: KnownBy::Said, allowed: true, verified_by: None, verified_at: None };
        assert_eq!(c.words(), "support-agent may call this action (as said)");
        let c = CallerAnswer { name: "ChatGPT".into(), known_by: KnownBy::Connection, allowed: false, verified_by: None, verified_at: None };
        assert_eq!(c.words(), "ChatGPT may not call this action (the name a person gave this connection)");
    }
}
