//! Rules are CEL expressions. This module compiles them, evaluates them against
//! records, and runs the full `validate(action, inputs)` check an agent calls
//! before doing anything.

use crate::data::{DataLayer, Record};
use crate::ontology::{snake, Kind, Ontology};
use crate::reach::CheckPlan;
use crate::schema::*;
use anyhow::{anyhow, Result};
use cel::{Context, Program, Value};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::Arc;

/// `A implies B` → `!(A) || (B)`. Everything else is plain CEL. The word is
/// only special outside string literals, so `name != "a implies b"` is left alone.
/// It binds loosest, at its own level of brackets: `(A implies B) && C` is
/// `(!(A) || (B)) && C`, and `items.all(i, A implies B)` works inside the call.
pub fn desugar(rule: &str) -> String {
    let r = rule.trim();
    if let Some(idx) = find_outside_strings(r, " implies ") {
        let (a, b) = (&r[..idx], &r[idx + " implies ".len()..]);
        return format!("!({}) || ({})", desugar(a), desugar(b));
    }
    within_brackets(r)
}

/// Walks `s` outside string literals ("…" or '…', with backslash escapes), calling `at` with each
/// byte index and the bracket depth there (`(`, `[` and `{` open, their pairs close); `at`
/// returning true stops the walk.
fn scan(s: &str, mut at: impl FnMut(usize, i32) -> bool) {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(q) => {
                if c == b'\\' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                b'"' | b'\'' => quote = Some(c),
                b'(' | b'[' | b'{' => {
                    if at(i, depth) {
                        return;
                    }
                    depth += 1;
                    i += 1;
                    continue;
                }
                b')' | b']' | b'}' => depth -= 1,
                _ => {}
            },
        }
        if quote.is_none() && at(i, depth) {
            return;
        }
        i += 1;
    }
}

/// Byte index of `needle` in `s` outside string literals and outside any brackets.
fn find_outside_strings(s: &str, needle: &str) -> Option<usize> {
    let (bytes, n) = (s.as_bytes(), needle.as_bytes());
    let mut found = None;
    scan(s, |i, depth| {
        if depth == 0 && bytes[i..].starts_with(n) {
            found = Some(i);
            return true;
        }
        false
    });
    found
}

/// `s` with what is inside each top-level bracket desugared too, one comma-separated part at a
/// time (a call's arguments, a list's items).
fn within_brackets(s: &str) -> String {
    let bytes = s.as_bytes();
    // the top-level groups: (open, close) byte indexes
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<usize> = None;
    scan(s, |i, depth| {
        match bytes[i] {
            b'(' | b'[' | b'{' if depth == 0 => open = Some(i),
            b')' | b']' | b'}' if depth == 0 => {
                if let Some(o) = open.take() {
                    groups.push((o, i));
                }
            }
            _ => {}
        }
        false
    });
    if groups.is_empty() {
        return s.to_string();
    }
    let mut out = String::new();
    let mut last = 0;
    for (o, c) in groups {
        out.push_str(&s[last..=o]);
        let inner = &s[o + 1..c];
        let mut parts: Vec<String> = Vec::new();
        let mut from = 0;
        let ib = inner.as_bytes();
        scan(inner, |i, depth| {
            if depth == 0 && ib[i] == b',' {
                parts.push(desugar(&inner[from..i]));
                from = i + 1;
            }
            false
        });
        parts.push(desugar(&inner[from..]));
        out.push_str(&parts.join(", "));
        out.push(bytes[c] as char);
        last = c + 1;
    }
    out.push_str(&s[last..]);
    out
}

/// The deepest a rule may nest brackets (`(`, `[`, `{`, outside strings), and the most characters
/// it may have. The parser recurses once per bracket: one MCP request with a rule 30,000 deep
/// overflowed the stack and took the whole server down. No rule in the shipped examples, the
/// packs or the airport drafts nests deeper than 3 or runs past 330 characters; 32 deep parses
/// in a request's thread (`serve::REQUEST_STACK`) in a debug build too.
pub const MAX_RULE_DEPTH: usize = 32;
pub const MAX_RULE_CHARS: usize = 4096;

/// How deep `s` nests brackets, outside string literals.
fn bracket_depth(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut most = 0;
    scan(s, |i, depth| {
        if matches!(bytes[i], b'(' | b'[' | b'{') {
            most = most.max(depth.max(0) as usize + 1);
        }
        false
    });
    most
}

/// Why a rule is refused before it is parsed (too long, or nested too deep), in words; `None`
/// when it may be parsed. `compile` asks first, so every path that takes a rule (validate,
/// check, propose_patch, propose_change, the page, the importers) refuses it the same way.
pub fn too_big(rule: &str) -> Option<String> {
    let n = rule.chars().count();
    if n > MAX_RULE_CHARS {
        return Some(format!("it is {} characters long; a rule may be {} at most: split it into several rules", n, MAX_RULE_CHARS));
    }
    let d = bracket_depth(rule);
    if d > MAX_RULE_DEPTH {
        return Some(format!("it nests brackets {} deep; a rule may nest {} at most", d, MAX_RULE_DEPTH));
    }
    None
}

/// Words the rule language (CEL) keeps for itself: a field of one of these names is read as
/// `self.package` or `plan.package`, never bare (W137).
pub const RESERVED: [&str; 21] = ["as", "break", "const", "continue", "else", "false", "for", "function", "if", "import", "in", "let", "loop", "namespace", "null", "package", "return", "true", "var", "void", "while"];

/// What to do about a parse error that names a reserved word: " (`package` is a word …)".
pub fn reserved_hint(err: &str) -> String {
    match err.split("reserved identifier: ").nth(1).and_then(|r| r.split_whitespace().next()) {
        Some(w) => format!(" (`{}` is a word the rule language keeps for itself: read the field as `self.{}`, or as `<input>.{}` on an action)", w, w, w),
        None => String::new(),
    }
}

pub fn compile(rule: &str) -> Result<Program, String> {
    if let Some(why) = too_big(rule) {
        return Err(why);
    }
    let text = desugar(rule);
    // each `implies` is spelled out in brackets: `a implies b implies c` is `!(a) || (!(b) || (c))`
    let d = bracket_depth(&text);
    if d > MAX_RULE_DEPTH {
        return Err(format!("it nests brackets {} deep once each `implies` is written out as `!(…) || (…)`; a rule may nest {} at most", d, MAX_RULE_DEPTH));
    }
    Program::compile(&text).map_err(|e| e.to_string())
}

/// The functions and macros a rule may call: CEL's own, and Lorefile's arithmetic.
pub const KNOWN_FUNCTIONS: [&str; 33] = [
    "size", "contains", "startsWith", "endsWith", "matches", "string", "int", "uint", "double", "bytes", "bool", "type", "dyn",
    "timestamp", "duration", "getFullYear", "getMonth", "getDate", "getDayOfMonth", "getDayOfWeek", "getDayOfYear", "getHours", "getMinutes", "getSeconds", "getMilliseconds",
    "has", "all", "exists", "exists_one", "map", "filter", "max", "min",
];

/// The functions a compiled rule calls that the rule language doesn't have (`now`, before 0.4.0
/// gave it one): `check` would answer "could not evaluate", so `validate` says it first (W104).
/// Operators (`_==_`, `@in`, `!_` …) are not functions here.
pub fn unknown_functions(p: &Program) -> Vec<String> {
    let mut out: Vec<String> = p
        .references()
        .functions()
        .into_iter()
        .filter(|f| f.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false))
        .filter(|f| !KNOWN_FUNCTIONS.contains(f) && !NUMERIC.iter().any(|(_, n)| n == f))
        .map(|f| f.to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The `{{name}}` and `{{name.field}}` placeholders a function argument or a `does:` value holds,
/// anywhere inside it, each as written between the braces.
pub fn placeholders(v: &serde_yaml::Value) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(v: &serde_yaml::Value, out: &mut Vec<String>) {
        match v {
            serde_yaml::Value::String(s) => {
                let mut rest = s.as_str();
                while let Some(i) = rest.find("{{") {
                    let after = &rest[i + 2..];
                    let Some(j) = after.find("}}") else { break };
                    let name = after[..j].trim();
                    if !name.is_empty() && !out.iter().any(|x| x == name) {
                        out.push(name.to_string());
                    }
                    rest = &after[j + 2..];
                }
            }
            serde_yaml::Value::Sequence(l) => l.iter().for_each(|x| walk(x, out)),
            serde_yaml::Value::Mapping(m) => m.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(v, &mut out);
    out
}

/// Top-level variable names a compiled rule references.
pub fn variables_of(p: &Program) -> Vec<String> {
    let mut v: Vec<String> = p.references().variables().into_iter().map(|s| s.to_string()).collect();
    v.sort();
    v.dedup();
    v
}

/// Every field a compiled rule reads off a name, as (name, field): `bag_drop_unit.max_weight_kg`
/// gives ("bag_drop_unit", "max_weight_kg"), `has(gate.code)` ("gate", "code"). Only the first step
/// of a chain (`a.b.c` gives ("a", "b")), and never a name a comprehension binds
/// (`items.all(i, i.qty > 0)` reads nothing off `i`).
pub fn field_reads(p: &Program) -> Vec<(String, String)> {
    use cel::common::ast::{EntryExpr, Expr};
    fn walk(e: &cel::IdedExpr, bound: &mut Vec<String>, out: &mut Vec<(String, String)>) {
        match &e.expr {
            Expr::Select(s) => match &s.operand.expr {
                Expr::Ident(head) if !bound.contains(head) => out.push((head.clone(), s.field.clone())),
                _ => walk(&s.operand, bound, out),
            },
            Expr::Call(c) => {
                if let Some(t) = &c.target {
                    walk(t, bound, out);
                }
                for a in &c.args {
                    walk(a, bound, out);
                }
            }
            Expr::Comprehension(c) => {
                walk(&c.iter_range, bound, out);
                walk(&c.accu_init, bound, out);
                let n = bound.len();
                bound.push(c.iter_var.clone());
                bound.extend(c.iter_var2.clone());
                bound.push(c.accu_var.clone());
                walk(&c.loop_cond, bound, out);
                walk(&c.loop_step, bound, out);
                walk(&c.result, bound, out);
                bound.truncate(n);
            }
            Expr::List(l) => {
                for x in &l.elements {
                    walk(x, bound, out);
                }
            }
            Expr::Map(m) => {
                for en in &m.entries {
                    match &en.expr {
                        EntryExpr::MapEntry(me) => {
                            walk(&me.key, bound, out);
                            walk(&me.value, bound, out);
                        }
                        EntryExpr::StructField(f) => walk(&f.value, bound, out),
                    }
                }
            }
            Expr::Struct(s) => {
                for en in &s.entries {
                    match &en.expr {
                        EntryExpr::MapEntry(me) => {
                            walk(&me.key, bound, out);
                            walk(&me.value, bound, out);
                        }
                        EntryExpr::StructField(f) => walk(&f.value, bound, out),
                    }
                }
            }
            Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => {}
        }
    }
    let mut out = Vec::new();
    walk(p.expression(), &mut Vec::new(), &mut out);
    out.sort();
    out.dedup();
    out
}

pub fn json_to_cel(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else if let Some(u) = n.as_u64() {
                Value::Int(u as i64)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(s) => Value::String(Arc::new(s.clone())),
        Json::Array(a) => Value::List(Arc::new(a.iter().map(json_to_cel).collect())),
        Json::Object(o) => {
            let map: HashMap<String, Value> = o.iter().map(|(k, v)| (k.clone(), json_to_cel(v))).collect();
            Value::from(map)
        }
    }
}

/// Numbers as numbers: CEL refuses `+ - * /` between an integer and a decimal
/// (`max_weight * 1.1` with an integer `max_weight`), so the rule's own arithmetic goes through
/// these, which turn the integer into a decimal when the other side is one; everything else
/// (two integers, strings, lists, durations) is CEL's own operator.
const NUMERIC: [(&str, &str); 4] = [("_+_", "lorefile_add"), ("_-_", "lorefile_sub"), ("_*_", "lorefile_mul"), ("_/_", "lorefile_div")];

fn as_decimals(a: Value, b: Value) -> (Value, Value) {
    match (a, b) {
        (Value::Int(x), Value::Float(y)) => (Value::Float(x as f64), Value::Float(y)),
        (Value::UInt(x), Value::Float(y)) => (Value::Float(x as f64), Value::Float(y)),
        (Value::Float(x), Value::Int(y)) => (Value::Float(x), Value::Float(y as f64)),
        (Value::Float(x), Value::UInt(y)) => (Value::Float(x), Value::Float(y as f64)),
        (Value::Int(x), Value::UInt(y)) if i64::try_from(y).is_ok() => (Value::Int(x), Value::Int(y as i64)),
        (Value::UInt(x), Value::Int(y)) if i64::try_from(x).is_ok() => (Value::Int(x as i64), Value::Int(y)),
        p => p,
    }
}

fn two(args: &[Value]) -> (Value, Value) {
    as_decimals(args.first().cloned().unwrap_or(Value::Null), args.get(1).cloned().unwrap_or(Value::Null))
}

fn num_add(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let (a, b) = two(&args);
    a + b
}

fn num_sub(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let (a, b) = two(&args);
    a - b
}

fn num_mul(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let (a, b) = two(&args);
    a * b
}

fn num_div(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let (a, b) = two(&args);
    a / b
}

/// The rule with its arithmetic sent through `NUMERIC`. A comprehension's own step (`map` and
/// `filter` add to their result with `+`) is left to CEL.
fn numeric(e: &cel::IdedExpr, accus: &mut Vec<String>) -> cel::IdedExpr {
    use cel::common::ast::{EntryExpr, Expr};
    let mut out = e.clone();
    match &mut out.expr {
        Expr::Call(c) => {
            let accu_step = c.args.first().map(|a| matches!(&a.expr, Expr::Ident(n) if accus.contains(n))).unwrap_or(false);
            if c.target.is_none() && c.args.len() == 2 && !accu_step {
                if let Some((_, to)) = NUMERIC.iter().find(|(op, _)| *op == c.func_name) {
                    c.func_name = to.to_string();
                }
            }
            if let Some(t) = &mut c.target {
                **t = numeric(t, accus);
            }
            for a in c.args.iter_mut() {
                *a = numeric(a, accus);
            }
        }
        Expr::Select(s) => *s.operand = numeric(&s.operand, accus),
        Expr::Comprehension(c) => {
            c.iter_range = numeric(&c.iter_range, accus);
            c.accu_init = numeric(&c.accu_init, accus);
            accus.push(c.accu_var.clone());
            c.loop_cond = numeric(&c.loop_cond, accus);
            c.loop_step = numeric(&c.loop_step, accus);
            c.result = numeric(&c.result, accus);
            accus.pop();
        }
        Expr::List(l) => {
            for x in l.elements.iter_mut() {
                *x = numeric(x, accus);
            }
        }
        Expr::Map(m) => {
            for en in m.entries.iter_mut() {
                match &mut en.expr {
                    EntryExpr::MapEntry(me) => {
                        me.key = numeric(&me.key, accus);
                        me.value = numeric(&me.value, accus);
                    }
                    EntryExpr::StructField(f) => f.value = numeric(&f.value, accus),
                }
            }
        }
        Expr::Struct(st) => {
            for en in st.entries.iter_mut() {
                match &mut en.expr {
                    EntryExpr::MapEntry(me) => {
                        me.key = numeric(&me.key, accus);
                        me.value = numeric(&me.value, accus);
                    }
                    EntryExpr::StructField(f) => f.value = numeric(&f.value, accus),
                }
            }
        }
        Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => {}
    }
    out
}

/// Evaluate a compiled rule with the given variables. Ok(true) means the rule holds.
pub fn eval(program: &Program, vars: &IndexMap<String, Json>) -> Result<bool, String> {
    let mut ctx = Context::default();
    for (k, v) in vars {
        ctx.add_variable_from_value(k.clone(), json_to_cel(v));
    }
    let _ = ctx.add_function(NUMERIC[0].1, num_add);
    let _ = ctx.add_function(NUMERIC[1].1, num_sub);
    let _ = ctx.add_function(NUMERIC[2].1, num_mul);
    let _ = ctx.add_function(NUMERIC[3].1, num_div);
    let expr = numeric(program.expression(), &mut Vec::new());
    match ctx.resolve(&expr) {
        Ok(Value::Bool(b)) => Ok(b),
        Ok(other) => Err(format!("rule returned {:?}, expected true/false", other)),
        Err(e) => Err(e.to_string()),
    }
}

// ---------------- action checks ----------------

#[derive(Debug, Clone, Serialize)]
pub struct RuleResult {
    pub id: String,
    pub name: String,
    pub severity: Severity,
    pub passed: bool,
    pub applies_to: String,
    /// Which action inputs this evaluation was bound to.
    pub bound_to: Vec<String>,
    pub rule: String,
    pub message: String,
    pub rationale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The rule's grade in trust.yaml (proposed, accepted, checked, ungraded); left out when the space has no trust.yaml.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// Why the check ran it, the reach plan's reasons in words: "`order` is an Order", "it is on
    /// the action", "listed in `checks`".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub because: String,
    /// In a space written before format 3, a rule Lorefile 0.2.0 did not run here (not on the
    /// action, not listed in `checks`, not on a kind of an input's row), with what to do:
    /// "runs since 0.3.0 because `order` is an Order: move it onto the action or add a skip".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<String>,
    /// How this evaluation is to be read, when that is not plain: a link's rule run on two inputs
    /// whose link could not be looked up here, "treated as linked; the link was not looked up".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A rule the row broke, let through by a waiver for that one row (format 4), in words: "waived
    /// for O-7 by Finance lead, 2026-11-20 (gmail 7f3e91): a one-off goodwill refund".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waived: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub input: String,
    pub replace_with: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedInput {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub key: String,
    pub resolved: bool,
    pub record: Record,
    /// The kinds of the action's type this input was checked as (the row matched their `where`,
    /// or the agent said so with `kinds`): their guardrails apply too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked_as: Vec<String>,
    /// Declared fields the row left out, read as null (B2): a row passed inline, or an inline
    /// `instances:` row (`inline_row`). A file's missing column is said by `missing_column_notes`.
    #[serde(skip)]
    pub absent: Vec<String>,
    #[serde(skip)]
    pub inline_row: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub action: String,
    /// pass | warn | fail
    pub verdict: String,
    pub summary: String,
    pub inputs: Vec<ResolvedInput>,
    pub results: Vec<RuleResult>,
    pub requires_approval_from: String,
    pub side_effects: String,
    pub suggestions: Vec<Suggestion>,
    pub notes: Vec<String>,
    /// What this answer relied on that no person has reviewed: rules an agent
    /// proposed (or that changed since a person graded them), and the data
    /// bindings rows were read through. The verdict is the same either way.
    pub unverified: Vec<String>,
    /// Rules the check would run that the action skips, each with its written reason.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedRule>,
}

/// A rule an action's check leaves out, and the reason the action gives.
#[derive(Debug, Clone, Serialize)]
pub struct SkippedRule {
    pub id: String,
    pub name: String,
    pub severity: Severity,
    pub reason: String,
    /// Who decided the skip and when, where the skip says (format 4): "Sales lead, 2026-11-20".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<String>,
}

/// "Sales lead, 2026-11-20 (gmail 7f3e91)": who decided an action's skip of a rule, when and
/// where, as far as the skip says; `None` when it says none of it.
fn skip_who(action: &ActionDef, id: &str) -> Option<String> {
    let k = action.skips.iter().find(|k| k.id.eq_ignore_ascii_case(id))?;
    who_when(k.by.as_deref().unwrap_or(""), k.at.as_deref().unwrap_or(""), k.source.as_ref())
}

/// "Finance lead, 2026-11-20 (gmail 7f3e91)", from what is given; `None` when nothing is.
fn who_when(by: &str, at: &str, source: Option<&DecisionSource>) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if !by.trim().is_empty() {
        parts.push(by.trim().to_string());
    }
    if !at.trim().is_empty() {
        parts.push(at.trim().to_string());
    }
    let mut out = parts.join(", ");
    if let Some(s) = source {
        let src = format!("{}{}", s.kind.trim(), s.reference.as_deref().map(|r| format!(" {}", r.trim())).unwrap_or_default());
        if !src.trim().is_empty() {
            out = if out.is_empty() { src } else { format!("{} ({})", out, src) };
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// A broken rule let through for one row by a waiver: the action's own (for that input, or any),
/// or the row's entity's (it, its parents, the kinds it was checked as). The result passes, says
/// `waived`, and the notes say who approved it and why.
fn apply_waivers(ont: &Ontology, action: &ActionDef, inputs: &[ResolvedInput], results: &mut [RuleResult], notes: &mut Vec<String>) {
    for r in results.iter_mut().filter(|r| !r.passed && r.error.is_none()) {
        let found = inputs.iter().filter(|ri| r.bound_to.contains(&ri.name) && !ri.key.is_empty()).find_map(|ri| {
            let row = |w: &Waiver| w.rule.eq_ignore_ascii_case(&r.id) && w.row.trim().eq_ignore_ascii_case(ri.key.trim());
            if let Some(w) = action.waivers.iter().find(|w| row(w) && w.input.as_deref().map(|i| i == ri.name).unwrap_or(true)) {
                return Some((ri, w.clone()));
            }
            let kinds: Vec<String> = std::iter::once(ri.type_name.clone()).chain(ri.checked_as.iter().cloned()).flat_map(|k| ont.self_and_ancestors(&k)).collect();
            kinds.iter().filter_map(|k| ont.types.get(k)).find_map(|t| t.waivers.iter().find(|w| row(w)).cloned()).map(|w| (ri, w))
        });
        if let Some((ri, w)) = found {
            let who = who_when(&w.by, &w.at, w.source.as_ref()).unwrap_or_else(|| "a person".into());
            let words = format!("waived for {} by {}: {}", ri.key, who, w.reason.trim());
            notes.push(format!("{} broke for `{}` = {}, and is {}", r.id, ri.name, ri.key, words));
            r.passed = true;
            r.message = format!("{} ({})", r.message.replacen("violated", "broken", 1), words);
            r.waived = Some(words);
        }
    }
}

/// A plausible inline record for a type, used in hints: `{"status": "open", "qty": 1}`.
fn example_record(t: &TypeDef) -> String {
    let mut parts = Vec::new();
    let rank = |k: &str| match k { "enum" => 0, "boolean" | "bool" => 1, "integer" | "int" | "number" | "float" | "decimal" => 2, _ => 3 };
    let mut props: Vec<(&String, Property)> = t.properties.iter().map(|(n, p)| (n, p.normalize())).filter(|(_, p)| !p.key).collect();
    props.sort_by_key(|(_, p)| rank(&p.kind));
    for (name, p) in props {
        let v = match p.kind.as_str() {
            "enum" => p.values.first().map(|v| serde_json::to_string(&serde_json::to_value(v).unwrap_or(Json::Null)).unwrap_or_default()).unwrap_or_else(|| "\"…\"".into()),
            "integer" | "int" => "1".into(),
            "number" | "float" | "decimal" => "1.0".into(),
            "boolean" | "bool" => "true".into(),
            _ => "\"…\"".into(),
        };
        parts.push(format!("\"{}\": {}", name, v));
        if parts.len() >= 2 {
            break;
        }
    }
    format!("{{{}}}", parts.join(", "))
}

fn key_of(rec: &Record, t: &TypeDef) -> String {
    let kp = t.key_property().unwrap_or_else(|| "id".into());
    rec.get(&kp)
        .or_else(|| rec.get("id"))
        .or_else(|| rec.get("name"))
        .map(|v| match v {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

fn label_of(rec: &Record, t: &TypeDef) -> String {
    let key = key_of(rec, t);
    match rec.get("name").and_then(|v| v.as_str()) {
        Some(n) if n != key => format!("{} ({})", n, key),
        _ => key,
    }
}

/// Turn raw inputs (key strings or inline records) into records.
/// The `where` kinds below `declared` that a record matches, deepest first (siblings both, when their `where`s overlap).
fn where_kinds_matching(ont: &Ontology, declared: &str, rec: &Record) -> Vec<String> {
    let mut hits: Vec<String> = ont
        .all_kinds_of(declared)
        .into_iter()
        .filter(|k| {
            let Some(t) = ont.types.get(k) else { return false };
            if !t.is_where_kind() || !t.rows_of.as_ref().map(|b| ont.is_a(declared, b) || ont.is_a(b, declared)).unwrap_or(false) {
                return false;
            }
            let props: IndexMap<String, crate::schema::Property> = t.properties.iter().map(|(k, v)| (k.clone(), v.normalize())).collect();
            DataLayer::where_matches(rec, &t.where_all, &props)
        })
        .collect();
    // keep the deepest: a kind whose own kind also matched says less
    let all = hits.clone();
    hits.retain(|k| !all.iter().any(|o| o != k && ont.is_a(o, k)));
    hits.sort();
    hits
}

fn resolve_inputs(ont: &Ontology, data: &DataLayer, action: &ActionDef, raw: &IndexMap<String, Json>, kinds: &IndexMap<String, String>, notes: &mut Vec<String>, read: &mut Vec<String>) -> Result<Vec<ResolvedInput>> {
    let mut out = Vec::new();
    for (input, type_name) in &action.inputs {
        let declared = ont.type_(type_name).ok_or_else(|| anyhow!("action input `{}` has unknown type `{}`", input, type_name))?;
        // producer extends: the agent may say this input is a kind of the type the action takes
        let mut said: Option<String> = None;
        if let Some(k) = kinds.get(input) {
            let kt = ont.type_(k).ok_or_else(|| anyhow!("`kinds.{}` names {}, which is no entity here", input, k))?;
            if !ont.is_a(&kt.name, &declared.name) {
                return Err(anyhow!("{} is not a kind of {}, so it can't be passed as `{}`", kt.name, declared.name, input));
            }
            said = Some(kt.name.clone());
        }
        let t = said.as_ref().and_then(|k| ont.types.get(k)).unwrap_or(declared);
        let Some(v) = raw.get(input) else {
            return Err(anyhow!("missing input `{}` ({}). Inputs: {}", input, type_name,
                action.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ")));
        };
        match v {
            Json::Object(o) => {
                let mut rec: Record = o.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                let key = key_of(&rec, t);
                let checked_as = checked_kinds(ont, &declared.name, said.as_deref(), &rec, input, notes);
                // a field the entity (or a kind it was checked as) declares that the row leaves
                // out reads as null, as a file's missing column does (B2); a name it doesn't
                // declare is still an error
                let mut absent: Vec<String> = Vec::new();
                for x in std::iter::once(t.name.as_str()).chain(checked_as.iter().map(|k| k.as_str())) {
                    let Some(xt) = ont.types.get(x) else { continue };
                    for p in xt.properties.keys() {
                        if !rec.keys().any(|k| k.eq_ignore_ascii_case(p)) {
                            rec.insert(p.clone(), Json::Null);
                            absent.push(p.clone());
                        }
                    }
                }
                out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: true, record: rec, checked_as, absent, inline_row: false });
            }
            other => {
                let key = match other {
                    Json::String(s) => s.clone(),
                    o => o.to_string(),
                };
                match data.find(&t.name, &key)? {
                    Some(mut rec) => {
                        let reads = if t.is_where_kind() { t.rows_of.clone().unwrap_or(t.name.clone()) } else { t.name.clone() };
                        if ont.types.get(&reads).map(|x| x.source.is_some() || x.sample.is_some()).unwrap_or(false) && !read.contains(&reads) {
                            read.push(reads);
                        }
                        let checked_as = checked_kinds(ont, &declared.name, said.as_deref(), &rec, input, notes);
                        // a row of the parent checked as a kind: the kind's own fields typed as it declares them
                        for k in &checked_as {
                            if let Some(kt) = ont.types.get(k) {
                                let props: IndexMap<String, Property> = kt.properties.iter().map(|(n, p)| (n.clone(), p.normalize())).collect();
                                crate::data::type_kind_fields(&mut rec, &props);
                                // a field the kind declares that the row has no value for: null
                                crate::data::null_missing(&mut rec, &props);
                            }
                        }
                        let absent = data.inline_absent(t, &key);
                        let inline_row = !absent.is_empty();
                        out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: true, record: rec, checked_as, absent, inline_row })
                    }
                    None if t.is_where_kind() && t.rows_of.as_ref().map(|b| data.find(b, &key).ok().flatten().is_some()).unwrap_or(false) => {
                        // consumer super: a row of the parent that is not this kind
                        let base = t.rows_of.clone().unwrap_or_default();
                        let rec = data.find(&base, &key)?.unwrap_or_default();
                        let what: Vec<String> = t.where_all.keys().map(|f| format!("{} is {}", f, rec.get(f).map(|v| v.as_str().map(|x| x.to_string()).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "empty".into()))).collect();
                        return Err(anyhow!("`{}` needs a {}; {} is a {} whose {}", input, t.name, key, base, what.join(" and ")));
                    }
                    None => {
                        let kp = t.key_property().unwrap_or_else(|| "id".into());
                        let mut rec = Record::new();
                        rec.insert(kp, json!(key));
                        if data.is_local(t) {
                            notes.push(format!("`{}` = {} was not found in {} data; rules that need its fields will error", input, key, t.name));
                        } else {
                            notes.push(format!("`{}` = {} could not be loaded ({} data is not readable here); fetch the row with your own connector and pass it inline, e.g. {}", input, key, t.name, example_record(t)));
                        }
                        out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: false, record: rec, checked_as: said.clone().into_iter().collect(), absent: Vec::new(), inline_row: false });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The kinds an input is checked as: the one the agent named, else the `where` kinds its record matches.
fn checked_kinds(ont: &Ontology, declared: &str, said: Option<&str>, rec: &Record, input: &str, notes: &mut Vec<String>) -> Vec<String> {
    if let Some(k) = said {
        if k != declared {
            notes.push(format!("`{}` was checked as a {} (a kind of {}), as `kinds` says", input, k, declared));
            return vec![k.to_string()];
        }
        return vec![];
    }
    let hits = where_kinds_matching(ont, declared, rec);
    for k in &hits {
        let why = ont.types.get(k).map(|t| crate::ontology::Ontology::where_words(&t.where_all)).unwrap_or_default();
        notes.push(format!("`{}` was checked as a {} (a kind of {}), because {}", input, k, declared, why));
    }
    hits
}

/// What a check says on a link's rule it ran on two inputs whose link it could not look up.
pub const NOT_LOOKED_UP: &str = "treated as linked; the link was not looked up";

/// Whether two inputs' rows are linked, for a link's rule run on both its ends when no effect
/// makes the link (0.3.0 review, O3).
enum Linked {
    Yes,
    /// Not linked, and how the rows say so.
    No(String),
    /// Nothing here can say: the link's table is not read here, or neither row names the other.
    NotLookedUp,
}

/// A value as a key: a string as it is, a number as written; nothing for null or empty.
fn key_text(v: &Json) -> Option<String> {
    match v {
        Json::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Looks the link between two rows up. A link with its own table (`source:` with `from_key` and
/// `to_key`) is linked when that table, read here, has the pair. A link that says `via:` is linked
/// when that field of the row that has it names the other row's key. A link with neither is
/// linked when one row names the other in a field called as the other entity's key
/// (`subscription.plan_id` for `on_plan` to a Plan keyed by `plan_id`), but never by a row's own
/// key: two entities both keyed `id` can't be told apart that way (W135). Otherwise nothing here
/// can say.
fn linked(ont: &Ontology, data: &DataLayer, rel: &crate::ontology::Relationship, f: &ResolvedInput, t: &ResolvedInput) -> Linked {
    if !f.resolved || !t.resolved || f.key.is_empty() || t.key.is_empty() {
        return Linked::NotLookedUp;
    }
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    if let Some(src) = &rel.source {
        return match data.link_pair(rel, &f.key, &t.key) {
            Some(true) => Linked::Yes,
            Some(false) => Linked::No(format!("no row of `{}` has {} and {}", src.table, f.key, t.key)),
            None => Linked::NotLookedUp,
        };
    }
    // `via:` names the field: on the link's start, or else on its end
    if let Some(via) = rel.via.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let Some((holder, other)) = via_holder(ont, rel, via).map(|on_from| if on_from { (f, t) } else { (t, f) }) else { return Linked::NotLookedUp };
        let found = holder.record.iter().find(|(k, _)| k.eq_ignore_ascii_case(via)).map(|(_, v)| v);
        return match found.and_then(key_text) {
            Some(v) if same(&v, &other.key) => Linked::Yes,
            Some(v) => Linked::No(format!("{}'s {} is {}", holder.key, via, v)),
            None => Linked::NotLookedUp,
        };
    }
    // no table and no `via:`: one row names the other by the other's key, never by its own
    let key_field = |ty: &str| ont.type_(ty).and_then(|x| x.key_property());
    for (holder, other, holder_ty, other_ty) in [(f, t, &rel.from, &rel.to), (t, f, &rel.to, &rel.from)] {
        let Some(kf) = key_field(other_ty) else { continue };
        if key_field(holder_ty).map(|own| own.eq_ignore_ascii_case(&kf)).unwrap_or(false) {
            continue;
        }
        let Some(v) = holder.record.get(&kf).and_then(key_text) else { continue };
        return if same(&v, &other.key) { Linked::Yes } else { Linked::No(format!("{}'s {} is {}", holder.key, kf, v)) };
    }
    Linked::NotLookedUp
}

/// Which end of a link holds its `via:` field: `Some(true)` the start, `Some(false)` the end,
/// `None` when neither declares it (E030).
pub fn via_holder(ont: &Ontology, rel: &crate::ontology::Relationship, via: &str) -> Option<bool> {
    let declares = |ty: &str| ont.type_(ty).map(|t| t.properties.keys().any(|p| p.eq_ignore_ascii_case(via))).unwrap_or(false);
    if declares(&rel.from) {
        Some(true)
    } else if declares(&rel.to) {
        Some(false)
    } else {
        None
    }
}

/// Runs an action's plan (`Ontology::check_plan`) against its resolved inputs: every rule on the
/// action, on each input's entity, its parents and its links, the rules of the kinds the inputs'
/// rows were checked as, and what `checks` lists, less what it skips.
fn evaluate_all(ont: &Ontology, data: &DataLayer, action: &ActionDef, plan: &CheckPlan, inputs: &[ResolvedInput], notes: &mut Vec<String>) -> Vec<RuleResult> {
    let recs: IndexMap<String, &ResolvedInput> = inputs.iter().map(|i| (i.name.clone(), i)).collect();
    let mut results = Vec::new();
    for p in &plan.runs {
        let c = p.rule;
        // a kind's rule runs on a row of that kind: an input checked as it, or as a kind of it
        // (one `checks` lists goes on, and says why it does not apply when no row is one)
        if p.conditional() && !p.listed {
            let on = ont.type_(&c.applies_to).map(|t| t.name.clone()).unwrap_or_default();
            if !inputs.iter().any(|ri| ri.checked_as.iter().any(|k| ont.is_a(k, &on))) {
                continue;
            }
        }
        let program = match compile(&c.rule) {
            Ok(p) => p,
            Err(e) => {
                // a rule refused for its size is shown by its start: the answer stays readable
                let rule = if too_big(&c.rule).is_some() { crate::ontology::truncate(&c.rule, 120) } else { c.rule.clone() };
                results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to: vec![], rule, message: "rule does not parse".into(), rationale: c.rationale.clone(), error: Some(e), grade: None, because: String::new(), upgrade: None, note: None, waived: None });
                continue;
            }
        };
        let mut bindings: Vec<(Vec<String>, IndexMap<String, Json>)> = Vec::new();
        // said on each result of this rule (a link's rule on two inputs not looked up as linked)
        let mut link_note: Option<String> = None;

        match ont.kind_of(&c.applies_to) {
            Some(Kind::Type) => {
                let t = ont.type_(&c.applies_to).unwrap();
                // inputs whose rows are of another kind than the rule's: a kind's rule is about
                // that kind's rows only, so for those it does not apply (never "could not evaluate")
                let mut other_kind: Vec<String> = Vec::new();
                for (name, ri) in &recs {
                    // a rule on Sale binds to an input that is a Sale, a kind of Sale, or was checked as one
                    let is = ri.type_name == t.name || ont.is_a(&ri.type_name, &t.name) || ri.checked_as.iter().any(|k| ont.is_a(k, &t.name));
                    if !is && ri.resolved && ont.is_a(&t.name, &ri.type_name) {
                        let what = if ri.checked_as.is_empty() { format!("it matched no kind of {}", ri.type_name) } else { format!("it was checked as {}", ri.checked_as.join(" and ")) };
                        other_kind.push(format!("`{}` = {} is not one ({})", name, if ri.key.is_empty() { "?" } else { ri.key.as_str() }, what));
                    }
                    if is {
                        let mut vars: IndexMap<String, Json> = ri.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                        let rec_json = Json::Object(ri.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                        let deepest = ri.checked_as.first().cloned().unwrap_or(ri.type_name.clone());
                        for n in ont.self_and_ancestors(&deepest) {
                            vars.insert(snake(&n), rec_json.clone());
                        }
                        vars.insert(snake(&t.name), rec_json.clone());
                        vars.insert("self".into(), rec_json);
                        bindings.push((vec![name.clone()], vars));
                    }
                }
                if bindings.is_empty() && !other_kind.is_empty() {
                    notes.push(format!("{} is a rule on {} rows, and {}, so it does not apply here", c.id, t.name, other_kind.join("; ")));
                    continue;
                }
            }
            Some(Kind::Relationship) => {
                let rels = ont.relationship(&c.applies_to);
                for e in &action.effects {
                    if let Some(edge) = &e.create {
                        let matches = rels.iter().any(|r| r.name.eq_ignore_ascii_case(&edge.relationship) || r.qualified().eq_ignore_ascii_case(&edge.relationship));
                        if !matches {
                            continue;
                        }
                        if let (Some(f), Some(t)) = (recs.get(&edge.from), recs.get(&edge.to)) {
                            // the link this effect makes, through its inputs' types (and the kinds
                            // they were checked as): two entities may declare a link of one name
                            let froms: Vec<&str> = std::iter::once(f.type_name.as_str()).chain(f.checked_as.iter().map(|k| k.as_str())).collect();
                            let tos: Vec<&str> = std::iter::once(t.type_name.as_str()).chain(t.checked_as.iter().map(|k| k.as_str())).collect();
                            let rel = match ont.link_for(&edge.relationship, &froms, &tos) {
                                Ok(made) if rels.iter().any(|r| std::ptr::eq(*r, made)) => made,
                                Ok(_) => continue,
                                Err(all) => {
                                    notes.push(format!("{}: `{}` makes `{}`, which is a link of {}, and its inputs `{}`/`{}` ({} → {}) don't say which", c.id, action.name, edge.relationship, crate::ontology::Ontology::link_owners_words(&all), edge.from, edge.to, f.type_name, t.type_name));
                                    continue;
                                }
                            };
                            let fj = Json::Object(f.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                            let tj = Json::Object(t.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                            let mut vars = IndexMap::new();
                            vars.insert(snake(&rel.from), fj.clone());
                            vars.insert(snake(&rel.to), tj.clone());
                            vars.insert("from".into(), fj);
                            vars.insert("to".into(), tj);
                            vars.insert("edge".into(), json!({}));
                            bindings.push((vec![edge.from.clone(), edge.to.clone()], vars));
                        }
                    }
                }
                // no effect makes it, but both its ends are inputs: those two rows (and every input by
                // name), when they are linked. Where the rows say they are not, the rule is about
                // another pair and does not apply; where nothing here can say, it runs, and says so.
                if bindings.is_empty() {
                    if let Some(b) = plan.both_ends.get(&c.id) {
                        if let (Some(f), Some(t)) = (recs.get(&b.from), recs.get(&b.to)) {
                            match linked(ont, data, b.link, f, t) {
                                Linked::No(why) => {
                                    notes.push(format!("{} is a rule on the link `{}`, and `{}` = {} and `{}` = {} are not linked ({}), so it does not apply here", c.id, b.link.qualified(), b.from, f.key, b.to, t.key, why));
                                    continue;
                                }
                                Linked::Yes => {}
                                Linked::NotLookedUp => link_note = Some(NOT_LOOKED_UP.to_string()),
                            }
                            let fj = Json::Object(f.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                            let tj = Json::Object(t.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                            let mut vars: IndexMap<String, Json> = recs.iter().map(|(n, ri)| (n.clone(), Json::Object(ri.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))).collect();
                            vars.insert("action".into(), json!(action.name));
                            vars.insert(snake(&b.link.from), fj.clone());
                            vars.insert(snake(&b.link.to), tj.clone());
                            vars.insert("from".into(), fj);
                            vars.insert("to".into(), tj);
                            vars.insert("edge".into(), json!({}));
                            bindings.push((vec![b.from.clone(), b.to.clone()], vars));
                        }
                    }
                }
                if bindings.is_empty() {
                    if !p.listed {
                        // found through an input's link, but the link the action makes is another
                        // (the rows' kinds said so): never "could not evaluate"
                        notes.push(format!("{} is a rule on the link `{}`, and `{}` makes no such link between its inputs, so it does not apply here", c.id, c.applies_to, action.name));
                        continue;
                    }
                    notes.push(format!("{} applies to relationship `{}` but `{}` creates no such edge; evaluated with action inputs instead", c.id, c.applies_to, action.name));
                }
            }
            _ => {}
        }
        if bindings.is_empty() {
            // action-level: every input is a variable
            let mut vars = IndexMap::new();
            for (name, ri) in &recs {
                vars.insert(name.clone(), Json::Object(ri.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect()));
            }
            vars.insert("action".into(), json!(action.name));
            bindings.push((recs.keys().cloned().collect(), vars));
        }

        for (bound_to, vars) in bindings {
            let labels: Vec<String> = bound_to
                .iter()
                .map(|b| recs.get(b).map(|ri| format!("{}={}", b, if ri.key.is_empty() { "?".into() } else { ri.key.clone() })).unwrap_or(b.clone()))
                .collect();
            match eval(&program, &vars) {
                Ok(true) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: true, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("holds for {}", labels.join(", ")), rationale: c.rationale.clone(), error: None, grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
                Ok(false) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("violated for {}", labels.join(", ")), rationale: c.rationale.clone(), error: None, grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
                Err(e) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("could not evaluate for {}", labels.join(", ")), rationale: c.rationale.clone(), error: Some(e), grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
            }
        }
    }
    results.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.passed.cmp(&b.passed)).then(a.id.cmp(&b.id)));
    results
}

/// "data/orders.csv has no column fraud_hold; read as null (EC-900 reads it)": for each input
/// whose row was read from a file here, the declared fields that file has no column for that a
/// rule which ran on the row reads. Null on purpose (W133): one area adding a field to another's
/// entity breaks no rule. But a rule on it passes or fails on null alone, so the answer says so.
fn missing_column_notes(ont: &Ontology, data: &DataLayer, inputs: &[ResolvedInput], raw: &IndexMap<String, Json>, results: &[RuleResult]) -> Vec<String> {
    // the fields each rule reads, bare (`fraud_hold`) or off a name (`order.fraud_hold`)
    let mut reads: HashMap<&str, Vec<String>> = HashMap::new();
    // (file, column) → the note's words and the rules that read it, in the order found
    let mut found: IndexMap<(String, String), (String, Vec<String>)> = IndexMap::new();
    for ri in inputs.iter().filter(|ri| ri.resolved && !matches!(raw.get(&ri.name), Some(Json::Object(_)))) {
        // the entity its row was read as, the kinds it was checked as, and for a kind that picks
        // its parent's rows, the parent too
        let mut gaps: Vec<(String, crate::data::MissingColumn, String)> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for name in std::iter::once(&ri.type_name).chain(ri.checked_as.iter()) {
            let Some(t) = ont.type_(name) else { continue };
            let base = t.rows_of.as_ref().filter(|_| t.is_where_kind()).and_then(|b| ont.types.get(b));
            for x in std::iter::once(t).chain(base) {
                if seen.contains(&x.name) {
                    continue;
                }
                seen.push(x.name.clone());
                if let Some((file, missing)) = data.missing_columns(x) {
                    gaps.extend(missing.into_iter().map(|m| (file.clone(), m, x.name.clone())));
                }
            }
        }
        if gaps.is_empty() {
            continue;
        }
        for r in results.iter().filter(|r| r.bound_to.contains(&ri.name)) {
            let fields = reads.entry(r.id.as_str()).or_insert_with(|| {
                let Some(c) = ont.constraint(&r.id) else { return Vec::new() };
                match compile(&c.rule) {
                    Ok(p) => variables_of(&p).into_iter().chain(field_reads(&p).into_iter().map(|(_, f)| f)).collect(),
                    Err(_) => Vec::new(),
                }
            });
            for (file, m, on) in &gaps {
                if !fields.contains(&m.field) {
                    continue;
                }
                let words = if m.column == m.field { format!("{} has no column {}; read as null", file, m.column) } else { format!("{} has no column {} (for {}.{}); read as null", file, m.column, on, m.field) };
                let e = found.entry((file.clone(), m.column.clone())).or_insert((words, Vec::new()));
                if !e.1.contains(&r.id) {
                    e.1.push(r.id.clone());
                }
            }
        }
    }
    found.into_values().map(|(words, ids)| format!("{} ({} {} it)", words, ids.join(", "), if ids.len() == 1 { "reads" } else { "read" })).collect()
}

/// "`manual_override` is not in the row passed as `workspace`; read as null (PR-002 reads it)":
/// for each input whose row (passed inline, or an inline `instances:` row) left out a declared
/// field, the ones a rule that ran on it reads. Null on purpose, as a file's missing column is.
fn absent_field_notes(ont: &Ontology, inputs: &[ResolvedInput], results: &[RuleResult]) -> Vec<String> {
    let mut reads: HashMap<&str, Vec<String>> = HashMap::new();
    let mut out = Vec::new();
    for ri in inputs.iter().filter(|ri| !ri.absent.is_empty()) {
        let mut by_field: IndexMap<String, Vec<String>> = IndexMap::new();
        for r in results.iter().filter(|r| r.bound_to.contains(&ri.name)) {
            let fields = reads.entry(r.id.as_str()).or_insert_with(|| {
                let Some(c) = ont.constraint(&r.id) else { return Vec::new() };
                match compile(&c.rule) {
                    Ok(p) => variables_of(&p).into_iter().chain(field_reads(&p).into_iter().map(|(_, f)| f)).collect(),
                    Err(_) => Vec::new(),
                }
            });
            for f in &ri.absent {
                if fields.iter().any(|x| x.eq_ignore_ascii_case(f)) {
                    let e = by_field.entry(f.clone()).or_default();
                    if !e.contains(&r.id) {
                        e.push(r.id.clone());
                    }
                }
            }
        }
        for (f, ids) in by_field {
            let whose = if ri.inline_row { format!("{}'s inline row {} (`instances:`)", ri.type_name, ri.key) } else { format!("the row passed as `{}`", ri.name) };
            out.push(format!("`{}` is not in {}; read as null ({} {} it)", f, whose, ids.join(", "), if ids.len() == 1 { "reads" } else { "read" }));
        }
    }
    out
}

/// A rule that could not be evaluated (a field the record does not have, a
/// row that was not found) never counts as a violation: the answer is
/// `unknown` unless some other rule is plainly violated.
fn verdict_of(results: &[RuleResult]) -> &'static str {
    let violated = |sev: Severity| results.iter().any(|r| !r.passed && r.error.is_none() && r.severity == sev);
    let errored = results.iter().any(|r| !r.passed && r.error.is_some() && r.severity != Severity::Info);
    if violated(Severity::Block) {
        "fail"
    } else if errored {
        "unknown"
    } else if violated(Severity::Warn) {
        "warn"
    } else {
        "pass"
    }
}

/// The main entry point: can this action be taken with these inputs?
pub fn check_action(ont: &Ontology, data: &DataLayer, action_name: &str, raw: &IndexMap<String, Json>) -> Result<CheckReport> {
    check_action_with(ont, data, action_name, raw, &IndexMap::new())
}

/// `check_action` with `kinds`: input name → the kind of entity it is, when that is a kind of the type the action takes.
pub fn check_action_with(ont: &Ontology, data: &DataLayer, action_name: &str, raw: &IndexMap<String, Json>, kinds: &IndexMap<String, String>) -> Result<CheckReport> {
    let action = ont.action(action_name).ok_or_else(|| {
        anyhow!("unknown action `{}`. Known actions: {}", action_name, ont.actions.keys().cloned().collect::<Vec<_>>().join(", "))
    })?;
    let mut notes = Vec::new();
    let mut read = Vec::new();
    let inputs = resolve_inputs(ont, data, action, raw, kinds, &mut notes, &mut read)?;
    let plan = ont.check_plan(action);
    let mut results = evaluate_all(ont, data, action, &plan, &inputs, &mut notes);
    // a waiver lets one row through one rule: on the action, or on the row's entity (format 4)
    apply_waivers(ont, action, &inputs, &mut results, &mut notes);
    // why each rule ran; in a space written before format 3, the ones 0.2.0 did not run here
    let before_3 = ont.format < 3;
    for r in results.iter_mut() {
        if let Some(p) = plan.planned(&r.id) {
            r.because = p.words();
            let ran_in_0_2 = p.because.iter().any(|b| matches!(b.how, "action" | "listed" | "kind"));
            if before_3 && !ran_in_0_2 {
                r.upgrade = Some(format!("runs since 0.3.0 because {}: move it onto the action or add a skip", r.because));
            }
        }
    }
    // a field read as null because its file has no column: a pass on null is not one on a value
    notes.extend(missing_column_notes(ont, data, &inputs, raw, &results));
    // a declared field a row left out (inline, or an inline `instances:` row): null, said
    notes.extend(absent_field_notes(ont, &inputs, &results));
    // what the action skips, each with its reason, said in the answer
    let skipped: Vec<SkippedRule> = plan.skipped.iter().map(|(p, why)| SkippedRule { id: p.rule.id.clone(), name: p.rule.name.clone(), severity: p.rule.severity, reason: why.clone(), decided: skip_who(action, &p.rule.id) }).collect();
    for s in &skipped {
        match &s.decided {
            Some(who) => notes.push(format!("skipped {} ({}): {}", s.id, who, s.reason)),
            None => notes.push(format!("skipped {}: {}", s.id, s.reason)),
        }
    }
    // what a person stands behind: each result's grade, and what was relied on unreviewed
    let mut unverified: Vec<String> = Vec::new();
    let mut unreviewed_rules: Vec<String> = Vec::new();
    // the rules a person imported (not an agent), with who: the summary says so in their words
    let mut imported_rules: HashMap<String, String> = HashMap::new();
    if ont.graded.has_file {
        use crate::trust::Kind as TK;
        for r in results.iter_mut() {
            let st = ont.grade_of(TK::Guardrail, &r.id);
            r.grade = Some(st.word().to_string());
            let why = match (&st.grade, &st.record) {
                (Some(Grade::Proposed), Some(rec)) if crate::trust::imported_by_person(rec) => Some(format!("rule {}: imported by {} ({}), not yet reviewed", r.id, crate::trust::who_said(&rec.by), crate::trust::short_date(&rec.at))),
                (Some(Grade::Proposed), Some(rec)) => Some(format!("rule {}: an agent proposed it ({}) and no person has accepted it", r.id, crate::trust::short_date(&rec.at))),
                (None, Some(rec)) if st.changed => Some(format!("rule {}: changed since it was {} ({}, {}); no person has reviewed the new version", r.id, rec.grade.word(), crate::trust::who_said(&rec.by), crate::trust::short_date(&rec.at))),
                _ => None,
            };
            if let Some(w) = why {
                if let (Some(Grade::Proposed), Some(rec)) = (&st.grade, &st.record) {
                    if crate::trust::imported_by_person(rec) {
                        imported_rules.insert(r.id.clone(), crate::trust::who_said(&rec.by));
                    }
                }
                if !unreviewed_rules.contains(&r.id) {
                    unreviewed_rules.push(r.id.clone());
                    unverified.push(w);
                }
            }
        }
        for t in &read {
            let st = ont.grade_of(TK::Binding, t);
            match (&st.grade, &st.record) {
                (Some(Grade::Proposed), Some(rec)) if crate::trust::imported_by_person(rec) => unverified.push(format!("{} rows were read through a data binding nobody has reviewed (imported by {}, {})", t, crate::trust::who_said(&rec.by), crate::trust::short_date(&rec.at))),
                (Some(Grade::Proposed), Some(rec)) => unverified.push(format!("{} rows were read through a data binding nobody has reviewed (proposed by an agent, {})", t, crate::trust::short_date(&rec.at))),
                (None, Some(rec)) if st.changed => unverified.push(format!("{} rows were read through a data binding that changed since it was {} ({}); nobody has reviewed the new version", t, rec.grade.word(), crate::trust::short_date(&rec.at))),
                _ => {}
            }
        }
    }
    // a key no row matched: rules that needed its fields could not run, so the
    // answer is "unknown", never "blocked" (an agent would repeat a wrong reason)
    let missing: Vec<&ResolvedInput> = inputs.iter().filter(|i| !i.resolved).collect();
    let unknown = !missing.is_empty() && results.iter().any(|r| r.error.is_some() && r.bound_to.iter().any(|b| missing.iter().any(|m| &m.name == b)));
    let verdict = if unknown { "unknown" } else { verdict_of(&results) };

    // suggestions: for inputs involved in blocking failures, try other rows
    let mut suggestions = Vec::new();
    if verdict == "fail" {
        let mut culprit_inputs: Vec<String> = results
            .iter()
            .filter(|r| !r.passed && r.severity == Severity::Block)
            .flat_map(|r| r.bound_to.clone())
            .collect();
        culprit_inputs.sort();
        culprit_inputs.dedup();
        for input in culprit_inputs {
            let Some(ri) = inputs.iter().find(|i| i.name == input) else { continue };
            let Some(t) = ont.type_(&ri.type_name) else { continue };
            if !data.is_local(t) {
                continue;
            }
            // only suggest swaps for inputs that are "the new thing" (not the part being acted on):
            // heuristic — the input participates as `to` of a created edge, or is the only input of its type.
            let is_target = action.effects.iter().any(|e| e.create.as_ref().map(|c| c.to == input || c.from == input).unwrap_or(false));
            let is_part_like = action.effects.iter().any(|e| e.remove.as_ref().map(|c| c.to == input || c.from == input).unwrap_or(false))
                && action.effects.iter().any(|e| e.create.as_ref().map(|c| c.to == input || c.from == input).unwrap_or(false));
            if !is_target || is_part_like {
                continue;
            }
            let candidates = data.instances(&t.name).unwrap_or_default();
            let mut found = 0;
            for cand in candidates {
                let ck = key_of(&cand, t);
                if ck.is_empty() || ck.eq_ignore_ascii_case(&ri.key) {
                    continue;
                }
                let mut alt: Vec<ResolvedInput> = inputs.clone();
                if let Some(slot) = alt.iter_mut().find(|i| i.name == input) {
                    slot.key = ck.clone();
                    slot.record = cand.clone();
                    slot.resolved = true;
                }
                let mut scratch = Vec::new();
                let alt_results = evaluate_all(ont, data, action, &plan, &alt, &mut scratch);
                if verdict_of(&alt_results) != "fail" {
                    suggestions.push(Suggestion { input: input.clone(), replace_with: ck, label: label_of(&cand, t) });
                    found += 1;
                    if found >= 5 {
                        break;
                    }
                }
            }
        }
    }

    let failed_at = |sev: Severity| -> Vec<String> {
        results
            .iter()
            .filter(|r| !r.passed && r.severity == sev)
            .map(|r| match imported_rules.get(&r.id) {
                Some(who) => format!("{} (unreviewed: imported by {})", r.id, who),
                None if unreviewed_rules.contains(&r.id) => format!("{} (unreviewed: an agent proposed this rule and no person has accepted it)", r.id),
                None => r.id.clone(),
            })
            .collect()
    };
    let (blocks, warns, infos) = (failed_at(Severity::Block), failed_at(Severity::Warn), failed_at(Severity::Info));
    let tail = |label: &str, ids: &Vec<String>| if ids.is_empty() { String::new() } else { format!("; {} {}: {}", ids.len(), label, ids.join(", ")) };
    let summary = match verdict {
        "unknown" => {
            let mut parts: Vec<String> = missing.iter().map(|m| format!("`{}` = {} was not found in {} data", m.name, m.key, m.type_name)).collect();
            for r in results.iter().filter(|r| !r.passed && r.error.is_some() && r.severity != Severity::Info) {
                parts.push(format!("{} could not be evaluated ({})", r.id, r.error.clone().unwrap_or_default()));
            }
            format!("{} could not be checked: {}. Fetch the missing rows or fields with your own connector and pass them inline.", action.name, parts.join("; "))
        }
        "pass" if infos.is_empty() => format!("{} may proceed: all {} rules hold.", action.name, results.len()),
        "pass" => format!("{} may proceed{}.", action.name, tail("note(s)", &infos)),
        "warn" => format!("{} may proceed with warnings: {}{}.", action.name, warns.join(", "), tail("note(s)", &infos)),
        _ => format!("{} is blocked by {}{}{}.", action.name, blocks.join(", "), tail("warning(s)", &warns), tail("note(s)", &infos)),
    };
    let summary = if unverified.is_empty() { summary } else { format!("{} Not reviewed by a person: {}.", summary, unverified.join("; ")) };
    // rows read from a sample (format 3): said in the answer, so nobody takes a verdict on sample
    // rows for one on the real ones
    let mut samples: Vec<String> = Vec::new();
    for t in &read {
        if let Some(n) = data.sample_note(t) {
            let line = format!("{}: {}", t, n);
            if !samples.contains(&line) {
                samples.push(line);
            }
        }
    }
    notes.extend(samples.iter().cloned());
    let summary = if samples.is_empty() { summary } else { format!("{} Read from sample rows, not the real ones: {}.", summary, samples.iter().map(|x| x.trim_end_matches('.')).collect::<Vec<_>>().join("; ")) };

    Ok(CheckReport {
        action: action.name.clone(),
        verdict: verdict.to_string(),
        summary,
        inputs,
        results,
        requires_approval_from: action.requires_approval_from.clone(),
        side_effects: action.side_effects.clone(),
        suggestions,
        notes,
        unverified,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implies_is_only_special_outside_strings() {
        assert_eq!(desugar("tier == 1 implies audited"), "!(tier == 1) || (audited)");
        assert_eq!(desugar("a implies b implies c"), "!(a) || (!(b) || (c))");
        assert_eq!(desugar(r#"order_id != "a implies b""#), r#"order_id != "a implies b""#);
        assert_eq!(desugar(r#"note == 'x implies y' implies ok"#), r#"!(note == 'x implies y') || (ok)"#);
    }

    #[test]
    fn a_rule_that_cannot_run_is_unknown_unless_another_is_plainly_violated() {
        let errored = RuleResult { id: "A".into(), name: "a".into(), severity: Severity::Block, passed: false, error: Some("no such key".into()), message: String::new(), rationale: String::new(), bound_to: vec![], applies_to: String::new(), rule: String::new(), grade: None, because: String::new(), upgrade: None, note: None, waived: None };
        let violated = RuleResult { id: "B".into(), name: "b".into(), severity: Severity::Block, passed: false, error: None, message: String::new(), rationale: String::new(), bound_to: vec![], applies_to: String::new(), rule: String::new(), grade: None, because: String::new(), upgrade: None, note: None, waived: None };
        let fine = RuleResult { id: "C".into(), name: "c".into(), severity: Severity::Warn, passed: true, error: None, message: String::new(), rationale: String::new(), bound_to: vec![], applies_to: String::new(), rule: String::new(), grade: None, because: String::new(), upgrade: None, note: None, waived: None };
        assert_eq!(verdict_of(&[errored.clone(), fine.clone()]), "unknown");
        assert_eq!(verdict_of(&[errored, violated]), "fail");
        assert_eq!(verdict_of(&[fine]), "pass");
    }

    #[test]
    fn an_unreviewed_rule_still_blocks_and_the_answer_says_it_is_unreviewed() {
        use crate::trust::{fingerprint, things, Kind as TK};
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce");
        let (ont, _) = crate::load_ontology(&src).unwrap();
        let data = DataLayer::new(&ont);
        let inputs: IndexMap<String, Json> = [("order".to_string(), json!("ORD-1001"))].into_iter().collect();
        let plain = check_action(&ont, &data, "cancel_order", &inputs).unwrap();
        assert_eq!(plain.verdict, "fail");
        assert!(plain.unverified.is_empty() && plain.results.iter().all(|r| r.grade.is_none()), "no trust.yaml, no grades");
        // the same space with EC-001 and the Order binding proposed by an agent
        let mut graded = crate::load_ontology(&src).unwrap().0;
        let rec = |v: &Json| crate::schema::TrustRecord { grade: crate::schema::Grade::Proposed, by: "agent via MCP".into(), at: "2026-11-24".into(), of: fingerprint(v), against: None, note: None };
        let mut book = crate::schema::TrustBook::default();
        book.guardrails.insert("EC-001".into(), rec(&things(&graded, TK::Guardrail)["EC-001"]));
        book.bindings.insert("Order".into(), rec(&things(&graded, TK::Binding)["Order"]));
        graded.set_trust(Some(book));
        let data = DataLayer::new(&graded);
        let rep = check_action(&graded, &data, "cancel_order", &inputs).unwrap();
        assert_eq!(rep.verdict, plain.verdict, "the verdict does not change");
        let ec = rep.results.iter().find(|r| r.id == "EC-001").unwrap();
        assert_eq!(ec.grade.as_deref(), Some("proposed"));
        assert!(rep.unverified.iter().any(|u| u.starts_with("rule EC-001")), "{:?}", rep.unverified);
        assert!(rep.unverified.iter().any(|u| u.starts_with("Order rows were read through a data binding nobody has reviewed")), "{:?}", rep.unverified);
        assert!(rep.summary.contains("blocked by EC-001 (unreviewed: an agent proposed this rule"), "{}", rep.summary);
        // a pass over rows read through the proposed binding is still a pass
        let ok: IndexMap<String, Json> = [("order".to_string(), json!("ORD-1002"))].into_iter().collect();
        let rep = check_action(&graded, &data, "cancel_order", &ok).unwrap();
        let before = check_action(&ont, &DataLayer::new(&ont), "cancel_order", &ok).unwrap();
        assert_eq!(rep.verdict, before.verdict);
    }

    /// Refused in words before the parser sees it: 30,000 brackets overflowed the stack. Brackets
    /// inside a string do not count, and `implies` counts once written out.
    #[test]
    fn a_rule_too_deep_or_too_long_is_refused_in_words_before_it_is_parsed() {
        let nest = |n: usize| format!("{}a{}", "(".repeat(n), ")".repeat(n));
        let err = |r: &str| compile(r).err().unwrap_or_default();
        assert_eq!(err(&nest(30_000)), "it is 60001 characters long; a rule may be 4096 at most: split it into several rules");
        assert_eq!(err(&nest(2_000)), "it nests brackets 2000 deep; a rule may nest 32 at most");
        assert_eq!(err(&format!("size({}1{}) > 0", "[".repeat(40), "]".repeat(40))), "it nests brackets 41 deep; a rule may nest 32 at most");
        assert_eq!(err(&format!("a{}", "x".repeat(5000))), "it is 5001 characters long; a rule may be 4096 at most: split it into several rules");
        assert!(err(&format!("{}a", "a implies ".repeat(40))).starts_with("it nests brackets 40 deep once each `implies` is written out"), "{}", err(&format!("{}a", "a implies ".repeat(40))));
        assert_eq!(too_big(&nest(MAX_RULE_DEPTH)), None);
        assert!(too_big(&nest(MAX_RULE_DEPTH + 1)).is_some());
        assert_eq!(too_big(&format!("name == \"{}\"", "(".repeat(100))), None, "brackets in a string are words");
        assert_eq!(too_big(&"a".repeat(MAX_RULE_CHARS)), None);
        assert_eq!(too_big(&"é".repeat(MAX_RULE_CHARS)), None, "characters, not bytes");
        assert_eq!(too_big(")) && ((a"), None, "a stray closing bracket is the parser's to report");
        // a rule at the limit parses and runs on the main thread's 8 MB (the CLI, MCP over stdio;
        // a request's thread has more), in a debug build too
        let at_limit = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || holds(&nest(MAX_RULE_DEPTH), json!({ "a": true })))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(at_limit, Ok(true));
        assert_eq!(holds("(((a implies b)))", json!({ "a": true, "b": true })), Ok(true));
    }

    fn holds(rule: &str, vars: Json) -> Result<bool, String> {
        let p = compile(rule)?;
        let v: IndexMap<String, Json> = vars.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        eval(&p, &v)
    }

    #[test]
    fn implies_in_brackets_reads_as_it_does_without_them() {
        let rule = r#"(status == "closed" implies reopened_by != "")"#;
        let bare = r#"status == "closed" implies reopened_by != """#;
        for (vars, want) in [
            (json!({ "status": "open", "reopened_by": "" }), true),
            (json!({ "status": "closed", "reopened_by": "Priya" }), true),
            (json!({ "status": "closed", "reopened_by": "" }), false),
        ] {
            assert_eq!(holds(bare, vars.clone()), Ok(want), "{} {}", bare, vars);
            assert_eq!(holds(rule, vars.clone()), Ok(want), "{} {}", rule, vars);
        }
        assert_eq!(desugar(rule), r#"(!(status == "closed") || (reopened_by != ""))"#);
        // inside a call, beside other parts, negated, and never inside a string
        assert_eq!(holds("(a implies b) && c", json!({ "a": true, "b": false, "c": true })), Ok(false));
        assert_eq!(holds("(a implies b) && c", json!({ "a": false, "b": false, "c": true })), Ok(true));
        assert_eq!(holds("!(a implies b)", json!({ "a": true, "b": false })), Ok(true));
        assert_eq!(holds("items.all(i, i.ok implies i.n > 0)", json!({ "items": [{ "ok": true, "n": 2 }, { "ok": false, "n": 0 }] })), Ok(true));
        assert_eq!(holds("items.all(i, i.ok implies i.n > 0)", json!({ "items": [{ "ok": true, "n": 0 }] })), Ok(false));
        assert_eq!(holds(r#"note != "x implies y" implies ok"#, json!({ "note": "z", "ok": true })), Ok(true));
        assert_eq!(desugar(r#"name in ["a implies b", "c"]"#), r#"name in ["a implies b", "c"]"#);
    }

    #[test]
    fn an_integer_and_a_decimal_are_numbers_together() {
        assert_eq!(holds("max_weight * 1.1 > 32.0", json!({ "max_weight": 30 })), Ok(true));
        assert_eq!(holds("max_weight * 1.1 <= 32", json!({ "max_weight": 30 })), Ok(false));
        assert_eq!(holds("qty + 0.5 == 3.5 && 10 - price < 7 && total / 2.0 == 2.5 && 1.5 * qty == 4.5", json!({ "qty": 3, "price": 3.5, "total": 5 })), Ok(true));
        // two integers stay integers; strings and lists add as before; a comprehension too
        assert_eq!(holds("7 / 2 == 3 && 7 % 2 == 1", json!({})), Ok(true));
        assert_eq!(holds(r#"a + "b" == "ab" && [1] + [2] == [1, 2]"#, json!({ "a": "a" })), Ok(true));
        assert_eq!(holds("items.map(i, i * 2.5) == [2.5, 5.0] && items.filter(i, i > 1) == [2]", json!({ "items": [1, 2] })), Ok(true));
    }

    #[test]
    fn a_kinds_own_fields_are_typed_on_rows_read_through_its_parent() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-kind-typed-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in [
            ("ontology.yaml", "name: kinds\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: d\n"),
            ("data/sales.csv", "sale_id,kind,amount,Promo_Active,promo_pct,promo_note\nS1,promo,10,true,12,spring\nS2,promo,10,false,4,\nS3,plain,10,,,\n"),
            ("types/sale.yaml", "type: Sale\ndescription: s\nproperties: { sale_id: { type: string, key: true }, kind: string, amount: number }\nsource: { connection: files, table: sales, key: sale_id }\n"),
            ("types/promo_sale.yaml", "type: PromoSale\ndescription: p\nextends: Sale\nwhere: { kind: promo }\nproperties: { promo_active: boolean, promo_pct: integer, promo_note: string }\n"),
            ("actions/refund.yaml", "action: refund\ndescription: Refund a sale.\ninputs: { sale: Sale }\n"),
            ("constraints/promo.yaml", "constraints:\n  - { id: P-1, name: an active promo, applies_to: PromoSale, rule: 'promo_active == true && promo_pct * 1.5 > 10.0', severity: block, rationale: r }\n"),
        ] {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let data = DataLayer::new(&ont);
        let s1 = data.find("PromoSale", "S1").unwrap().unwrap();
        assert_eq!((s1.get("promo_active"), s1.get("promo_pct"), s1.get("promo_note")), (Some(&json!(true)), Some(&json!(12)), Some(&json!("spring"))), "{:?}", s1);
        assert!(!s1.contains_key("Promo_Active"), "the field's own name, as the parent's fields get: {:?}", s1);
        let all = data.instances("PromoSale").unwrap();
        assert_eq!(all.iter().map(|r| r["promo_active"].clone()).collect::<Vec<_>>(), vec![json!(true), json!(false)]);
        assert_eq!(all[1]["promo_note"], json!(""), "an empty cell is left as it was");
        // an action that takes a Sale, the row checked as a PromoSale by its `where`
        let one = |key: &str| check_action(&ont, &data, "refund", &[("sale".to_string(), json!(key))].into_iter().collect()).unwrap();
        let r1 = one("S1");
        assert_eq!(r1.verdict, "pass", "{:?}", r1.results);
        let r2 = one("S2");
        assert_eq!(r2.verdict, "fail", "{:?}", r2.results);
        assert!(r2.results.iter().all(|r| r.error.is_none()), "{:?}", r2.results);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rule_a_person_imported_is_unreviewed_in_their_name_not_an_agents() {
        use crate::trust::{fingerprint, things, Kind as TK};
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce");
        let mut graded = crate::load_ontology(&src).unwrap().0;
        // `lorefile import --from-sheets … --by Priya` grades what it writes proposed, by Priya
        let rec = |v: &Json| crate::schema::TrustRecord { grade: crate::schema::Grade::Proposed, by: "Priya via CLI".into(), at: "2026-11-24".into(), of: fingerprint(v), against: None, note: None };
        let mut book = crate::schema::TrustBook::default();
        book.guardrails.insert("EC-001".into(), rec(&things(&graded, TK::Guardrail)["EC-001"]));
        book.bindings.insert("Order".into(), rec(&things(&graded, TK::Binding)["Order"]));
        graded.set_trust(Some(book));
        let data = DataLayer::new(&graded);
        let inputs: IndexMap<String, Json> = [("order".to_string(), json!("ORD-1001"))].into_iter().collect();
        let rep = check_action(&graded, &data, "cancel_order", &inputs).unwrap();
        assert_eq!(rep.results.iter().find(|r| r.id == "EC-001").unwrap().grade.as_deref(), Some("proposed"), "still proposed: nobody reviewed it");
        assert!(rep.unverified.iter().any(|u| u == "rule EC-001: imported by Priya (24 Nov), not yet reviewed"), "{:?}", rep.unverified);
        assert!(rep.unverified.iter().any(|u| u.contains("data binding nobody has reviewed (imported by Priya, 24 Nov)")), "{:?}", rep.unverified);
        assert!(rep.summary.contains("blocked by EC-001 (unreviewed: imported by Priya)"), "{}", rep.summary);
        let all = format!("{} {:?}", rep.summary, rep.unverified);
        assert!(!all.contains("agent"), "a person's import is never worded as an agent's: {}", all);
    }
}
