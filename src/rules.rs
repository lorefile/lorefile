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

/// The rule language's own shorthands (0.3.4), written out as plain CEL: `count(xs, x, P)` is
/// `(xs).filter(x, P).size()`, `exists(xs, x, P)` is `(xs).exists(x, P)`, `all(xs, x, P)` is
/// `(xs).all(x, P)`, and `duration("7d")` is `duration("168h")` (CEL knows hours, not days).
pub fn sugar(text: &str) -> String {
    let mut out = text.to_string();
    // innermost first: a shorthand inside another is written out on the next pass
    for _ in 0..16 {
        match sugar_once(&out) {
            Some((next, _)) => out = next,
            None => break,
        }
    }
    days_to_hours(&out)
}

/// The shorthands a rule is written with (format 4), found by the same code that writes them out:
/// `count(xs, x, P)`, a free `exists(xs, x, P)` or `all(xs, x, P)` (CEL's own `xs.exists(x, P)` is
/// not one), and `duration("7d")` (a duration in days; `duration("168h")` is CEL's own).
pub fn shorthands(rule: &str) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    // a rule refused before it is parsed (too long, nested too deep: E009) is never written out,
    // and walking it here would recurse as deep as it nests
    if too_big(rule).is_some() {
        return out;
    }
    let mut s = desugar(rule);
    for _ in 0..16 {
        match sugar_once(&s) {
            Some((next, name)) => {
                let w = match name {
                    "count" => "`count(xs, x, P)`",
                    "exists" => "`exists(xs, x, P)`",
                    _ => "`all(xs, x, P)`",
                };
                if !out.contains(&w) {
                    out.push(w);
                }
                s = next;
            }
            None => break,
        }
    }
    if days_to_hours(&s) != s {
        out.push("`duration(\"7d\")`");
    }
    out
}

/// What a guardrail's rule and its `sql:` say that format 4 (Lorefile 0.3.4) brought to the rule
/// language: Lorefile's own functions it calls, the shorthands it is written with, and a `{{…}}`
/// template in its `sql:`, which 0.3.4 fills in and runs inside a check (0.3.3 never ran `sql:`).
/// A `sql:` with no `{{` does not count: no version runs it in a check. The one helper the compiled
/// space (`Ontology::format_needed`) and an import's files (`format4::needs_4`) both ask.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RuleFormat4 {
    /// Lorefile's own functions of format 4 the rule calls, in `OWN_FUNCTIONS` order (format 5's,
    /// `FORMAT_5_FUNCTIONS`, are left out).
    pub functions: Vec<&'static str>,
    /// The shorthands, as `shorthands` names them.
    pub shorthands: Vec<&'static str>,
    /// The `sql:` holds a `{{…}}` template.
    pub template: bool,
}

impl RuleFormat4 {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.shorthands.is_empty() && !self.template
    }
}

pub fn rule_format_4(rule: &str, sql: Option<&str>) -> RuleFormat4 {
    let called: Vec<String> = match compile(rule) {
        Ok(p) => p.references().functions().into_iter().map(|f| f.to_string()).collect(),
        // a rule that doesn't parse (E009) is read as text: each `name(` outside quotes and not after a `.`
        Err(_) => calls_in_text(rule),
    };
    RuleFormat4 {
        // `filled` and `round` came with format 5: a rule that calls one does not make a space format 4
        functions: OWN_FUNCTIONS.iter().copied().filter(|f| !FORMAT_5_FUNCTIONS.contains(f) && called.iter().any(|c| c == f)).collect(),
        shorthands: shorthands(rule),
        template: sql.map(|s| s.contains("{{")).unwrap_or(false),
    }
}

/// Each `name(` in a rule's text, outside quotes, not a method (`xs.all(`): what a rule that does
/// not parse seems to call.
fn calls_in_text(rule: &str) -> Vec<String> {
    let bytes = rule.as_bytes();
    let mut out: Vec<String> = Vec::new();
    scan(rule, |i, _| {
        if bytes[i] == b'(' {
            let mut j = i;
            while j > 0 && (bytes[j - 1].is_ascii_alphanumeric() || bytes[j - 1] == b'_') {
                j -= 1;
            }
            if j < i && (j == 0 || bytes[j - 1] != b'.') {
                out.push(rule[j..i].to_string());
            }
        }
        false
    });
    out
}

/// The functions a rule may call with three arguments as a shorthand (format 4): `count(xs, x, P)`,
/// `exists(xs, x, P)` and `all(xs, x, P)`, each written out as CEL before it runs.
pub const SHORTHANDS: [&str; 3] = ["count", "exists", "all"];

/// One `count(`, `exists(` or `all(` with three arguments, written out, and which it was; `None`
/// when there is none.
fn sugar_once(s: &str) -> Option<(String, &'static str)> {
    let bytes = s.as_bytes();
    let mut hit: Option<(usize, usize, &'static str)> = None;
    scan(s, |i, _| {
        for name in SHORTHANDS {
            let n = name.len();
            if bytes[i..].starts_with(name.as_bytes()) && bytes.get(i + n) == Some(&b'(') {
                let before = if i == 0 { b' ' } else { bytes[i - 1] };
                if !(before.is_ascii_alphanumeric() || before == b'_' || before == b'.') {
                    hit = Some((i, i + n, name));
                    return true;
                }
            }
        }
        false
    });
    let (start, open, name) = hit?;
    // the matching close bracket, and the commas at its own level
    let inner_start = open + 1;
    let mut depth = 0i32;
    let mut close = None;
    let mut commas = Vec::new();
    scan(&s[open..], |i, d| {
        let c = bytes[open + i];
        if c == b'(' && d == 0 && i == 0 {
            depth = 1;
            return false;
        }
        if depth == 1 && d == 1 && c == b',' {
            commas.push(open + i);
        }
        // `scan` gives a closing bracket the depth outside it
        if c == b')' && d == 0 && i > 0 {
            close = Some(open + i);
            return true;
        }
        false
    });
    let close = close?;
    if commas.len() != 2 {
        return None;
    }
    let a = s[inner_start..commas[0]].trim();
    let x = s[commas[0] + 1..commas[1]].trim();
    let p = s[commas[1] + 1..close].trim();
    let body = match name {
        "count" => format!("({}).filter({}, {}).size()", a, x, p),
        "exists" => format!("({}).exists({}, {})", a, x, p),
        _ => format!("({}).all({}, {})", a, x, p),
    };
    Some((format!("{}{}{}", &s[..start], body, &s[close + 1..]), name))
}

/// `duration("7d")` → `duration("168h")`, `duration("1.5d")` → `duration("36h")`.
fn days_to_hours(s: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"duration\(\s*(["'])(\d+(?:\.\d+)?)d(["'])\s*\)"#).unwrap());
    re.replace_all(s, |c: &regex::Captures| {
        let days: f64 = c[2].parse().unwrap_or(0.0);
        let hours = days * 24.0;
        let h = if hours.fract() == 0.0 { format!("{}", hours as i64) } else { format!("{}", hours) };
        format!("duration({}{}h{})", &c[1], h, &c[3])
    })
    .to_string()
}

pub fn compile(rule: &str) -> Result<Program, String> {
    if let Some(why) = too_big(rule) {
        return Err(why);
    }
    let text = sugar(&desugar(rule));
    // each `implies` is spelled out in brackets: `a implies b implies c` is `!(a) || (!(b) || (c))`
    let d = bracket_depth(&text);
    if d > MAX_RULE_DEPTH {
        return Err(format!("it nests brackets {} deep once each `implies` is written out as `!(…) || (…)`; a rule may nest {} at most", d, MAX_RULE_DEPTH));
    }
    Program::compile(&text).map_err(|e| e.to_string())
}

/// The functions and macros a rule may call: CEL's own, and Lorefile's arithmetic.
pub const KNOWN_FUNCTIONS: [&str; 44] = [
    "size", "contains", "startsWith", "endsWith", "matches", "string", "int", "uint", "double", "bytes", "bool", "type", "dyn",
    "timestamp", "duration", "getFullYear", "getMonth", "getDate", "getDayOfMonth", "getDayOfWeek", "getDayOfYear", "getHours", "getMinutes", "getSeconds", "getMilliseconds",
    "has", "all", "exists", "exists_one", "map", "filter", "max", "min",
    // Lorefile's own (0.3.4): the clock in the space's time zone, two spans overlapping, one row's linked rows, a duration in days,
    // a metric's value the agent passed, a definition in this or another space and whether a person accepted it
    "today", "now", "overlaps", "rows", "days", "metric", "defined", "accepted",
    // Lorefile's own (format 5): whether a value is there, and a number rounded half away from zero
    "filled", "round",
    // format 5, from 0.4.11 (#114): a function the app running Lorefile gives, called by name
    "app",
];

/// Lorefile's own functions (the last of `KNOWN_FUNCTIONS`): their errors are written in words that
/// name the function themselves, so a check's answer shows them without CEL's "Error executing
/// function 'metric':" in front. The first eight came with format 4, and a rule that calls one
/// marks its space format 4 (`rule_format_4`); `filled` and `round` came with format 5
/// (`FORMAT_5_FUNCTIONS`), and `rule_format_4` leaves them out. `app` (#114) is listed here too: its
/// errors are the app's own sentence, or Lorefile's saying the app gave no such function.
pub const OWN_FUNCTIONS: [&str; 11] = ["today", "now", "overlaps", "rows", "days", "metric", "defined", "accepted", "filled", "round", "app"];

/// Lorefile's own functions that came with format 5 (spec D2): a rule that calls one needs format 5,
/// never format 4. `app` joined in 0.4.11 (#114): the maintainer decided it is a normal part of
/// format 5, not a preview, the one rule function a 0.4.x release adds (STABILITY.md, rule 1).
pub const FORMAT_5_FUNCTIONS: [&str; 3] = ["filled", "round", "app"];

/// The functions a compiled rule calls that the rule language doesn't have (`now`, before 0.3.4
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

/// Every `rows(name, "Link")` a compiled rule calls, as (name, link); a call that is not that shape
/// is `("", "")`, which `validate` says is wrong.
pub fn rows_calls(p: &Program) -> Vec<(String, String)> {
    use cel::common::ast::{EntryExpr, Expr, LiteralValue};
    fn walk(e: &cel::IdedExpr, out: &mut Vec<(String, String)>) {
        match &e.expr {
            Expr::Call(c) => {
                if c.func_name == "rows" && c.target.is_none() {
                    match (c.args.first().map(|a| &a.expr), c.args.get(1).map(|a| &a.expr), c.args.len()) {
                        (Some(Expr::Ident(n)), Some(Expr::Literal(LiteralValue::String(l))), 2) => out.push((n.clone(), l.to_string())),
                        _ => out.push((String::new(), String::new())),
                    }
                }
                if let Some(t) = &c.target {
                    walk(t, out);
                }
                c.args.iter().for_each(|a| walk(a, out));
            }
            Expr::Select(s) => walk(&s.operand, out),
            Expr::Comprehension(c) => {
                for x in [&c.iter_range, &c.accu_init, &c.loop_cond, &c.loop_step, &c.result] {
                    walk(x, out);
                }
            }
            Expr::List(l) => l.elements.iter().for_each(|x| walk(x, out)),
            Expr::Map(m) => {
                for en in &m.entries {
                    if let EntryExpr::MapEntry(me) = &en.expr {
                        walk(&me.key, out);
                        walk(&me.value, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(p.expression(), &mut out);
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
    if let Some(v) = date_math(&a, &b, 1) {
        return v;
    }
    a + b
}

fn num_sub(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let (a, b) = two(&args);
    if let Some(v) = date_math(&a, &b, -1) {
        return v;
    }
    a - b
}

// ---------------- the clock and dates (0.3.4) ----------------

thread_local! {
    /// The space's time zone for `today()` (`time_zone:` in ontology.yaml; UTC when it says none),
    /// set by the check that is evaluating.
    static ZONE: std::cell::Cell<Option<chrono_tz::Tz>> = const { std::cell::Cell::new(None) };
}

/// Sets the time zone `today()` reads while a check evaluates its rules.
pub fn set_zone(z: Option<chrono_tz::Tz>) {
    ZONE.with(|c| c.set(z));
}

#[cfg(test)]
thread_local! {
    /// The day a test's thread is on, for a test that spans several.
    pub(crate) static TEST_NOW: std::cell::Cell<Option<chrono::DateTime<chrono::Utc>>> = const { std::cell::Cell::new(None) };
}

/// Now: the system clock, or `LOREFILE_NOW` (an RFC 3339 time) so a test or a what-if runs on a
/// fixed day.
pub fn clock_now() -> chrono::DateTime<chrono::Utc> {
    #[cfg(test)]
    if let Some(t) = TEST_NOW.with(|t| t.get()) {
        return t;
    }
    std::env::var("LOREFILE_NOW").ok().and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok()).map(|d| d.with_timezone(&chrono::Utc)).unwrap_or_else(chrono::Utc::now)
}

/// `today()`: the date in the space's time zone, as text a date field compares with (`2026-12-01`).
fn fn_today(cel::extractors::Arguments(_args): cel::extractors::Arguments) -> cel::ResolveResult {
    let now = clock_now();
    let d = match ZONE.with(|c| c.get()) {
        Some(z) => now.with_timezone(&z).date_naive(),
        None => now.date_naive(),
    };
    Ok(Value::String(Arc::new(d.format("%Y-%m-%d").to_string())))
}

/// `now()`: the instant, in UTC, as text a datetime field compares with (`2026-12-01T13:45:00Z`).
fn fn_now(cel::extractors::Arguments(_args): cel::extractors::Arguments) -> cel::ResolveResult {
    Ok(Value::String(Arc::new(clock_now().format("%Y-%m-%dT%H:%M:%SZ").to_string())))
}

/// A date (`2026-11-20`, midnight in the space's zone) or a datetime (RFC 3339, or without a zone,
/// read as UTC) as an instant; a timestamp as it is.
fn as_instant(v: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    match v {
        Value::Timestamp(t) => Some(t.with_timezone(&chrono::Utc)),
        Value::String(s) => {
            let s = s.trim();
            if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
                return Some(d.with_timezone(&chrono::Utc));
            }
            if let Ok(d) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")) {
                return Some(d.and_utc());
            }
            let day = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
            let midnight = day.and_hms_opt(0, 0, 0)?;
            Some(match ZONE.with(|c| c.get()) {
                Some(z) => midnight.and_local_timezone(z).earliest().map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_else(|| midnight.and_utc()),
                None => midnight.and_utc(),
            })
        }
        _ => None,
    }
}

fn is_date_only(v: &Value) -> bool {
    matches!(v, Value::String(s) if chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok())
}

/// Arithmetic on dates written as text: two dates (or datetimes) subtract to a duration
/// (`today() - asked_on > duration("5d")`), and a date plus or minus a duration is a date
/// (`trial_started_on + duration("30d")`), a datetime one a datetime. `None` when neither side is
/// one, so numbers and CEL's own durations and timestamps add as before.
fn date_math(a: &Value, b: &Value, sign: i32) -> Option<cel::ResolveResult> {
    let as_text = |v: &Value| matches!(v, Value::String(_));
    match (a, b) {
        (x, y) if sign < 0 && (as_text(x) || as_text(y)) && !matches!(y, Value::Duration(_)) => {
            let (ta, tb) = (as_instant(x)?, as_instant(y)?);
            Some(Ok(Value::Duration(ta - tb)))
        }
        (x, Value::Duration(d)) if as_text(x) => {
            let t = as_instant(x)?;
            let moved = if sign > 0 { t + *d } else { t - *d };
            Some(Ok(Value::String(Arc::new(if is_date_only(x) {
                match ZONE.with(|c| c.get()) {
                    Some(z) => moved.with_timezone(&z).date_naive().format("%Y-%m-%d").to_string(),
                    None => moved.date_naive().format("%Y-%m-%d").to_string(),
                }
            } else {
                moved.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            }))))
        }
        _ => None,
    }
}

/// `days(d)`: a duration in whole days, so `days(today() - asked_on) > 5` reads as it says.
fn fn_days(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    match args.first() {
        Some(Value::Duration(d)) => Ok(Value::Int(d.num_days())),
        Some(other) => Err(cel::ExecutionError::function_error("days", format!("days() needs a duration (today() - a date), not {:?}", other))),
        None => Err(cel::ExecutionError::function_error("days", "days() needs a duration")),
    }
}

/// `overlaps(a_start, a_end, b_start, b_end)`: whether two spans of dates or datetimes share any
/// moment. An empty or null end is still going; an empty start is from always.
fn fn_overlaps(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    if args.len() != 4 {
        return Err(cel::ExecutionError::function_error("overlaps", "overlaps() takes four dates: a_start, a_end, b_start, b_end"));
    }
    let open = |v: &Value| matches!(v, Value::Null) || matches!(v, Value::String(s) if s.trim().is_empty());
    let at = |v: &Value, what: &str| -> Result<Option<chrono::DateTime<chrono::Utc>>, cel::ExecutionError> {
        if open(v) {
            return Ok(None);
        }
        as_instant(v).map(Some).ok_or_else(|| cel::ExecutionError::function_error("overlaps", format!("overlaps(): {} is not a date or a datetime", what)))
    };
    let (a0, a1, b0, b1) = (at(&args[0], "a_start")?, at(&args[1], "a_end")?, at(&args[2], "b_start")?, at(&args[3], "b_end")?);
    // a span that ends on a date runs to the end of that day
    let end = |v: &Value, t: Option<chrono::DateTime<chrono::Utc>>| t.map(|x| if is_date_only(v) { x + chrono::Duration::days(1) } else { x });
    let (a1, b1) = (end(&args[1], a1), end(&args[3], b1));
    let starts_before_other_ends = |s: Option<chrono::DateTime<chrono::Utc>>, e: Option<chrono::DateTime<chrono::Utc>>| match (s, e) {
        (Some(s), Some(e)) => s < e,
        _ => true,
    };
    Ok(Value::Bool(starts_before_other_ends(a0, b1) && starts_before_other_ends(b0, a1)))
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
#[cfg(test)]
pub fn eval(program: &Program, vars: &IndexMap<String, Json>) -> Result<bool, String> {
    eval_expr(program.expression(), vars)
}

/// `eval` of an expression (a rule with its `rows(…)` already replaced by their lists).
pub fn eval_expr(e: &cel::IdedExpr, vars: &IndexMap<String, Json>) -> Result<bool, String> {
    let mut ctx = Context::default();
    for (k, v) in vars {
        ctx.add_variable_from_value(k.clone(), json_to_cel(v));
    }
    let _ = ctx.add_function(NUMERIC[0].1, num_add);
    let _ = ctx.add_function(NUMERIC[1].1, num_sub);
    let _ = ctx.add_function(NUMERIC[2].1, num_mul);
    let _ = ctx.add_function(NUMERIC[3].1, num_div);
    let _ = ctx.add_function("today", fn_today);
    let _ = ctx.add_function("now", fn_now);
    let _ = ctx.add_function("overlaps", fn_overlaps);
    let _ = ctx.add_function("days", fn_days);
    let _ = ctx.add_function("metric", fn_metric);
    let _ = ctx.add_function("defined", fn_defined);
    let _ = ctx.add_function("accepted", fn_accepted);
    let _ = ctx.add_function("filled", fn_filled);
    let _ = ctx.add_function("round", fn_round);
    let _ = ctx.add_function("app", fn_app);
    let expr = numeric(e, &mut Vec::new());
    APP_FAILED.with(|f| *f.borrow_mut() = None);
    let out = ctx.resolve(&expr);
    // an app function that failed decides the answer, even where CEL's `||` or `&&` would have
    // answered without it: the rule is unknown, never a pass (#114)
    if let Some(why) = APP_FAILED.with(|f| f.borrow_mut().take()) {
        return Err(why);
    }
    match out {
        Ok(Value::Bool(b)) => Ok(b),
        Ok(other) => Err(format!("rule returned {:?}, expected true/false", other)),
        Err(e) => Err(error_words(e)),
    }
}

/// An evaluation error in words. One of Lorefile's own functions says what is wrong itself
/// ("metric() needs the value of metric `x`: …"), without CEL's "Error executing function 'x':".
fn error_words(e: cel::ExecutionError) -> String {
    match e {
        cel::ExecutionError::FunctionError { function, message } if OWN_FUNCTIONS.contains(&function.as_str()) => message,
        other => other.to_string(),
    }
}

// ---------------- metric values and other spaces (0.3.4) ----------------

thread_local! {
    /// The values of metrics the agent passed with a check (`metrics: {name: value}`): what
    /// `metric("name")` reads. Lorefile never computes a metric.
    static METRICS: std::cell::RefCell<IndexMap<String, Json>> = std::cell::RefCell::new(IndexMap::new());
    /// The folder of the space a check runs in, for `defined()` and `accepted()`, and the spaces
    /// read beside it during that check.
    static SPACE: std::cell::RefCell<Option<CheckSpaces>> = const { std::cell::RefCell::new(None) };
}

/// The folder of the space a check runs in, and what a check read beside it so far: each name's folder (`None`
/// for a name no space has), each folder's space, and whether whoever checks may read each reference
/// (`may_read_ref`), asked once a check.
#[derive(Default)]
struct CheckSpaces {
    root: std::path::PathBuf,
    dirs: HashMap<String, Option<std::path::PathBuf>>,
    loaded: HashMap<std::path::PathBuf, Option<Ontology>>,
    allowed: HashMap<Ref, bool>,
}

/// The metric values a check was given, as `metric()` reads them: text that reads as a number or as
/// true/false is read as one (`--metric managed_starts=7`).
pub fn metric_values_read(v: IndexMap<String, Json>) -> IndexMap<String, Json> {
    let read = |x: Json| match &x {
        Json::String(s) => match s.trim() {
            "true" => json!(true),
            "false" => json!(false),
            t => t.parse::<i64>().map(|i| json!(i)).or_else(|_| t.parse::<f64>().map(|f| json!(f))).unwrap_or(x),
        },
        _ => x,
    };
    v.into_iter().map(|(k, x)| (k, read(x))).collect()
}

/// Sets the metric values `metric()` reads while a check evaluates its rules (`metric_values_read`).
pub fn set_metric_values(v: IndexMap<String, Json>) {
    METRICS.with(|m| *m.borrow_mut() = metric_values_read(v));
}

/// Sets the space a check runs in (its folder), for `defined()` and `accepted()`.
pub fn set_space(root: &std::path::Path) {
    SPACE.with(|s| *s.borrow_mut() = Some(CheckSpaces { root: root.to_path_buf(), ..Default::default() }));
}

/// The kinds a reference may name: `acme:metric:revenue`.
pub const REF_KINDS: [&str; 8] = ["entity", "metric", "guardrail", "action", "function", "word", "source", "link"];

/// `acme:metric:revenue` → (space, Some(kind), name); `acme:Engagement` → (space, None, name).
pub fn parse_ref(s: &str) -> Option<(String, Option<String>, String)> {
    let parts: Vec<&str> = s.trim().splitn(3, ':').map(str::trim).collect();
    match parts.as_slice() {
        [space, name] if !space.is_empty() && !name.is_empty() => Some((space.to_string(), None, name.to_string())),
        [space, kind, name] if !space.is_empty() && !name.is_empty() && REF_KINDS.contains(&kind.to_ascii_lowercase().as_str()) => Some((space.to_string(), Some(kind.to_ascii_lowercase()), name.to_string())),
        _ => None,
    }
}

/// The spaces that have no space beside them: one kept in a bucket, or one a host opens among other
/// people's spaces. What is beside such a folder is somebody else's, so a reference from it to another
/// space names none, with the same answer whether a folder of that name is there or not, and nothing
/// beside it is read. Plain folders on one computer keep their neighbours (format 4).
///
/// Each folder is kept as it was named and as its real path, worked out once when it is added, with how
/// many times each was added: a bucket's `Home` and a host may both add one, and each forgets it when it
/// closes (`forget_alone`).
struct Alone {
    /// Each name a folder is known by here, with how many additions name it.
    names: std::collections::BTreeMap<std::path::PathBuf, usize>,
    /// Each name it was added by, with its real path and how many times it was added so.
    added: std::collections::BTreeMap<std::path::PathBuf, (std::path::PathBuf, usize)>,
}

static ALONE: std::sync::RwLock<Alone> = std::sync::RwLock::new(Alone { names: std::collections::BTreeMap::new(), added: std::collections::BTreeMap::new() });
/// Whether `ALONE` holds any folder: while it holds none, a look takes no lock.
static ANY_ALONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on the space in `root` has no space beside it, for this process, until it is forgotten as
/// many times as it was added (`ALONE`).
pub fn alone(root: &std::path::Path) {
    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut all = ALONE.write().unwrap_or_else(|e| e.into_inner());
    let entry = all.added.entry(root.to_path_buf()).or_insert_with(|| (real.clone(), 0));
    entry.1 += 1;
    let real = entry.0.clone();
    *all.names.entry(root.to_path_buf()).or_insert(0) += 1;
    if real != root {
        *all.names.entry(real).or_insert(0) += 1;
    }
    ANY_ALONE.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The space in `root` is no longer one of those `alone` added, once for each time it was: a host calls
/// it when it closes a space or fails to open one, and a bucket's `Home` when it is dropped. A folder
/// never added is left as it is.
pub fn forget_alone(root: &std::path::Path) {
    let mut all = ALONE.write().unwrap_or_else(|e| e.into_inner());
    let Some((real, n)) = all.added.get(root).cloned() else { return };
    if n <= 1 {
        all.added.remove(root);
    } else if let Some(e) = all.added.get_mut(root) {
        e.1 -= 1;
    }
    let mut less = |name: &std::path::Path| {
        if let Some(k) = all.names.get_mut(name) {
            *k -= 1;
            if *k == 0 {
                all.names.remove(name);
            }
        }
    };
    less(root);
    if real != root {
        less(&real);
    }
    ANY_ALONE.store(!all.names.is_empty(), std::sync::atomic::Ordering::SeqCst);
}

/// Whether the space in `root` has no space beside it (`alone`). A folder named as it was added is found
/// at once; only a name not on the list is looked up on disk, for its real path.
pub fn is_alone(root: &std::path::Path) -> bool {
    if !ANY_ALONE.load(std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    {
        let all = ALONE.read().unwrap_or_else(|e| e.into_inner());
        if all.names.contains_key(root) {
            return true;
        }
    }
    let Ok(real) = std::fs::canonicalize(root) else { return false };
    ALONE.read().unwrap_or_else(|e| e.into_inner()).names.contains_key(&real)
}

/// Whether whoever reads opens a space of the workspace, by its id (`READER`).
pub type Opens = std::rc::Rc<dyn Fn(&str) -> bool>;

thread_local! {
    /// Who is reading, while a server answers one of their requests (access per space; the 0.4.27 security review,
    /// B1): whether they open a space of the workspace, by its id. `None`: whoever reads the folder itself (the
    /// command line, `lorefile mcp`, the library, the workspace's owner), who opens every space in it.
    static READER: std::cell::RefCell<Option<Opens>> = const { std::cell::RefCell::new(None) };
    /// Whether, since the reader was set, a space read beside another hung on who reads (`may_read_beside`): a view
    /// worked out so is that reader's own, and is never kept for anybody else (`mine`'s views).
    static READER_ASKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Who is reading (`READER`), for as long as this is kept: the one before comes back when it goes.
pub struct Reading {
    was: Option<Opens>,
    asked: bool,
}

impl Reading {
    /// `opens`: whether the person (or their AI) opens a space, by its id; `None` for somebody who opens every one.
    pub fn set(opens: Option<Opens>) -> Reading {
        let was = READER.with(|r| r.replace(opens));
        let asked = READER_ASKED.with(|a| a.replace(false));
        Reading { was, asked }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READER.with(|r| *r.borrow_mut() = self.was.take());
        let asked = self.asked;
        READER_ASKED.with(|a| a.set(asked || a.get()));
    }
}

/// Whether a space read beside another since the reader was set hung on who reads (`READER_ASKED`).
pub fn reader_asked() -> bool {
    READER_ASKED.with(|a| a.get())
}

/// Whether the space in `root` may read the space in `dir` beside it through its `uses:`, for whoever is reading
/// now (access per space, B1). Never an archived space, for anybody. One the `uses:` saved in its folder (on `main`)
/// names, or its bases' do: read the same for everybody who opens this one, as Part 6 says. Any other only by
/// somebody who opens it, so an entry on somebody's branch shows nothing of a space they can't open. Refused, it
/// reads as a space that isn't there.
pub(crate) fn may_read_beside(root: &std::path::Path, dir: &std::path::Path) -> bool {
    read_beside(root, dir, None)
}

/// `may_read_beside` for a reference (`defined`, `accepted`): also one saved on `main` as it is, the same function
/// and the same words, reads the same for everybody, so a guardrail on `main` gives everybody the same answer. Only
/// that reference: a space one reference on `main` names is not opened to every other.
fn may_read_ref(root: &std::path::Path, dir: &std::path::Path, func: &str, arg: &str) -> bool {
    read_beside(root, dir, Some((func.to_string(), arg.trim().to_string())))
}

fn read_beside(root: &std::path::Path, dir: &std::path::Path, reference: Option<Ref>) -> bool {
    if same_folder(dir, root) {
        return true;
    }
    let Some(id) = dir.file_name().map(|f| f.to_string_lossy().to_string()) else { return false };
    #[cfg(feature = "serve")]
    if dir.parent().is_some_and(|top| crate::workspace::is_archived(top, &id)) {
        return false;
    }
    let Some(opens) = READER.with(|r| r.borrow().clone()) else { return true };
    let m = on_main(root);
    if names_dir(&m.uses, dir) || reference.is_some_and(|r| m.refs.contains(&r)) {
        return true;
    }
    READER_ASKED.with(|a| a.set(true));
    opens(&id)
}

fn same_folder(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || (a.canonicalize().ok().is_some() && a.canonicalize().ok() == b.canonicalize().ok())
}

/// Whether one of `names` (as `uses:` writes them) is the space in `dir`: by its folder or its `name:`.
fn names_dir(names: &[String], dir: &std::path::Path) -> bool {
    let named = |n: &str| names.iter().any(|m| m.eq_ignore_ascii_case(n.trim()));
    dir.file_name().is_some_and(|f| named(&f.to_string_lossy())) || (!names.is_empty() && crate::spaces::manifest_name(dir).is_some_and(|n| named(&n)))
}

/// One reference, as it is compared: its function (`defined`, `accepted`) and its argument, trimmed.
pub(crate) type Ref = (String, String);

/// What the files saved in a space's folder name beside it, as written: its manifest's `uses: { space: … }`, and
/// every literal `defined("…")` and `accepted("…")` reference in any of its files. A reference built from a
/// check's input (`accepted(order.space + ":…")`) names its space only when it is checked, so it is in neither.
#[derive(Default)]
pub(crate) struct Saved {
    pub uses: Vec<String>,
    pub refs: Vec<Ref>,
    /// Every text of its files that names Lorefile, in any case (a description, a table name, a recipe's SQL): the
    /// space's own words, which an answer to a customer key leaves as they are (`keys::nameless`).
    pub named_lorefile: Vec<String>,
}

impl Saved {
    /// The spaces it names, through `uses:` and references alike.
    pub fn spaces(&self) -> Vec<String> {
        self.uses.iter().cloned().chain(self.refs.iter().filter_map(|(_, a)| parse_ref(a)).map(|(space, _, _)| space)).collect()
    }
}

/// `Saved` for the folder `root`, worked out once for each state of its files (`spaces::fingerprint_all`: one `stat` a
/// file, as every read of a space already does) and kept: after the first, a reference reads none of its files.
pub(crate) fn saved_names(root: &std::path::Path) -> std::sync::Arc<Saved> {
    type Kept = std::collections::HashMap<std::path::PathBuf, (crate::spaces::Fingerprint, std::sync::Arc<Saved>)>;
    static KEPT: std::sync::LazyLock<std::sync::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
    let fp = crate::spaces::fingerprint_all(&[root.to_path_buf()]);
    if let Some((f, s)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).get(root) {
        if *f == fp {
            return s.clone();
        }
    }
    let mut saved = Saved::default();
    for e in walkdir::WalkDir::new(root).sort_by_file_name().into_iter().filter_entry(|e| {
        let n = e.file_name().to_string_lossy();
        e.depth() == 0 || !(n.starts_with('.') || n == "data" || n == "target")
    }) {
        let Ok(e) = e else { continue };
        let ext = e.path().extension().and_then(|x| x.to_str()).unwrap_or("");
        if !e.file_type().is_file() || !(ext == "yaml" || ext == "yml") {
            continue;
        }
        let rel = e.path().strip_prefix(root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        let (uses, refs) = names_split(&rel, &text);
        saved.uses.extend(uses);
        saved.refs.extend(refs);
        if text.to_ascii_lowercase().contains("lorefile") {
            match serde_yaml::from_str::<serde_yaml::Value>(&text) {
                Ok(y) => each_text(&y, &mut |t| {
                    if t.to_ascii_lowercase().contains("lorefile") {
                        saved.named_lorefile.push(t.to_string());
                    }
                }),
                Err(_) => saved.named_lorefile.extend(text.lines().filter(|l| l.to_ascii_lowercase().contains("lorefile")).map(str::to_string)),
            }
        }
    }
    saved.named_lorefile.sort();
    saved.named_lorefile.dedup();
    saved.uses.sort_by_key(|n| n.to_ascii_lowercase());
    saved.uses.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    saved.refs.sort();
    saved.refs.dedup();
    let saved = std::sync::Arc::new(saved);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if kept.len() >= 1024 {
        kept.clear();
    }
    kept.insert(root.to_path_buf(), (fp, saved.clone()));
    saved
}

/// What is on `main` for whoever reads `root`: what its saved files name, and what the bases its `uses:` names
/// name, through theirs (a base's guardrails are checked in the space built on it).
fn on_main(root: &std::path::Path) -> Saved {
    let (mut out, mut seen, mut todo) = (Saved::default(), Vec::<std::path::PathBuf>::new(), vec![root.to_path_buf()]);
    while let Some(d) = todo.pop() {
        if seen.contains(&d) || seen.len() > 16 {
            continue;
        }
        let s = saved_names(&d);
        out.uses.extend(s.uses.iter().cloned());
        out.refs.extend(s.refs.iter().cloned());
        // each base by its exact name, as the loader reads it (`compose::beside`)
        todo.extend(s.uses.iter().filter_map(|u| crate::compose::beside(&d, u)));
        seen.push(d);
    }
    out
}

/// A file's `uses:` entries (in a manifest) and its references. The references are read as the rule engine reads
/// them (the security re-check, N1): from the file's values as YAML gives them, unquoted, each compiled as a rule,
/// so no quoting (`'defined(''x:…'')'`) or escape in a rule's own string hides one. Every value of every file, so
/// each kind of file that can hold a rule (a guardrail's `rule:`, an approval's or a step's `when:`) is read.
fn names_split(rel: &str, text: &str) -> (Vec<String>, Vec<Ref>) {
    let mut uses = Vec::new();
    let mut refs = Vec::new();
    match serde_yaml::from_str::<serde_yaml::Value>(text) {
        Ok(y) => {
            if rel == "ontology.yaml" || rel == "ontology.yml" {
                for u in y.get("uses").and_then(|u| u.as_sequence()).into_iter().flatten() {
                    if let Some(s) = u.get("space").and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                        uses.push(s.to_string());
                    }
                }
            }
            each_text(&y, &mut |t| refs.extend(refs_in(t)));
        }
        // a file YAML can't read is no rule's: its text is read for one all the same, so nothing slips by
        Err(_) => refs.extend(refs_in(text)),
    }
    (uses, refs)
}

/// Every text in a YAML value, keys too.
fn each_text(v: &serde_yaml::Value, f: &mut dyn FnMut(&str)) {
    match v {
        serde_yaml::Value::String(s) => f(s),
        serde_yaml::Value::Sequence(l) => l.iter().for_each(|x| each_text(x, f)),
        serde_yaml::Value::Mapping(m) => m.iter().for_each(|(k, x)| {
            each_text(k, f);
            each_text(x, f);
        }),
        serde_yaml::Value::Tagged(t) => each_text(&t.value, f),
        _ => {}
    }
}

/// A text's `defined(…)` and `accepted(…)` references: as a rule compiles it (its literal arguments, CEL's own
/// quoting and escapes undone), and as written, for a text that is no rule as a whole. Only real references.
fn refs_in(text: &str) -> Vec<Ref> {
    static CALL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if !(text.contains("defined") || text.contains("accepted")) {
        return Vec::new();
    }
    let mut out: Vec<Ref> = match compile(text) {
        Ok(p) => literal_calls(&p, &["defined", "accepted"]).into_iter().map(|(f, a)| (f, a.trim().to_string())).collect(),
        Err(_) => Vec::new(),
    };
    let re = CALL.get_or_init(|| regex::Regex::new(r#"(defined|accepted)\s*\(\s*\\?["']+([^"'\\]*)\\?["']"#).expect("a fixed pattern"));
    out.extend(re.captures_iter(text).map(|c| (c[1].to_string(), c[2].trim().to_string())));
    out.retain(|(_, a)| parse_ref(a).is_some());
    out
}

/// Whether a reference reads the same for everybody who reads `root` (`may_read_ref`): it is saved on `main` as it
/// is, or the space it names is one `main`'s `uses:` names. A space kept in a store or a bucket, or opened by a host
/// among others, reads nothing beside it, so every reference from it answers the same already: yes.
pub(crate) fn ref_on_main(root: &std::path::Path, func: &str, arg: &str) -> bool {
    if crate::store::is_bound(root) || is_alone(root) {
        return true;
    }
    let m = on_main(root);
    let Some((space, _, _)) = parse_ref(arg) else { return false };
    m.refs.contains(&(func.to_string(), arg.trim().to_string())) || m.uses.iter().any(|u| u.eq_ignore_ascii_case(space.trim())) || find_beside(root, &space).is_some_and(|d| names_dir(&m.uses, &d))
}

/// Why a save is refused, when its files add a `uses:` entry or a reference (one the same file on `main` hasn't)
/// naming a space beside this one that whoever saves doesn't open, unless it reads the same for everybody already:
/// a `uses:` space `main` names, or the very reference saved on `main` (access per space, B1). "no space named 'x'",
/// the same for a space that isn't there. Every save comes through `edit::compile_save_raised`: the page, an AI's
/// save or suggestion, an Accept and a Publish, so the one who accepts or publishes must open it too. `None` for
/// somebody who opens every space.
pub fn names_unopened(root: &std::path::Path, files: &[(String, Option<String>)]) -> Option<String> {
    let opens = READER.with(|r| r.borrow().clone())?;
    if crate::store::is_bound(root) || is_alone(root) {
        return None;
    }
    let m = on_main(root);
    // a space whoever saves opens, or this one
    let may = |name: &str| match find_beside(root, name) {
        Some(d) if same_folder(&d, root) => true,
        Some(d) => names_dir(&m.uses, &d) || d.file_name().is_some_and(|f| opens(&f.to_string_lossy())),
        None => false,
    };
    for (rel, text) in files {
        let Some(text) = text else { continue };
        let was = crate::edit::safe_rel_path(rel).ok().and_then(|r| crate::store::read(root, &r).ok()).unwrap_or_default();
        let (had_uses, had_refs) = names_split(rel, &was);
        let (uses, refs) = names_split(rel, text);
        for u in uses.iter().filter(|u| !had_uses.iter().any(|h| h.eq_ignore_ascii_case(u))) {
            if !m.uses.iter().any(|x| x.eq_ignore_ascii_case(u)) && !may(u) {
                return Some(format!("no space named '{}'", u));
            }
        }
        for r in refs.iter().filter(|r| !had_refs.contains(r) && !m.refs.contains(r)) {
            let Some((space, _, _)) = parse_ref(&r.1) else { continue };
            if !m.uses.iter().any(|x| x.eq_ignore_ascii_case(space.trim())) && !may(&space) {
                return Some(format!("no space named '{}'", space));
            }
        }
    }
    None
}

/// `sibling_space`, whoever reads.
fn find_beside(root: &std::path::Path, space: &str) -> Option<std::path::PathBuf> {
    let parent = root.parent()?;
    let own_name = |dir: &std::path::Path| -> Option<String> {
        let text = crate::store::read(dir, "ontology.yaml").ok()?;
        serde_yaml::from_str::<serde_yaml::Value>(&text).ok()?.get("name")?.as_str().map(|s| s.to_string())
    };
    if own_name(root).map(|n| n.eq_ignore_ascii_case(space)).unwrap_or(false) || root.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case(space)).unwrap_or(false) {
        return Some(root.to_path_buf());
    }
    // a space kept in a store (#72) has no folder, so none beside it; one in a bucket or a host has none either
    if crate::store::is_bound(root) || is_alone(root) {
        return None;
    }
    let mut dirs: Vec<std::path::PathBuf> = std::fs::read_dir(parent).ok()?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("ontology.yaml").is_file()).collect();
    dirs.sort();
    dirs.iter().find(|d| d.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case(space)).unwrap_or(false)).or_else(|| dirs.iter().find(|d| own_name(d).map(|n| n.eq_ignore_ascii_case(space)).unwrap_or(false))).cloned()
}

/// Where a reference's definition is in one space: its kind word and its name there.
fn find_in(ont: &Ontology, kind: Option<&str>, name: &str) -> Option<(&'static str, String)> {
    let try_kind = |k: &str| -> Option<(&'static str, String)> {
        match k {
            "entity" => ont.type_(name).map(|t| ("entity", t.name.clone())),
            "metric" => ont.metrics.get(name).map(|m| ("metric", m.name.clone())),
            "guardrail" => ont.constraint(name).map(|c| ("guardrail", c.id.clone())),
            "action" => ont.action(name).map(|a| ("action", a.name.clone())),
            "function" => ont.functions.get(name).map(|f| ("function", f.name.clone())),
            "word" => ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(name)).map(|g| ("word", g.term.clone())),
            "source" => ont.sources.get(name).map(|s| ("source", s.connection.clone())),
            "link" => ont.relationship(name).first().map(|r| ("link", r.qualified())),
            _ => None,
        }
    };
    match kind {
        Some(k) => try_kind(k),
        None => REF_KINDS.iter().find_map(|k| try_kind(k)),
    }
}

/// Whether a person accepted (or checked) a definition: its grade, unchanged since. Entities are
/// read by their binding. Format 5 grades entities, links, actions, functions and sources too, but
/// a rule reads only the four kinds it read in 0.3, so no verdict moves.
fn accepted_in(ont: &Ontology, kind: &str, name: &str) -> Result<bool, String> {
    use crate::trust::Kind as TK;
    let k = match kind {
        "metric" => TK::Metric,
        "guardrail" => TK::Guardrail,
        "word" => TK::Term,
        "entity" => TK::Binding,
        other => return Err(format!("accepted() reads metrics, guardrails, words and entities' bindings, not {} {}", crate::ontology::a_an(other), name)),
    };
    let st = ont.grade_of(k, name);
    Ok(!st.changed && matches!(st.grade, Some(Grade::Accepted) | Some(Grade::Checked)))
}

/// Resolves `space:kind:name` from a space: whether it is defined there and, when asked, whether
/// a person accepted it. An error in words when the reference names no space on this server or
/// is no reference.
pub fn resolve_ref(ont: &Ontology, s: &str, want_accepted: bool) -> Result<bool, String> {
    let (space, kind, name) = parse_ref(s).ok_or_else(|| format!("`{}` is not a reference: write `space:kind:name` (kind one of {}) or `space:name`", s, REF_KINDS.join(", ")))?;
    let func = if want_accepted { "accepted" } else { "defined" };
    let dir = find_beside(&ont.root, &space).filter(|d| may_read_ref(&ont.root, d, func, s)).ok_or_else(|| format!("there is no space `{}` beside this one on this server", space))?;
    let other = crate::loader::load(&dir).map(Ontology::from_raw).map_err(|e| format!("space `{}` could not be read ({:#})", space, e))?;
    match find_in(&other, kind.as_deref(), &name) {
        None => Err(format!("space `{}` has no {}`{}`", space, kind.as_deref().map(|k| format!("{} ", k)).unwrap_or_default(), name)),
        Some((k, n)) if want_accepted => accepted_in(&other, k, &n),
        Some(_) => Ok(true),
    }
}

/// `defined` or `accepted` of a reference while a check runs: the spaces it names are read once
/// per check.
fn ref_value(func: &str, s: &str) -> Result<bool, String> {
    let (space, kind, name) = parse_ref(s).ok_or_else(|| format!("`{}` is not a reference: write `space:kind:name` or `space:name`", s))?;
    SPACE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(c) = slot.as_mut() else { return Err("no space is set for this check".to_string()) };
        let missing = || format!("there is no space `{}` beside this one on this server", space);
        let root = c.root.clone();
        let dir = c.dirs.entry(space.to_ascii_lowercase()).or_insert_with(|| find_beside(&root, &space)).clone().ok_or_else(missing)?;
        // whoever checks reads it only as `may_read_ref` says, each reference on its own, asked once a check
        if !*c.allowed.entry((func.to_string(), s.trim().to_string())).or_insert_with(|| may_read_ref(&root, &dir, func, s)) {
            return Err(missing());
        }
        let other = c.loaded.entry(dir.clone()).or_insert_with(|| crate::loader::load(&dir).ok().map(Ontology::from_raw));
        let Some(other) = other.as_ref() else { return Err(missing()) };
        match find_in(other, kind.as_deref(), &name) {
            None => Ok(false),
            Some((k, n)) if func == "accepted" => accepted_in(other, k, &n),
            Some(_) => Ok(true),
        }
    })
}

fn one_text(func: &str, args: &[Value]) -> Result<String, cel::ExecutionError> {
    match args {
        [Value::String(s)] => Ok(s.to_string()),
        [Value::Null] => Err(cel::ExecutionError::function_error(func, format!("{}() got null, not a name", func))),
        _ => Err(cel::ExecutionError::function_error(func, format!("{}() takes one name in quotes", func))),
    }
}

/// `metric("name")`: the value the agent passed for that metric with the check.
fn fn_metric(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let name = one_text("metric", &args)?;
    match METRICS.with(|m| m.borrow().get(&name).cloned()) {
        Some(v) => Ok(json_to_cel(&v)),
        None => Err(cel::ExecutionError::function_error("metric", format!("metric() needs the value of metric `{}`: read it with its recipe (describe(\"{}\")) and pass it with the check (`--metric {}=…` on the CLI, `metrics: {{\"{}\": …}}` over MCP)", name, name, name, name))),
    }
}

/// `defined("space:kind:name")`: the definition exists in that space on this server.
fn fn_defined(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let s = one_text("defined", &args)?;
    ref_value("defined", &s).map(Value::Bool).map_err(|e| cel::ExecutionError::function_error("defined", e))
}

/// `accepted("space:kind:name")`: it exists there and a person accepted or checked it.
fn fn_accepted(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let s = one_text("accepted", &args)?;
    ref_value("accepted", &s).map(Value::Bool).map_err(|e| cel::ExecutionError::function_error("accepted", e))
}

/// Calls of these functions with one string literal: (function, argument), for `validate`.
pub fn literal_calls(p: &Program, names: &[&str]) -> Vec<(String, String)> {
    use cel::common::ast::{Expr, LiteralValue};
    fn walk(x: &cel::IdedExpr, names: &[&str], out: &mut Vec<(String, String)>) {
        match &x.expr {
            Expr::Call(c) => {
                if c.target.is_none() && names.contains(&c.func_name.as_str()) {
                    if let [a] = c.args.as_slice() {
                        if let Expr::Literal(LiteralValue::String(s)) = &a.expr {
                            out.push((c.func_name.clone(), s.to_string()));
                        }
                    }
                }
                if let Some(t) = &c.target {
                    walk(t, names, out);
                }
                c.args.iter().for_each(|a| walk(a, names, out));
            }
            Expr::Select(s) => walk(&s.operand, names, out),
            Expr::Comprehension(c) => {
                for y in [&c.iter_range, &c.accu_init, &c.loop_cond, &c.loop_step, &c.result] {
                    walk(y, names, out);
                }
            }
            Expr::List(l) => l.elements.iter().for_each(|y| walk(y, names, out)),
            Expr::Map(m) => {
                for en in &m.entries {
                    if let cel::common::ast::EntryExpr::MapEntry(me) = &en.expr {
                        walk(&me.key, names, out);
                        walk(&me.value, names, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(p.expression(), names, &mut out);
    out
}

// ---------------- functions an app gives (format 5, from 0.4.11, #114) ----------------

/// A function the app running Lorefile gives a guardrail, called from a rule as
/// `app("name", …)` (#114). It gets the values the rule passes after the name, as JSON, and gives
/// back one value, or a sentence saying why it can't. It only computes a value from what it is
/// given: Lorefile hands it no file, no credential and no way to write (STABILITY.md, rule 11).
pub type AppFunction = Arc<dyn Fn(&[Json]) -> Result<Json, String> + Send + Sync>;

/// The functions an app gives, by name.
pub type AppFunctions = Arc<IndexMap<String, AppFunction>>;

/// How long a check waits for one call of an app's function. Past it the guardrail is unknown,
/// and the call is left to finish on its own thread; its answer is not read.
pub const APP_FUNCTION_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long all the `app(…)` calls of one request, or one call of the library, may wait in all. Past it
/// the rest are not made, and the guardrails that need them are unknown.
pub const APP_FUNCTIONS_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// How many calls of one app function may still be running after a check gave up on them. Past it the
/// function is not called again until one of them ends, so a function that hangs ties up no more threads.
pub const APP_GIVEN_UP_MOST: usize = 4;

/// The calls given up on that still run, by function (the address of the app's function).
static GIVEN_UP: std::sync::Mutex<std::collections::BTreeMap<usize, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn given_up(key: usize, by: isize) -> usize {
    let mut all = GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner());
    let n = all.entry(key).or_insert(0);
    *n = if by < 0 { n.saturating_sub(by.unsigned_abs()) } else { *n + by as usize };
    let now = *n;
    if now == 0 {
        all.remove(&key);
    }
    now
}

thread_local! {
    /// The functions `app(…)` may call while this thread serves one request or one library call,
    /// set by `with_app_functions`; none outside one.
    static APP: std::cell::RefCell<Option<AppFunctions>> = const { std::cell::RefCell::new(None) };
    /// The first `app(…)` call that failed in the rule `eval_expr` is evaluating, in words.
    static APP_FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// How long the `app(…)` calls of this request, or this call of the library, waited so far.
    static APP_SPENT: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::ZERO) };
    /// The app function whose call failed first in the check going on: no other is called in it.
    static APP_STOPPED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A check begins: an app function that failed in the last one is called again in this one.
pub fn app_check_begins() {
    APP_STOPPED.with(|s| s.borrow_mut().take());
}

/// Runs `f` with `fns` as the functions `app(…)` may call (none for `None`), and puts back what
/// was set before when `f` returns or panics. A server wraps each request in it, and the library
/// each call of a `Space`.
pub fn with_app_functions<T>(fns: Option<&AppFunctions>, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<AppFunctions>, Option<std::time::Duration>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            APP.with(|a| *a.borrow_mut() = before);
            if let Some(spent) = self.1 {
                APP_SPENT.set(spent);
            }
        }
    }
    let before = APP.with(|a| std::mem::replace(&mut *a.borrow_mut(), fns.cloned()));
    // the outermost one starts the budget (`APP_FUNCTIONS_BUDGET`); one inside it shares it
    let spent = before.is_none().then(|| APP_SPENT.replace(std::time::Duration::ZERO));
    if before.is_none() {
        app_check_begins();
    }
    let _restore = Restore(before, spent);
    f()
}

/// The names of the functions `app(…)` may call here and now: none outside `with_app_functions`.
pub fn app_function_names() -> Vec<String> {
    APP.with(|a| a.borrow().as_ref().map(|m| m.keys().cloned().collect()).unwrap_or_default())
}

/// A rule's value as the JSON an app's function gets: text, numbers, true/false, null, lists and
/// maps as they are; a timestamp as RFC 3339 text, a duration as its seconds, bytes as a list of
/// numbers.
fn cel_to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::UInt(u) => json!(u),
        Value::Float(f) => serde_json::Number::from_f64(*f).map(Json::Number).unwrap_or(Json::Null),
        Value::String(s) => json!(s.as_str()),
        Value::Bytes(b) => json!(b.as_slice()),
        Value::List(l) => Json::Array(l.iter().map(cel_to_json).collect()),
        Value::Map(m) => {
            let mut out: Vec<(String, Json)> = m
                .map
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        cel::objects::Key::String(s) => s.to_string(),
                        cel::objects::Key::Int(i) => i.to_string(),
                        cel::objects::Key::Uint(u) => u.to_string(),
                        cel::objects::Key::Bool(b) => b.to_string(),
                    };
                    (key, cel_to_json(v))
                })
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Object(out.into_iter().collect())
        }
        Value::Timestamp(t) => json!(t.to_rfc3339()),
        Value::Duration(d) => json!(d.num_milliseconds() as f64 / 1000.0),
        other => json!(format!("{:?}", other)),
    }
}

/// `app("name", …)`: the value the app's function `name` gives for the values after the name.
/// A function this copy wasn't given, one that says it can't, panics or takes longer than
/// `APP_FUNCTION_LIMIT` makes the rule unknown with a sentence that names it (`eval_expr`). After
/// that, the rule's other calls are not made, and after a call that failed, no other call in the same
/// check (`app_check_begins`); nor is any once the request's `APP_FUNCTIONS_BUDGET` is spent, or while
/// too many calls of the function are still running (`APP_GIVEN_UP_MOST`).
fn fn_app(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    // the rule is unknown already: its other calls would change nothing
    if let Some(why) = APP_FAILED.with(|f| f.borrow().clone()) {
        return Err(cel::ExecutionError::function_error("app", why));
    }
    // a call failed in this check: none is made again until the next one, so a function that hangs is
    // waited for once a check, not once a guardrail
    let stopped = APP_STOPPED.with(|s| s.borrow().clone());
    let fail = |why: String| {
        APP_FAILED.with(|f| {
            let mut first = f.borrow_mut();
            if first.is_none() {
                *first = Some(why.clone());
            }
        });
        Err(cel::ExecutionError::function_error("app", why))
    };
    let name = match args.first() {
        Some(Value::String(s)) => s.to_string(),
        _ => return fail("app() takes the name of the app's function in quotes first: app(\"fraud_score\", order.order_id)".to_string()),
    };
    if let Some(first) = stopped {
        return fail(format!("the app's functions were not called again in this check after `{}` failed, so `{}` can't be checked here", first, name));
    }
    let given: Vec<Json> = args.iter().skip(1).map(cel_to_json).collect();
    let Some(func) = APP.with(|a| a.borrow().as_ref().and_then(|m| m.get(&name).cloned())) else {
        return fail(format!("`{}`{}\"{}\", …)), and this copy of Lorefile was given none by that name, so this can't be checked here", name, NOT_GIVEN, name));
    };
    let left = APP_FUNCTIONS_BUDGET.saturating_sub(APP_SPENT.get());
    if left.is_zero() {
        return fail(format!("the app's functions had {} s in all for this request and used them, so `{}` was not called and this can't be checked here", APP_FUNCTIONS_BUDGET.as_secs(), name));
    }
    let began = std::time::Instant::now();
    let out = call_app(&name, func, given, APP_FUNCTION_LIMIT.min(left));
    APP_SPENT.set(APP_SPENT.get() + began.elapsed());
    if out.is_err() {
        APP_STOPPED.with(|s| *s.borrow_mut() = Some(name.clone()));
    }
    match out {
        Ok(v) => Ok(json_to_cel(&v)),
        Err(_) if left < APP_FUNCTION_LIMIT && APP_SPENT.get() >= APP_FUNCTIONS_BUDGET => fail(format!("the app's functions had {} s in all for this request and used them while `{}` ran, so this can't be checked here", APP_FUNCTIONS_BUDGET.as_secs(), name)),
        Err(why) => fail(why),
    }
}

/// What made a rule unknown when it was an `app(…)` call, read back from `fn_app`'s sentence: a function
/// this copy of Lorefile wasn't given (by name), or one that failed, was slow or wasn't called. Neither is
/// fixed by fetching data, so the answer says what does (ontology review).
#[derive(Debug, PartialEq)]
pub enum AppFailure {
    NotGiven(String),
    Failed,
}

/// `fn_app`'s words for a function it wasn't given, after the name in backquotes.
const NOT_GIVEN: &str = " is a function the app running Lorefile gives (app(";

/// The `app(…)` failure an error of a rule is, if it is one (`AppFailure`).
pub fn app_failure(error: &str) -> Option<AppFailure> {
    let not_given = error.strip_prefix('`').and_then(|rest| rest.split_once('`')).filter(|(_, tail)| tail.starts_with(NOT_GIVEN));
    match not_given {
        Some((name, _)) => Some(AppFailure::NotGiven(name.to_string())),
        None if error.starts_with("the app's function") || error.starts_with("app() takes") => Some(AppFailure::Failed),
        None => None,
    }
}

/// What fixes a check that is unknown for these causes, a sentence each: data that was missing, app
/// functions this copy wasn't given, app functions that failed or were slow.
pub fn what_fixes_it(data: bool, not_given: usize, app_failed: bool) -> Vec<String> {
    let mut out = Vec::new();
    if data {
        out.push("Fetch the missing rows or fields with your own connector and pass them inline.".to_string());
    }
    if not_given > 0 {
        out.push(format!("The app that runs Lorefile must give {}; fetching data won't help.", if not_given == 1 { "it" } else { "them" }));
    }
    if app_failed {
        out.push("An app function that failed or was slow is the app's to put right, not the data's: check again when it answers.".to_string());
    }
    out
}

/// The names each `app(…)` call in a rule gives first, as written in quotes; `None` for a call
/// whose first value is not a name in quotes (`validate`, W170).
pub fn app_calls(p: &Program) -> Vec<Option<String>> {
    use cel::common::ast::{EntryExpr, Expr, LiteralValue};
    fn walk(x: &cel::IdedExpr, out: &mut Vec<Option<String>>) {
        match &x.expr {
            Expr::Call(c) => {
                if c.target.is_none() && c.func_name == "app" {
                    out.push(match c.args.first().map(|a| &a.expr) {
                        Some(Expr::Literal(LiteralValue::String(s))) => Some(s.to_string()),
                        _ => None,
                    });
                }
                if let Some(t) = &c.target {
                    walk(t, out);
                }
                c.args.iter().for_each(|a| walk(a, out));
            }
            Expr::Select(s) => walk(&s.operand, out),
            Expr::Comprehension(c) => {
                for y in [&c.iter_range, &c.accu_init, &c.loop_cond, &c.loop_step, &c.result] {
                    walk(y, out);
                }
            }
            Expr::List(l) => l.elements.iter().for_each(|y| walk(y, out)),
            Expr::Map(m) => {
                for en in &m.entries {
                    if let EntryExpr::MapEntry(me) = &en.expr {
                        walk(&me.key, out);
                        walk(&me.value, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(p.expression(), &mut out);
    out.dedup();
    out
}

/// Calls an app's function on a thread of its own, so a panic stays there and a slow call is
/// given up after `limit`. A function with `APP_GIVEN_UP_MOST` calls given up on and still running is
/// not called.
fn call_app(name: &str, func: AppFunction, given: Vec<Json>, limit: std::time::Duration) -> Result<Json, String> {
    use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
    let key = Arc::as_ptr(&func) as *const u8 as usize;
    let running = given_up(key, 0);
    if running >= APP_GIVEN_UP_MOST {
        return Err(format!("the app's function `{}` has {} calls that never came back, so it is not called again until one does, and this can't be checked here", name, running));
    }
    // 0: running, 1: ended, 2: given up on (and counted in GIVEN_UP until it ends)
    let state = Arc::new(AtomicU8::new(0));
    let (tx, rx) = std::sync::mpsc::channel();
    let ends = state.clone();
    let started = std::thread::Builder::new().name("lorefile-app-function".into()).spawn(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| func(&given)));
        if ends.compare_exchange(0, 1, SeqCst, SeqCst).is_err() {
            given_up(key, -1);
        }
        let _ = tx.send(out);
    });
    if let Err(e) = started {
        return Err(format!("the app's function `{}` could not be called ({}), so this can't be checked here", name, e));
    }
    let answer = rx.recv_timeout(limit);
    if matches!(answer, Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
        // counted first, so that a call ending just now takes itself off again
        given_up(key, 1);
        if state.compare_exchange(0, 2, SeqCst, SeqCst).is_err() {
            given_up(key, -1);
        }
    }
    match answer {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(why))) => Err(format!("the app's function `{}` gave no value: {}", name, why)),
        Ok(Err(panic)) => {
            let what = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "no message".into());
            Err(format!("the app's function `{}` failed ({}), so this can't be checked here", name, what))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!("the app's function `{}` took longer than {} s, so this can't be checked here", name, limit.as_secs_f64())),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(format!("the app's function `{}` stopped without a value, so this can't be checked here", name)),
    }
}

// ---------------- filled() and round() (format 5, spec D2) ----------------

/// Whether a value is there, as `filled()` reads it. Not there: null, text that is empty or only
/// spaces (a blank cell, as `overlaps()` reads a blank end), an empty list, an empty map, empty
/// bytes. There: anything else, a zero and `false` included, since a person gave them.
fn is_filled(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::List(l) => !l.is_empty(),
        Value::Map(m) => !m.map.is_empty(),
        Value::Bytes(b) => !b.is_empty(),
        _ => true,
    }
}

/// `filled(x)`: `x` has a value (`is_filled`). A declared field a row leaves out reads as null, so
/// `filled(order.tracking_code)` is false for a row without one, where `order.tracking_code != ""`
/// holds (W164). What `==` and `!=` do with null does not change.
fn fn_filled(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    match args.as_slice() {
        [v] => Ok(Value::Bool(is_filled(v))),
        _ => Err(cel::ExecutionError::function_error("filled", "filled() takes one value: filled(order.tracking_code)")),
    }
}

/// The most places `round()` rounds to.
pub const MAX_PLACES: i64 = 6;

/// What a value is, in words, for an error that must not repeat the value itself (it may be masked).
fn value_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::String(_) => "text",
        Value::Bool(_) => "true or false",
        Value::List(_) => "a list",
        Value::Map(_) => "a map",
        Value::Bytes(_) => "bytes",
        Value::Int(_) | Value::UInt(_) | Value::Float(_) => "a number",
        Value::Duration(_) => "a duration",
        Value::Timestamp(_) => "a timestamp",
        _ => "that",
    }
}

/// `round()`'s `places`: a whole number from 0 to `MAX_PLACES`, or an error in words.
fn places_of(v: &Value) -> Result<u32, cel::ExecutionError> {
    // a decimal that is a whole number (`2.0`, from a JSON input) counts; `as` saturates
    let (whole, shown): (Option<i64>, String) = match v {
        Value::Int(i) => (Some(*i), i.to_string()),
        Value::UInt(u) => (Some(i64::try_from(*u).unwrap_or(i64::MAX)), u.to_string()),
        Value::Float(f) if f.is_finite() && f.fract() == 0.0 => (Some(*f as i64), f.to_string()),
        Value::Float(f) => (None, f.to_string()),
        other => (None, value_kind(other).to_string()),
    };
    match whole {
        Some(n) if (0..=MAX_PLACES).contains(&n) => Ok(n as u32),
        Some(_) => Err(cel::ExecutionError::function_error("round", format!("round() rounds to 0 to {} places, not {}", MAX_PLACES, shown))),
        None => Err(cel::ExecutionError::function_error("round", format!("round() takes places as a whole number from 0 to {}, not {}", MAX_PLACES, shown))),
    }
}

/// `round(x, places)`: `x` rounded half away from zero to `places` decimals (0 to 6), so money after
/// arithmetic compares: `round(amount * pct / 100, 2) == share`. A whole number comes back as it
/// is; null or anything not a number is an error in words, as arithmetic on it is.
fn fn_round(cel::extractors::Arguments(args): cel::extractors::Arguments) -> cel::ResolveResult {
    let [x, places] = args.as_slice() else {
        return Err(cel::ExecutionError::function_error("round", "round() takes a number and how many places to keep: round(amount * pct / 100, 2)"));
    };
    let places = places_of(places)?;
    match x {
        Value::Int(_) | Value::UInt(_) => Ok(x.clone()),
        Value::Float(f) => Ok(Value::Float(round_half_away(*f, places))),
        other => Err(cel::ExecutionError::function_error("round", format!("round() needs a number, not {}", value_kind(other)))),
    }
}

/// `x` rounded half away from zero to `places` decimals, on the decimal people mean, not on its
/// binary: `1.005` is stored as `1.00499999999999989…`, which rounds down when it is read as it is
/// stored. So `x` is read as the shortest decimal that is the same double (`1.005`), and when that
/// decimal runs past 15 significant digits (all a double keeps faithfully; past them is arithmetic's
/// noise) its fraction is first taken to 15: `2.05 * 30 / 100` is `0.6149999999999999` and reads as
/// `0.615`. Digits left of the point are never touched. That decimal is then rounded at `places`, and
/// the answer is the double nearest the result, so it equals the same number written in a rule. The
/// cost: a number that needs more than 15 significant digits in its fraction (ten trillion and its
/// cents) is read to 15, which is past what a double holds anyway.
fn round_half_away(x: f64, places: u32) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    // the shortest decimal that reads back as |x|, as digits × 10^pow
    let text = format!("{:e}", x.abs());
    let (mantissa, exp) = text.split_once('e').unwrap_or((text.as_str(), "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let Ok(n) = digits.parse::<u64>() else { return x };
    let pow = exp - (digits.len() as i32 - 1);
    // the 15th significant digit's place: a fraction past it is the binary's noise
    let fifteenth = exp - 14;
    let (n, pow) = if fifteenth < 0 { half_away(n, pow, fifteenth) } else { (n, pow) };
    let (n, pow) = half_away(n, pow, -(places as i32));
    let r: f64 = format!("{}e{}", n, pow).parse().unwrap_or(x);
    if r == 0.0 {
        0.0
    } else {
        r.copysign(x)
    }
}

/// `n × 10^pow` rounded half away from zero to a whole number of `10^at` (unchanged when it is one).
fn half_away(n: u64, pow: i32, at: i32) -> (u64, i32) {
    if at <= pow {
        return (n, pow);
    }
    // `n` has at most 17 digits: dropping more than 19 leaves nothing, and nothing to round up
    let Some(p) = 10u64.checked_pow((at - pow) as u32) else { return (0, at) };
    (n / p + u64::from(n % p >= p / 2), at)
}

/// W164 (format 5): each field a rule compares with `""` where a missing value lets the rule
/// through, as (the field as the rule writes it, the words): "OR-020 compares order.tracking_code
/// with "". A missing value passes that. Write filled(order.tracking_code)." A field a row leaves
/// out reads as null, and null is not `""`: `x != ""` holds when `x` is missing, and so do
/// `!(x == "")` and `x == "" implies …` (where the words say `!filled(x)`).
///
/// Not named: a field `required` says is declared `required: true` (it is given the field as the
/// rule writes it: `order.tracking_code`, a bare `tracking_code`, `self.tracking_code`); a field
/// the rule also compares with `null` or passes to `filled()`, since the rule handles a missing value
/// itself; a comparison where a missing value fails the rule (`x == ""` on its own), which the check
/// shows as a fail; a list's item (`tags.all(t, t != "")`), which is there or not, never left out;
/// text inside quotes. A comparison inside `?:`'s condition, `filter`, `exists_one` or another
/// function's arguments can go either way and is named. A rule that does not parse names nothing
/// (E009 says why).
pub fn empty_text_compares(id: &str, rule: &str, required: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    use cel::common::ast::{EntryExpr, Expr, LiteralValue};

    /// Whether the rule holds more often when the expression is true (`Holds`), when it is false
    /// (`Negated`, under a `!`), or either way.
    #[derive(Clone, Copy)]
    enum Sense {
        Holds,
        Negated,
        Either,
    }

    /// A field as the rule writes it (`order.tracking_code`), never a name a comprehension binds.
    fn path_of(e: &cel::IdedExpr, bound: &[String]) -> Option<String> {
        match &e.expr {
            Expr::Ident(n) if !bound.contains(n) => Some(n.clone()),
            Expr::Select(s) if !s.test => match &s.operand.expr {
                // a list's item's field: `r.reason`
                Expr::Ident(n) => Some(format!("{}.{}", n, s.field)),
                _ => path_of(&s.operand, bound).map(|p| format!("{}.{}", p, s.field)),
            },
            _ => None,
        }
    }

    struct Walk {
        /// (field, the comparison is `!=`, sense)
        found: Vec<(String, bool, Sense)>,
        /// fields the rule compares with null or passes to `filled()`
        handled: Vec<String>,
        bound: Vec<String>,
    }

    impl Walk {
        fn walk(&mut self, e: &cel::IdedExpr, sense: Sense) {
            let flip = match sense {
                Sense::Holds => Sense::Negated,
                Sense::Negated => Sense::Holds,
                Sense::Either => Sense::Either,
            };
            match &e.expr {
                Expr::Call(c) if c.target.is_none() => match (c.func_name.as_str(), c.args.as_slice()) {
                    ("!_", [a]) => self.walk(a, flip),
                    ("_&&_" | "_||_", args) => args.iter().for_each(|a| self.walk(a, sense)),
                    ("_?_:_", [cond, yes, no]) => {
                        self.walk(cond, Sense::Either);
                        self.walk(yes, sense);
                        self.walk(no, sense);
                    }
                    (op @ ("_==_" | "_!=_"), [a, b]) => {
                        for (side, other) in [(a, b), (b, a)] {
                            let Some(p) = path_of(side, &self.bound) else { continue };
                            match &other.expr {
                                Expr::Literal(LiteralValue::String(s)) if s.inner().is_empty() => self.found.push((p, op == "_!=_", sense)),
                                Expr::Literal(LiteralValue::Null) => self.handled.push(p),
                                _ => {}
                            }
                        }
                        self.walk(a, Sense::Either);
                        self.walk(b, Sense::Either);
                    }
                    ("filled", [a]) => {
                        if let Some(p) = path_of(a, &self.bound) {
                            self.handled.push(p);
                        }
                        self.walk(a, Sense::Either);
                    }
                    (_, args) => args.iter().for_each(|a| self.walk(a, Sense::Either)),
                },
                Expr::Call(c) => {
                    if let Some(t) = &c.target {
                        self.walk(t, Sense::Either);
                    }
                    c.args.iter().for_each(|a| self.walk(a, Sense::Either));
                }
                Expr::Select(s) => self.walk(&s.operand, Sense::Either),
                // `all` steps `accu && P` and `exists` `accu || P`, so P keeps the sense; `filter`
                // and `exists_one` step through `P ? … : …`, which makes it either
                Expr::Comprehension(c) => {
                    self.walk(&c.iter_range, Sense::Either);
                    self.walk(&c.accu_init, Sense::Either);
                    let n = self.bound.len();
                    self.bound.push(c.iter_var.clone());
                    self.bound.extend(c.iter_var2.clone());
                    self.bound.push(c.accu_var.clone());
                    self.walk(&c.loop_cond, Sense::Either);
                    self.walk(&c.loop_step, sense);
                    self.walk(&c.result, sense);
                    self.bound.truncate(n);
                }
                Expr::List(l) => l.elements.iter().for_each(|x| self.walk(x, Sense::Either)),
                Expr::Map(m) => {
                    for en in &m.entries {
                        match &en.expr {
                            EntryExpr::MapEntry(me) => {
                                self.walk(&me.key, Sense::Either);
                                self.walk(&me.value, Sense::Either);
                            }
                            EntryExpr::StructField(f) => self.walk(&f.value, Sense::Either),
                        }
                    }
                }
                Expr::Struct(s) => {
                    for en in &s.entries {
                        match &en.expr {
                            EntryExpr::MapEntry(me) => {
                                self.walk(&me.key, Sense::Either);
                                self.walk(&me.value, Sense::Either);
                            }
                            EntryExpr::StructField(f) => self.walk(&f.value, Sense::Either),
                        }
                    }
                }
                Expr::Ident(_) | Expr::Literal(_) | Expr::Unspecified => {}
            }
        }
    }

    let Ok(program) = compile(rule) else { return Vec::new() };
    let mut w = Walk { found: Vec::new(), handled: Vec::new(), bound: Vec::new() };
    w.walk(program.expression(), Sense::Holds);
    let mut out: Vec<(String, String)> = Vec::new();
    for (path, not_equal, sense) in w.found {
        // `null != ""` is true and `null == ""` false: a missing value passes where that helps the rule hold
        let passes = match sense {
            Sense::Holds => not_equal,
            Sense::Negated => !not_equal,
            Sense::Either => true,
        };
        if !passes || w.handled.contains(&path) || required(&path) || out.iter().any(|(p, _)| p == &path) {
            continue;
        }
        let write = if not_equal { format!("filled({})", path) } else { format!("!filled({})", path) };
        let words = format!("{} compares {} with \"\". A missing value passes that. Write {}.", id, path, write);
        out.push((path, words));
    }
    out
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
    /// A value input's value (format 4, item 9): `target_stage = "won"`. A rule reads it as it
    /// is; no row, no fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Json>,
}

impl ResolvedInput {
    /// What a rule binds the input's name to: its value, or its row as an object.
    pub fn json(&self) -> Json {
        self.value.clone().unwrap_or_else(|| Json::Object(self.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub action: String,
    /// pass | warn | fail
    pub verdict: String,
    pub summary: String,
    pub inputs: Vec<ResolvedInput>,
    pub results: Vec<RuleResult>,
    /// Who approves, for these inputs: the name that applies, names joined with " and ", or nothing
    /// (format 5). One entry with no `when` is its `by` as written, byte for byte.
    pub requires_approval_from: String,
    /// The entry of `approvals:` that applies: `{ by[], entry, of, when }` (format 5, spec A4).
    /// Absent when the action has none, or when it could not be worked out (the verdict says so).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<crate::approvals::ApprovalAnswer>,
    /// Who is asking and whether they may: `{ name, known_by, allowed }` (format 5, spec A4, M1).
    /// Absent when nobody said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller: Option<crate::approvals::CallerAnswer>,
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
    /// The previews whose keys the check read (`approvals@1`), on the action, its inputs' entities
    /// or a rule it ran (format freeze spec, 3a). Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<String>,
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
    // a composite key (format 4): its fields' values joined with `|`
    if t.composite_key() {
        return composite_key_of(rec, t);
    }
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

/// A row's composite key: its key fields' values, as text, joined with `|`.
pub fn composite_key_of(rec: &Record, t: &TypeDef) -> String {
    let parts: Vec<String> = t
        .key_properties()
        .iter()
        .map(|k| match rec.iter().find(|(f, _)| f.eq_ignore_ascii_case(k)).map(|(_, v)| v) {
            Some(Json::String(s)) => s.clone(),
            Some(Json::Null) | None => String::new(),
            Some(other) => other.to_string(),
        })
        .collect();
    crate::schema::row_key(&parts, t.escaped_keys)
}

fn label_of(rec: &Record, t: &TypeDef) -> String {
    let key = key_of(rec, t);
    match rec.get("name").and_then(|v| v.as_str()) {
        Some(n) if n != key => format!("{} ({})", n, key),
        _ => key,
    }
}

/// A row's label as a check's answer shows it ("Bea Example (o2)"): with a personal or restricted
/// value masked (format 4), and the key alone when the name, or the key itself, is one.
fn shown_label(ont: &Ontology, rec: &Record, t: &TypeDef, key: &str) -> String {
    let mut shown = vec![rec.clone()];
    crate::data::mask_rows(ont, &t.name, &mut shown);
    let name_masked = shown[0].get("name").and_then(|v| v.as_str()) == Some(crate::data::MASKED);
    if name_masked || key_of(&shown[0], t) != key {
        return key.to_string();
    }
    label_of(&shown[0], t)
}

/// What a row of `base` is that isn't of its kind `t`, by what the kind picks its rows by: "a Sale whose kind is
/// wholesale". A personal or restricted value is masked, and a private field is not named: the row may be one its
/// reader sees nothing else of.
fn not_the_kind(ont: &Ontology, t: &TypeDef, base: &str, rec: Record) -> String {
    let set = crate::private::PrivateSet::of(ont);
    let mut hidden = crate::private::hidden_columns(ont, &set, &t.name);
    hidden.extend(crate::private::hidden_columns(ont, &set, base));
    let (private, shown): (Vec<&String>, Vec<&String>) = t.where_all.keys().partition(|f| hidden.iter().any(|h| h.eq_ignore_ascii_case(f)));
    let mut rows = vec![rec];
    crate::data::mask_rows(ont, base, &mut rows);
    crate::data::mask_rows(ont, &t.name, &mut rows);
    let what: Vec<String> = shown.iter().map(|f| format!("{} is {}", f, rows[0].get(*f).map(|v| v.as_str().map(|x| x.to_string()).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "empty".into()))).collect();
    let whose = if what.is_empty() { " that isn't one".to_string() } else { format!(" whose {}", what.join(" and ")) };
    let also = if private.is_empty() { String::new() } else { format!(" ({} is picked by a private field)", crate::ontology::a_an(&t.name)) };
    format!("{}{}{}", crate::ontology::a_an(base), whose, also)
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
    for (input, written) in &action.inputs {
        let spec = InputSpec::parse(written);
        // an optional input left out (or null) is not there: the rules on its rows don't run
        let Some(v) = raw.get(input).filter(|v| !v.is_null()) else {
            if spec.optional {
                notes.push(if spec.is_value() {
                    format!("`{}` ({}) was not given; a rule that names it reads null", input, spec.words())
                } else {
                    format!("`{}` ({}) was not given, so the rules on its rows do not run, and a rule that names it reads null", input, spec.words())
                });
                continue;
            }
            return Err(anyhow!("missing input `{}` ({}). Inputs: {}", input, spec.words(),
                action.inputs.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join(", ")));
        };
        // a value, not a row: checked against what it takes, and read by rules as it is
        if let Some(kind) = &spec.value {
            let value = value_input(input, &spec, v)?;
            let key = key_text(&value).unwrap_or_default();
            out.push(ResolvedInput { name: input.clone(), type_name: kind.clone(), key, resolved: true, record: Record::new(), checked_as: Vec::new(), absent: Vec::new(), inline_row: false, value: Some(value) });
            continue;
        }
        // one of several entities: the one `kinds` names, the one whose rows have the key, or the
        // one whose fields the row's are
        let type_name = if spec.is_either() { pick_entity(ont, data, input, &spec, v, kinds.get(input))? } else { spec.entities.first().cloned().unwrap_or_default() };
        let declared = ont.type_(&type_name).ok_or_else(|| anyhow!("action input `{}` has unknown type `{}`", input, type_name))?;
        if spec.is_either() {
            notes.push(format!("`{}` was read as {} (it takes {})", input, crate::ontology::a_an(&declared.name), spec.words()));
        }
        // producer extends: the agent may say this input is a kind of the type the action takes
        let mut said: Option<String> = None;
        if let Some(k) = kinds.get(input) {
            let kt = ont.type_(k).ok_or_else(|| anyhow!("`kinds.{}` names {}, which is no entity here", input, k))?;
            if !ont.is_a(&kt.name, &declared.name) {
                return Err(anyhow!("{} is not a kind of {}, so it can't be passed as `{}`", kt.name, declared.name, input));
            }
            if kt.name != declared.name {
                said = Some(kt.name.clone());
            }
        }
        let t = said.as_ref().and_then(|k| ont.types.get(k)).unwrap_or(declared);
        match v {
            Json::Object(o) => {
                // a field the entity must never carry (format 4, item 10): refused, never read
                if let Some(f) = t.forbidden.iter().find(|f| o.keys().any(|k| k.eq_ignore_ascii_case(f))) {
                    return Err(anyhow!("`{}` carries `{}`, which {} must never carry (its `forbidden:` list): pass the row without it", input, f, t.name));
                }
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
                out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: true, record: rec, checked_as, absent, inline_row: false, value: None });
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
                        // a parent whose rows are its kinds' (format 4): the kind whose rows have the key
                        let from_kind = if t.rows_are_kinds() && said.is_none() { data.find_kind(&t.name, &key)?.map(|(k, _)| k).filter(|k| k != &t.name) } else { None };
                        let checked_as = match from_kind {
                            Some(k) => {
                                notes.push(format!("`{}` = {} is {} ({}'s rows are its kinds')", input, key, crate::ontology::a_an(&k), t.name));
                                vec![k]
                            }
                            None => checked_kinds(ont, &declared.name, said.as_deref(), &rec, input, notes),
                        };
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
                        out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: true, record: rec, checked_as, absent, inline_row, value: None })
                    }
                    None if t.is_where_kind() && t.rows_of.as_ref().map(|b| data.find(b, &key).ok().flatten().is_some()).unwrap_or(false) => {
                        // consumer super: a row of the parent that is not this kind
                        let base = t.rows_of.clone().unwrap_or_default();
                        let rec = data.find(&base, &key)?.unwrap_or_default();
                        return Err(anyhow!("`{}` needs {}; {} is {}", input, crate::ontology::a_an(&t.name), key, not_the_kind(ont, t, &base, rec)));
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
                        out.push(ResolvedInput { name: input.clone(), type_name: declared.name.clone(), key, resolved: false, record: rec, checked_as: said.clone().into_iter().collect(), absent: Vec::new(), inline_row: false, value: None });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Which of an either-or input's entities a value is (format 4, item 9): the one `kinds` names (or
/// the one it is a kind of); for a key, the one whose rows read here have it; for a row, the one
/// that declares every field it carries. Otherwise an error that says how to tell.
fn pick_entity(ont: &Ontology, data: &DataLayer, input: &str, spec: &InputSpec, v: &Json, said: Option<&String>) -> Result<String> {
    let alts: Vec<&TypeDef> = spec.entities.iter().filter_map(|e| ont.type_(e)).collect();
    let first = alts.first().map(|t| t.name.as_str()).unwrap_or("…");
    let say = |why: &str| anyhow!("`{}` may be {}, and {}: say which with `kinds: {{\"{}\": \"{}\"}}` over MCP, or `--kind {}={}` on the CLI", input, spec.words(), why, input, first, input, first);
    if let Some(k) = said {
        let kt = ont.type_(k).ok_or_else(|| anyhow!("`kinds.{}` names {}, which is no entity here", input, k))?;
        return alts.iter().find(|a| ont.is_a(&kt.name, &a.name)).map(|a| a.name.clone()).ok_or_else(|| anyhow!("`{}` takes {}, and {} is none of them", input, spec.words(), kt.name));
    }
    let hits: Vec<String> = match v {
        Json::Object(o) => alts
            .iter()
            .filter(|a| {
                let declares = |f: &str| std::iter::once(a.name.clone()).chain(ont.all_kinds_of(&a.name)).filter_map(|k| ont.types.get(&k)).any(|x| x.properties.keys().any(|p| p.eq_ignore_ascii_case(f)));
                o.keys().all(|f| declares(f))
            })
            .map(|a| a.name.clone())
            .collect(),
        other => {
            let key = key_text(other).unwrap_or_default();
            alts.iter().filter(|a| data.find(&a.name, &key).ok().flatten().is_some()).map(|a| a.name.clone()).collect()
        }
    };
    match hits.as_slice() {
        [one] => Ok(one.clone()),
        [] if matches!(v, Json::Object(_)) => Err(say("none of them declares every field the row passed carries")),
        [] => Err(say("no rows read here have that key")),
        many => {
            // "both" / "each of them" when every one fits, else the ones that do
            let which = match (many.len() == alts.len(), many.len()) {
                (true, 2) => "both".to_string(),
                (true, _) => "each of them".to_string(),
                _ => many.join(" and "),
            };
            Err(if matches!(v, Json::Object(_)) { say(&format!("the row passed fits {}", which)) } else { say(&format!("rows of {} have that key", which)) })
        }
    }
}

/// A value input's value, as it takes it: text for a string, a whole number, a number, true or
/// false, a date (2026-12-01), a date and time (RFC 3339), or one of an enum's values. Numbers
/// and booleans written as text are read as what they say.
fn value_input(input: &str, spec: &InputSpec, v: &Json) -> Result<Json> {
    let kind = spec.value.as_deref().unwrap_or("string");
    let text = match v {
        Json::String(s) => Some(s.trim().to_string()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    let bad = || anyhow!("`{}` takes {}; {} is not one", input, spec.words(), v);
    let out = match kind {
        "string" => match v {
            Json::String(_) | Json::Number(_) | Json::Bool(_) => Json::String(text.unwrap_or_default()),
            _ => return Err(bad()),
        },
        "integer" => match (v, text.as_deref().and_then(|t| t.parse::<i64>().ok())) {
            (Json::Number(n), _) if n.is_i64() || n.is_u64() => v.clone(),
            (Json::String(_), Some(i)) => json!(i),
            _ => return Err(bad()),
        },
        "number" => match (v, text.as_deref().and_then(|t| t.parse::<f64>().ok())) {
            (Json::Number(_), _) => v.clone(),
            (Json::String(_), Some(f)) => json!(f),
            _ => return Err(bad()),
        },
        "boolean" => match (v, text.as_deref()) {
            (Json::Bool(_), _) => v.clone(),
            (Json::String(_), Some("true")) => json!(true),
            (Json::String(_), Some("false")) => json!(false),
            _ => return Err(bad()),
        },
        "date" => match text.as_deref().filter(|_| v.is_string()) {
            Some(t) if chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d").is_ok() => json!(t),
            _ => return Err(anyhow!("`{}` takes a date written 2026-12-01; {} is not one", input, v)),
        },
        "datetime" => match text.as_deref().filter(|_| v.is_string()) {
            Some(t) if chrono::DateTime::parse_from_rfc3339(t).is_ok() || chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S").is_ok() => json!(t),
            _ => return Err(anyhow!("`{}` takes a date and time written 2026-12-01T09:30:00Z; {} is not one", input, v)),
        },
        "enum" => match text.as_deref().and_then(|t| spec.values.iter().find(|x| x.eq_ignore_ascii_case(t))) {
            Some(x) => json!(x),
            None => return Err(anyhow!("`{}` takes one of {}; {} is none of them", input, spec.values.join(", "), v)),
        },
        _ => return Err(bad()),
    };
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
    link_holds(ont, data, rel, (&f.record, &f.key), (&t.record, &t.key))
}

/// `linked` on two rows and their keys (the link's start, then its end).
fn link_holds(ont: &Ontology, data: &DataLayer, rel: &crate::ontology::Relationship, f: (&Record, &String), t: (&Record, &String)) -> Linked {
    #[derive(Clone, Copy)]
    struct End<'a> {
        record: &'a Record,
        key: &'a String,
    }
    let (f, t) = (End { record: f.0, key: f.1 }, End { record: t.0, key: t.1 });
    // a link resolved elsewhere (format 4): no field here names the other end, so these rows can
    // never say "not linked"
    if f.key.is_empty() || t.key.is_empty() || rel.resolved.is_some() {
        return Linked::NotLookedUp;
    }
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    if let Some(src) = &rel.source {
        return match data.link_pair(rel, f.key, t.key) {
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
            Some(v) if same(&v, other.key) => Linked::Yes,
            Some(v) => Linked::No(format!("{}'s {} is {}", holder.key, via, v)),
            None => Linked::NotLookedUp,
        };
    }
    // no table and no `via:`: one row names the other by the other's key, never by its own
    let key_field = |ty: &str| ont.type_(ty).filter(|x| !x.composite_key()).and_then(|x| x.key_property());
    for (holder, other, holder_ty, other_ty) in [(&f, &t, &rel.from, &rel.to), (&t, &f, &rel.to, &rel.from)] {
        let Some(kf) = key_field(other_ty) else { continue };
        if key_field(holder_ty).map(|own| own.eq_ignore_ascii_case(&kf)).unwrap_or(false) {
            continue;
        }
        let Some(v) = holder.record.get(&kf).and_then(key_text) else { continue };
        return if same(&v, other.key) { Linked::Yes } else { Linked::No(format!("{}'s {} is {}", holder.key, kf, v)) };
    }
    Linked::NotLookedUp
}

/// Which end of a link holds its `via:` field: `Some(true)` the start, `Some(false)` the end,
/// `None` when neither does (E030). The holder carries the other end's key, so an end whose own key
/// field is the `via` field never is one: a Workspace keyed `workspace_id` with
/// `has_connectors: { to: Connector, via: workspace_id }` is linked through the Connector's
/// `workspace_id`, never through its own.
pub fn via_holder(ont: &Ontology, rel: &crate::ontology::Relationship, via: &str) -> Option<bool> {
    let holds = |ty: &str| {
        let Some(t) = ont.type_(ty) else { return false };
        let own_key = !t.composite_key() && t.key_property().map(|k| k.eq_ignore_ascii_case(via)).unwrap_or(false);
        !own_key && t.properties.keys().any(|p| p.eq_ignore_ascii_case(via))
    };
    if holds(&rel.from) {
        Some(true)
    } else if holds(&rel.to) {
        Some(false)
    } else {
        None
    }
}

/// A guardrail's `sql:` run through Lorefile's own door with `{{name.field}}` filled from the rows
/// this evaluation binds (each as an SQL literal): holds when it returns no row. It reads the rows
/// unmasked, like the rule itself does, so a guardrail about a personal field compares the value
/// and not `•••`; only the verdict leaves here.
pub fn sql_holds(data: &DataLayer, sql: &str, vars: &IndexMap<String, Json>) -> Result<bool, String> {
    let filled = fill_sql(sql, vars)?;
    match data.query_raw(&filled, 5) {
        Ok(r) => Ok(r.rows.is_empty()),
        Err(e) => Err(format!("its `sql:` could not run here ({}); the rows it reads must be readable here (csv, parquet or duckdb in the space)", e)),
    }
}

/// `{{name.field}}` in a guardrail's SQL replaced by that value as an SQL literal ('text' with
/// quotes doubled, numbers and booleans as they are, NULL); a name the rule doesn't bind is an error.
pub fn fill_sql(sql: &str, vars: &IndexMap<String, Json>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = sql;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let j = after.find("}}").ok_or("a `{{` in the guardrail's sql: is never closed")?;
        let name = after[..j].trim();
        let v = match name.split_once('.') {
            Some((head, field)) => vars.get(head).and_then(|r| r.get(field)).cloned(),
            None => vars.get(name).cloned(),
        };
        let lit = match v {
            None => return Err(format!("its `sql:` names `{{{{{}}}}}`, which this check binds to no value", name)),
            Some(Json::Null) => "NULL".to_string(),
            Some(Json::Bool(b)) => b.to_string().to_uppercase(),
            Some(Json::Number(n)) => n.to_string(),
            Some(Json::String(s)) => format!("'{}'", s.replace('\'', "''")),
            Some(other) => format!("'{}'", other.to_string().replace('\'', "''")),
        };
        out.push_str(&lit);
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The rows `rows(x, "Link")` names, for one row `x` of entity `ty`: the rows at the link's other
/// end (the start's rows that point at `x` when `x` is at its end, the end's rows `x` points at
/// otherwise). A list passed inline in `x`'s row under the link's name is taken as it is; else
/// they are read here and matched by the link (its table, its `via:`, or the key a row names).
/// An error in words when they can't be read here, or the link can't tell. With the rows, the
/// entity they are rows of.
fn linked_rows(ont: &Ontology, data: &DataLayer, link: &str, ty: &str, rec: &Record) -> Result<(String, Vec<Json>), String> {
    let rels = ont.relationship(link);
    let at_end: Vec<&crate::ontology::Relationship> = rels.iter().copied().filter(|r| ont.is_a(ty, &r.to)).collect();
    let at_start: Vec<&crate::ontology::Relationship> = rels.iter().copied().filter(|r| ont.is_a(ty, &r.from)).collect();
    let (rel, incoming) = match (at_end.first(), at_start.first()) {
        (Some(r), _) => (*r, true),
        (None, Some(r)) => (*r, false),
        _ if rels.is_empty() => return Err(format!("there is no link `{}`", link)),
        _ => return Err(format!("`{}` is a link of {} → {}, and this row is {}", link, rels[0].from, rels[0].to, crate::ontology::a_an(ty))),
    };
    let other = if incoming { &rel.from } else { &rel.to };
    // passed inline: a list under the link's name, qualified or bare
    for k in [rel.qualified(), rel.name.clone(), link.to_string()] {
        if let Some(Json::Array(a)) = rec.iter().find(|(x, _)| x.eq_ignore_ascii_case(&k)).map(|(_, v)| v) {
            return Ok((other.clone(), a.clone()));
        }
    }
    let Some(ot) = ont.type_(other) else { return Err(format!("{} is not an entity here", other)) };
    let pass = format!("pass them as a list in the row, under \"{}\"", rel.qualified());
    if rel.resolved.is_some() {
        return Err(format!("`{}` is resolved elsewhere, so no field here says which {} rows it links: {}", rel.qualified(), ot.name, pass));
    }
    if !data.is_local(ot) {
        return Err(format!("needs the {} rows linked by `{}`, which are not readable here: {}", ot.name, rel.qualified(), pass));
    }
    let rows = data.instances(&ot.name).map_err(|e| format!("could not read {} rows ({}): {}", ot.name, e, pass))?;
    let this_t = ont.type_(ty);
    let key_of_rec = |r: &Record, t: Option<&TypeDef>| t.map(|t| key_of(r, t)).unwrap_or_default();
    let this_key = key_of_rec(rec, this_t);
    let mut out = Vec::new();
    for r in &rows {
        let other_key = key_of_rec(r, Some(ot));
        let verdict = if incoming { link_holds(ont, data, rel, (r, &other_key), (rec, &this_key)) } else { link_holds(ont, data, rel, (rec, &this_key), (r, &other_key)) };
        match verdict {
            Linked::Yes => out.push(Json::Object(r.iter().map(|(k, v)| (k.clone(), v.clone())).collect())),
            Linked::No(_) => {}
            Linked::NotLookedUp => return Err(format!("can't tell which {} rows `{}` links to this one: say `via: <field>` on the link, or {}", ot.name, rel.qualified(), pass)),
        }
    }
    Ok((ot.name.clone(), out))
}

/// A rule's `rows(x, "Link")` calls, each replaced by a variable holding that list for this
/// evaluation. `x` must be a name the rule binds to a row (an input, `self`, a link's end).
/// Returns the expression to evaluate, or why a list could not be had. Each list's entity goes
/// into `types` under the list's name, as the row's own does.
fn with_rows(ont: &Ontology, data: &DataLayer, e: &cel::IdedExpr, vars: &mut IndexMap<String, Json>, types: &mut HashMap<String, String>) -> Result<cel::IdedExpr, String> {
    use cel::common::ast::{Expr, LiteralValue};
    let mut out = e.clone();
    let mut problem: Option<String> = None;
    let mut n = 0usize;
    fn walk(x: &mut cel::IdedExpr, f: &mut dyn FnMut(&mut cel::IdedExpr) -> bool) {
        if f(x) {
            return;
        }
        match &mut x.expr {
            Expr::Call(c) => {
                if let Some(t) = &mut c.target {
                    walk(t, f);
                }
                for a in c.args.iter_mut() {
                    walk(a, f);
                }
            }
            Expr::Select(s) => walk(&mut s.operand, f),
            Expr::Comprehension(c) => {
                walk(&mut c.iter_range, f);
                walk(&mut c.accu_init, f);
                walk(&mut c.loop_cond, f);
                walk(&mut c.loop_step, f);
                walk(&mut c.result, f);
            }
            Expr::List(l) => l.elements.iter_mut().for_each(|y| walk(y, f)),
            Expr::Map(m) => {
                for en in m.entries.iter_mut() {
                    if let cel::common::ast::EntryExpr::MapEntry(me) = &mut en.expr {
                        walk(&mut me.key, f);
                        walk(&mut me.value, f);
                    }
                }
            }
            _ => {}
        }
    }
    walk(&mut out, &mut |x| {
        let Expr::Call(c) = &x.expr else { return false };
        if c.func_name != "rows" || c.target.is_some() {
            return false;
        }
        let (Some(Expr::Ident(name)), Some(Expr::Literal(LiteralValue::String(link)))) = (c.args.first().map(|a| &a.expr), c.args.get(1).map(|a| &a.expr)) else {
            problem.get_or_insert_with(|| "rows() takes a row's name and a link in quotes: rows(order, \"Refund.for_order\")".into());
            return true;
        };
        let (Some(ty), Some(Json::Object(row))) = (types.get(name), vars.get(name)) else {
            problem.get_or_insert_with(|| format!("rows() reads the links of a row the rule names (an input, `self`); `{}` is not one", name));
            return true;
        };
        let rec: Record = row.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        match linked_rows(ont, data, link, ty, &rec) {
            Ok((entity, list)) => {
                let var = format!("__rows_{}", n);
                n += 1;
                vars.insert(var.clone(), Json::Array(list));
                types.insert(var.clone(), entity);
                x.expr = Expr::Ident(var);
            }
            Err(e) => {
                problem.get_or_insert(e);
            }
        }
        true
    });
    match problem {
        Some(p) => Err(p),
        None => Ok(out),
    }
}

/// A field this evaluation can't read: a binding converts it by dividing by a number that is no
/// finite number above 0, which `validate` refuses (E035) and the rows read as null. Why the rule
/// can't be evaluated, when it reads one: it answers unknown whatever it says, since a null could
/// let it pass (0.3.5).
///
/// An entity's rows can sit under three names: its own, an entity it inherits from (a parent whose
/// rows are its kinds') and a kind of it (a `where` kind shows its parent's rows). The rule reads
/// one when its text names the field (as a word) and the evaluation binds the refusing entity under
/// any of them: an input, `self`, or the rows of a link (`rows(claim, 'Claim.about')` over a link to
/// the parent). Its `sql:` reads one when the query names any entity's refused field or picks it
/// with a column pattern (`columns('am.*')`, see `wildcard_covers`), or names a view under which
/// the refusing entity's rows sit. SQL can read every entity's rows, and a query can reach a column
/// without spelling it (by position, `t(a, b)`). Both err towards unknown.
fn refused_read(ont: &Ontology, rule: &str, sql: Option<&str>, types: &HashMap<String, String>) -> Option<String> {
    let names = |text: &str, word: &str| -> bool {
        let w = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let (low, f) = (text.to_ascii_lowercase(), word.to_ascii_lowercase());
        low.match_indices(&f).any(|(i, _)| !low[..i].chars().next_back().map(w).unwrap_or(false) && !low[i + f.len()..].chars().next().map(w).unwrap_or(false))
    };
    // every entity's refused conversions: (entity, field, divisor)
    let refused: Vec<(&TypeDef, &String, f64)> = ont
        .types
        .values()
        .flat_map(|t| [t.source.as_ref(), t.sample.as_ref()].into_iter().flatten().flat_map(move |b| b.convert.iter().map(move |(f, c)| (t, f, c))))
        .filter_map(|(t, f, c)| match c {
            Convert::Divide { divide_by } if !Convert::divisor_ok(*divide_by) => Some((t, f, *divide_by)),
            _ => None,
        })
        .collect();
    if refused.is_empty() {
        return None;
    }
    let why = |t: &TypeDef, f: &str, by: f64| format!("`{}` can't be read: {}'s binding divides it by {}, which Lorefile refuses (E035; a divisor is a finite number above 0), so this rule can't say whether it holds", f, t.name, by);
    // the names an entity's rows sit under: its own, its ancestors' and its kinds'
    let under = |name: &str| -> Vec<String> {
        let mut views = ont.self_and_ancestors(name);
        views.extend(ont.types.values().filter(|k| k.name != name && ont.is_a(&k.name, name)).map(|k| k.name.clone()));
        views
    };
    let bound: Vec<&String> = types.values().collect();
    if let Some((t, f, by)) = refused.iter().find(|(t, f, _)| under(&t.name).iter().any(|v| bound.contains(&v)) && names(rule, f)) {
        return Some(why(t, f, *by));
    }
    let q = sql?;
    let carries = |t: &TypeDef| -> bool { under(&t.name).iter().any(|v| names(q, v)) };
    let picks = |f: &str| names(q, f) || wildcard_covers(q, f);
    // a view that carries it, the field picked there first (then not), then the field picked on its own
    let hit = refused
        .iter()
        .find(|(t, f, _)| carries(t) && picks(f))
        .or_else(|| refused.iter().find(|(t, _, _)| carries(t)))
        .or_else(|| refused.iter().find(|(_, f, _)| picks(f)));
    hit.map(|(t, f, by)| why(t, f, *by))
}

/// Does a column pattern in `sql` pick the column `field`? DuckDB picks columns by pattern with
/// `COLUMNS('regex')` and with `* LIKE`, `* ILIKE`, `* GLOB` or `* SIMILAR TO` and a pattern.
/// `COLUMNS(…)` holding a lambda, or anything but a pattern, a list of names or `*`, could pick any
/// column, so it picks every one, as does a pattern that doesn't compile or comes after `NOT`. A
/// list names its columns, and `*` or `COLUMNS(*)` picks the columns of the views the query names:
/// `refused_read` asks about both by name. A pattern is matched anywhere in the name and without
/// regard to case, which picks at least what DuckDB picks: a doubt reads as picked.
fn wildcard_covers(sql: &str, field: &str) -> bool {
    let low = sql.to_ascii_lowercase();
    let matches = |pattern: &str| regex::RegexBuilder::new(pattern).case_insensitive(true).build().map(|re| re.is_match(field)).unwrap_or(true);
    // the quoted text `rest` starts with (a tail of `low`), a doubled quote read as one, in its own case
    let quoted = |rest: &str| -> Option<String> {
        let q = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
        let mut out = String::new();
        let mut it = sql[low.len() - rest.len() + 1..].chars().peekable();
        while let Some(c) = it.next() {
            if c == q {
                if it.peek() != Some(&q) {
                    break;
                }
                it.next();
            }
            out.push(c);
        }
        Some(out)
    };
    // COLUMNS(…): the regex inside, or a lambda or other expression
    for (i, _) in low.match_indices("columns") {
        if low[..i].ends_with(is_word) {
            continue;
        }
        let Some(arg) = low[i + "columns".len()..].trim_start().strip_prefix('(').map(str::trim_start) else { continue };
        match arg.chars().next() {
            Some('\'' | '"') if quoted(arg).is_some_and(|p| !matches(&p)) => {}
            Some('[' | '*' | ')') => {}
            _ => return true,
        }
    }
    // * [NOT] LIKE | ILIKE | GLOB | SIMILAR TO 'pattern'
    for (i, _) in low.match_indices('*') {
        let rest = low[i + 1..].trim_start();
        let after_not = after_word(rest, "not");
        let negated = after_not.is_some();
        let rest = after_not.unwrap_or(rest);
        let (kind, rest) = if let Some(r) = after_word(rest, "ilike").or_else(|| after_word(rest, "like")) {
            ("like", r)
        } else if let Some(r) = after_word(rest, "glob") {
            ("glob", r)
        } else if let Some(r) = after_word(rest, "similar").and_then(|r| after_word(r, "to")) {
            ("similar", r)
        } else {
            continue;
        };
        let Some(p) = quoted(rest) else { continue };
        let pattern = if kind == "similar" {
            format!("^(?:{})$", p)
        } else {
            let mut re = String::from("^");
            let mut it = p.chars();
            while let Some(c) = it.next() {
                match (kind, c) {
                    ("like", '%') | ("glob", '*') => re.push_str(".*"),
                    ("like", '_') | ("glob", '?') => re.push('.'),
                    // a set (`[a-c]`, `[!x]`) is read as any one character: it picks more, never less
                    ("glob", '[') => {
                        for c in it.by_ref() {
                            if c == ']' {
                                break;
                            }
                        }
                        re.push('.');
                    }
                    _ => re.push_str(&regex::escape(&c.to_string())),
                }
            }
            re.push('$');
            re
        };
        if negated || matches(&pattern) {
            return true;
        }
    }
    false
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `text` after the word `w` at its start and the spaces after it; `None` when it doesn't start
/// with the whole word.
fn after_word<'a>(text: &'a str, w: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(w)?;
    (!rest.starts_with(is_word)).then_some(rest.trim_start())
}

/// The values of masked fields (personal, restricted; format 4) in the rows an evaluation binds,
/// as text, longest first: what an error's words may not repeat. Each name's entity is in `types`
/// (a `rows()` list's is the link's other end).
fn masked_values(ont: &Ontology, vars: &IndexMap<String, Json>, types: &HashMap<String, String>) -> Vec<String> {
    let as_record = |o: &serde_json::Map<String, Json>| -> Record { o.iter().map(|(k, v)| (k.clone(), v.clone())).collect() };
    let text = |v: &Json| match v {
        Json::String(s) if !s.is_empty() => Some(s.clone()),
        Json::Number(n) => Some(n.to_string()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    let mut out: Vec<String> = Vec::new();
    for (name, v) in vars {
        let Some(ty) = types.get(name) else { continue };
        let rows: Vec<Record> = match v {
            Json::Object(o) => vec![as_record(o)],
            Json::Array(a) => a.iter().filter_map(Json::as_object).map(as_record).collect(),
            _ => continue,
        };
        let mut shown = rows.clone();
        crate::data::mask_rows(ont, ty, &mut shown);
        for (raw, m) in rows.iter().zip(&shown) {
            for (k, v) in raw {
                if m.get(k) != Some(v) {
                    if let Some(t) = text(v) {
                        if !out.contains(&t) {
                            out.push(t);
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out
}

/// `text` with each value in `hidden` replaced by `•••` where it stands whole (not inside a longer
/// word or number), so the rest of the message stays: "Unsupported binary operator 'add':
/// String("•••"), Int(1)".
fn scrub(text: String, hidden: &[String]) -> String {
    let whole = |c: Option<char>| c.map(|c| !c.is_alphanumeric()).unwrap_or(true);
    let mut out = text;
    for h in hidden.iter().filter(|h| !h.is_empty()) {
        let mut done = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(h.as_str()) {
            let (before, after) = (rest[..i].chars().next_back(), rest[i + h.len()..].chars().next());
            done.push_str(&rest[..i]);
            done.push_str(if whole(before) && whole(after) { crate::data::MASKED } else { h });
            rest = &rest[i + h.len()..];
        }
        done.push_str(rest);
        out = done;
    }
    out
}

/// Runs an action's plan (`Ontology::check_plan`) against its resolved inputs: every rule on the
/// action, on each input's entity, its parents and its links, the rules of the kinds the inputs'
/// rows were checked as, and what `checks` lists, less what it skips.
fn evaluate_all(ont: &Ontology, data: &DataLayer, action: &ActionDef, plan: &CheckPlan, inputs: &[ResolvedInput], notes: &mut Vec<String>) -> Vec<RuleResult> {
    let recs: IndexMap<String, &ResolvedInput> = inputs.iter().map(|i| (i.name.clone(), i)).collect();
    // optional inputs left out (format 4, item 9): null to a rule that names them, and the rules on
    // their rows don't apply
    let left_out: Vec<String> = action.inputs.keys().filter(|n| !recs.contains_key(*n)).cloned().collect();
    // why a rule an input led to does not apply: that input was left out, or is another of its entities
    let not_here = |p: &crate::reach::Planned| -> Vec<String> {
        let mut why: Vec<String> = Vec::new();
        for n in p.because.iter().flat_map(|b| b.inputs.iter()) {
            let w = match (recs.get(n), action.input(n)) {
                (None, Some(sp)) if sp.optional => format!("`{}` was not given", n),
                (Some(ri), Some(sp)) if sp.is_either() => format!("`{}` is {}", n, crate::ontology::a_an(&ri.type_name)),
                _ => continue,
            };
            if !why.contains(&w) {
                why.push(w);
            }
        }
        why
    };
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
        // a link an effect would make with an optional input that was left out
        let mut link_left_out = false;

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
                if bindings.is_empty() {
                    let why = not_here(p);
                    if !why.is_empty() {
                        notes.push(format!("{} is a rule on {} rows, and {}, so it does not apply here", c.id, t.name, why.join("; ")));
                        continue;
                    }
                }
            }
            // a rule on a field set (format 4): each input whose entity includes it, once per
            // include, reading the set's fields by the set's own names (a prefix taken off)
            Some(Kind::FieldSet) => {
                let set = ont.field_set(&c.applies_to).cloned().unwrap_or_default();
                for (name, ri) in recs.iter().filter(|(_, ri)| ri.value.is_none()) {
                    let ty = ri.checked_as.first().cloned().unwrap_or(ri.type_name.clone());
                    for inc in ont.includes_of(&ty, &set.name) {
                        let mut vars: IndexMap<String, Json> = ri.record.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                        let mut own = serde_json::Map::new();
                        for f in set.properties.keys() {
                            let v = ri.record.iter().find(|(k, _)| k.eq_ignore_ascii_case(&inc.field_name(f))).map(|(_, v)| v.clone()).unwrap_or(Json::Null);
                            vars.insert(f.clone(), v.clone());
                            own.insert(f.clone(), v);
                        }
                        let obj = Json::Object(own);
                        vars.insert(snake(&set.name), obj.clone());
                        vars.insert("self".into(), obj);
                        bindings.push((vec![name.clone()], vars));
                    }
                }
                if bindings.is_empty() {
                    notes.push(format!("{} is a rule on the field set `{}`, and no input's entity includes it, so it does not apply here", c.id, set.name));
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
                        if let Some(gone) = [&edge.from, &edge.to].into_iter().find(|n| left_out.contains(*n)) {
                            notes.push(format!("{} is a rule on the link `{}`, and `{}` was not given, so the link is not made and it does not apply here", c.id, edge.relationship, gone));
                            link_left_out = true;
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
                            let (fj, tj) = (f.json(), t.json());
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
                if bindings.is_empty() && link_left_out {
                    continue;
                }
                if bindings.is_empty() {
                    if let Some(b) = plan.both_ends.get(&c.id) {
                        // an end left out, or an either-or end that is another entity: not this link
                        let off: Vec<String> = [(&b.from, &b.link.from), (&b.to, &b.link.to)]
                            .into_iter()
                            .filter_map(|(n, end)| match recs.get(n) {
                                None => Some(format!("`{}` was not given", n)),
                                Some(ri) if !ont.is_a(&ri.type_name, end) => Some(format!("`{}` is {}", n, crate::ontology::a_an(&ri.type_name))),
                                _ => None,
                            })
                            .collect();
                        if !off.is_empty() {
                            notes.push(format!("{} is a rule on the link `{}`, and {}, so it does not apply here", c.id, b.link.qualified(), off.join("; ")));
                            continue;
                        }
                        if let (Some(f), Some(t)) = (recs.get(&b.from), recs.get(&b.to)) {
                            match linked(ont, data, b.link, f, t) {
                                Linked::No(why) => {
                                    notes.push(format!("{} is a rule on the link `{}`, and `{}` = {} and `{}` = {} are not linked ({}), so it does not apply here", c.id, b.link.qualified(), b.from, f.key, b.to, t.key, why));
                                    continue;
                                }
                                Linked::Yes => {}
                                Linked::NotLookedUp => link_note = Some(NOT_LOOKED_UP.to_string()),
                            }
                            let (fj, tj) = (f.json(), t.json());
                            let mut vars: IndexMap<String, Json> = recs.iter().map(|(n, ri)| (n.clone(), ri.json())).collect();
                            vars.extend(left_out.iter().map(|n| (n.clone(), Json::Null)));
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
                vars.insert(name.clone(), ri.json());
            }
            // an optional input left out is null: `proof_client == null || proof_client.anonymised`
            for n in &left_out {
                vars.insert(n.clone(), Json::Null);
            }
            vars.insert("action".into(), json!(action.name));
            bindings.push((recs.keys().cloned().collect(), vars));
        }

        for (bound_to, mut vars) in bindings {
            let labels: Vec<String> = bound_to
                .iter()
                .map(|b| recs.get(b).map(|ri| format!("{}={}", b, if ri.key.is_empty() { "?".into() } else { ri.key.clone() })).unwrap_or(b.clone()))
                .collect();
            // the entity each name this evaluation binds stands for: what `rows(x, "Link")` needs
            let mut types: HashMap<String, String> = HashMap::new();
            for (name, ri) in recs.iter().filter(|(_, ri)| ri.value.is_none()) {
                types.insert(name.clone(), ri.checked_as.first().cloned().unwrap_or(ri.type_name.clone()));
            }
            if let [only] = bound_to.as_slice() {
                if let Some(ri) = recs.get(only) {
                    let ty = ri.checked_as.first().cloned().unwrap_or(ri.type_name.clone());
                    for n in ont.self_and_ancestors(&ty) {
                        types.insert(snake(&n), ty.clone());
                    }
                    types.insert("self".into(), ty.clone());
                }
            }
            if let [f, t] = bound_to.as_slice() {
                for (end, input) in [("from", f), ("to", t)] {
                    if let Some(ri) = recs.get(input) {
                        types.insert(end.into(), ri.type_name.clone());
                        types.insert(snake(&ri.type_name), ri.type_name.clone());
                    }
                }
            }
            let expr = match with_rows(ont, data, program.expression(), &mut vars, &mut types) {
                Ok(e) => e,
                Err(why) => {
                    results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("could not evaluate for {}", labels.join(", ")), rationale: c.rationale.clone(), error: Some(scrub(why, &masked_values(ont, &vars, &types))), grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None });
                    continue;
                }
            };
            // a field whose conversion Lorefile refuses (E035) reads as null, and a null can let a
            // rule through (`amount == null || amount >= 0`): a rule that names one answers unknown
            if let Some(why) = refused_read(ont, &c.rule, c.sql.as_deref(), &types) {
                results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("could not evaluate for {}", labels.join(", ")), rationale: c.rationale.clone(), error: Some(why), grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None });
                continue;
            }
            // a guardrail's `sql:` about this check's rows (it names `{{input.field}}`): a query over the
            // rows read here that returns the rows that break it; it holds when none come back, after
            // the rule itself holds. A whole-table query is `validate --rows`'s, never every action's.
            let outcome = match (eval_expr(&expr, &vars), c.sql.as_deref().map(str::trim).filter(|q| q.contains("{{"))) {
                (Ok(true), Some(q)) => sql_holds(data, q, &vars),
                (other, _) => other,
            };
            match outcome {
                Ok(true) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: true, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("holds for {}", labels.join(", ")), rationale: c.rationale.clone(), error: None, grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
                // an info rule that does not hold is a note, not a violation
                Ok(false) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("{} for {}", if c.severity == Severity::Info { "noted" } else { "violated" }, labels.join(", ")), rationale: c.rationale.clone(), error: None, grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
                // an error's words never repeat a personal or restricted value the rows hold
                Err(e) => results.push(RuleResult { id: c.id.clone(), name: c.name.clone(), severity: c.severity, passed: false, applies_to: c.applies_to.clone(), bound_to, rule: c.rule.clone(), message: format!("could not evaluate for {}", labels.join(", ")), rationale: c.rationale.clone(), error: Some(scrub(e, &masked_values(ont, &vars, &types))), grade: None, because: String::new(), upgrade: None, note: link_note.clone(), waived: None }),
            }
        }
    }
    results.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.passed.cmp(&b.passed)).then(a.id.cmp(&b.id)));
    results
}

/// What a guardrail's rule reads: each name it uses bare (`fraud_hold`, `amount`), with no name
/// before it, and each field it reads off a name (`order.customer_id` is `(Some("order"),
/// "customer_id")`).
fn rule_reads(ont: &Ontology, id: &str) -> Vec<(Option<String>, String)> {
    let Some(c) = ont.constraint(id) else { return Vec::new() };
    match compile(&c.rule) {
        Ok(p) => variables_of(&p).into_iter().map(|v| (None, v)).chain(field_reads(&p).into_iter().map(|(h, f)| (Some(h), f))).collect(),
        Err(_) => Vec::new(),
    }
}

/// Whether a rule reads a field (`is`) of the row bound as `ri`: bare, or off `ri`'s own name, or
/// off a name no other input has (the entity's own, `self`, a link's end). `customer.customer_id`
/// is never a read of the row passed as `payment_method`.
fn reads_from(reads: &[(Option<String>, String)], ri: &ResolvedInput, inputs: &[ResolvedInput], is: impl Fn(&str) -> bool) -> bool {
    reads.iter().any(|(head, f)| {
        is(f)
            && match head {
                None => true,
                Some(h) => *h == ri.name || !inputs.iter().any(|o| o.name == *h),
            }
    })
}

/// "data/orders.csv has no column fraud_hold; read as null (EC-900 reads it)": for each input
/// whose row was read from a file here, the declared fields that file has no column for that a
/// rule which ran on the row reads. Null on purpose (W133): one area adding a field to another's
/// entity breaks no rule. But a rule on it passes or fails on null alone, so the answer says so.
fn missing_column_notes(ont: &Ontology, data: &DataLayer, inputs: &[ResolvedInput], raw: &IndexMap<String, Json>, results: &[RuleResult]) -> Vec<String> {
    // the fields each rule reads, bare (`fraud_hold`) or off a name (`order.fraud_hold`)
    let mut reads: HashMap<&str, Vec<(Option<String>, String)>> = HashMap::new();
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
            let fields = reads.entry(r.id.as_str()).or_insert_with(|| rule_reads(ont, &r.id));
            for (file, m, on) in &gaps {
                if !reads_from(fields, ri, inputs, |f| f == m.field) {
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
    let mut reads: HashMap<&str, Vec<(Option<String>, String)>> = HashMap::new();
    let mut out = Vec::new();
    for ri in inputs.iter().filter(|ri| !ri.absent.is_empty()) {
        let mut by_field: IndexMap<String, Vec<String>> = IndexMap::new();
        for r in results.iter().filter(|r| r.bound_to.contains(&ri.name)) {
            let fields = reads.entry(r.id.as_str()).or_insert_with(|| rule_reads(ont, &r.id));
            for f in &ri.absent {
                if reads_from(fields, ri, inputs, |x| x.eq_ignore_ascii_case(f)) {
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

/// Can this action be taken with these inputs? (`check_action_full` with no `kinds`, metrics or
/// caller.)
#[cfg(test)]
pub fn check_action(ont: &Ontology, data: &DataLayer, action_name: &str, raw: &IndexMap<String, Json>) -> Result<CheckReport> {
    check_action_full(ont, data, action_name, raw, &IndexMap::new(), &IndexMap::new(), &crate::approvals::Asker::default())
}

/// Works out one `when` of an action's `approvals:` or `does:` against the inputs the check
/// resolved (format 5, spec A3). A field a row leaves out is not read as null here, as a rule reads
/// it: that could pick a later entry, and a lesser approver. Each row is read without the fields it
/// left out, so reading one is an error: `Err` with the fields to fetch (an input not given, a field
/// left out of an inline row, no such column, no row found), or with nothing when it can't be
/// evaluated for another reason. A `when` whose answer doesn't need the missing field (`false &&
/// …`, `has(x.f) && …`) is worked out.
fn when_holds(inputs: &[ResolvedInput], when: &str) -> Result<bool, Vec<String>> {
    let p = compile(when).map_err(|_| Vec::new())?;
    let vars: IndexMap<String, Json> = inputs
        .iter()
        .map(|i| {
            let v = match &i.value {
                Some(v) => v.clone(),
                None if !i.resolved => Json::Object(Default::default()),
                None => Json::Object(i.record.iter().filter(|(k, _)| !i.absent.iter().any(|a| a.eq_ignore_ascii_case(k))).map(|(k, v)| (k.clone(), v.clone())).collect()),
            };
            (i.name.clone(), v)
        })
        .collect();
    eval_expr(p.expression(), &vars).map_err(|_| {
        let mut missing: Vec<String> = variables_of(&p).into_iter().filter(|v| !vars.contains_key(v)).collect();
        for (n, f) in field_reads(&p) {
            if let Some(Json::Object(o)) = vars.get(&n) {
                if !o.contains_key(&f) {
                    missing.push(format!("{}.{}", n, f));
                }
            }
        }
        missing
    })
}

/// The first sentence of `patch_op_named`'s answer, the whole of it to a customer key (which sends no change).
pub const OP_NOT_ACTION: &str = "is a change to the space, not one of its actions: a check (`validate`, `lorefile check`) runs an action the business does.";

/// What a check says when the action it is asked about is one of `propose_patch`'s ops (`split_space`, `move`,
/// `add_type`…) and no action of the space's: a change to send, never an action to check (0.4.31). An AI that
/// checked a split this way was told "unknown action `split_space`", read it as "this can't be done", and sent nothing.
/// The words come from the op list alone, so they tell nothing of a private action.
pub fn patch_op_named(name: &str) -> Option<String> {
    let op = name.trim();
    crate::patch::OPS.contains(&op).then(|| {
        let when = match op {
            "move" | "split_space" => "checks it when it is sent and keeps it for a person to accept",
            "merge_space" | "promote" => "keeps it for a person to accept",
            _ => "checks it",
        };
        let cli = match op {
            "move" => "; on the command line, `lorefile space move`",
            "split_space" => "; on the command line, `lorefile space split`",
            "merge_space" => "; on the command line, `lorefile space merge`",
            _ => "",
        };
        format!("`{}` {} An AI sends it with propose_patch, which {}{}.", op, OP_NOT_ACTION, when, cli)
    })
}

/// What a check says for an action that isn't there, from this view's own actions (#36): a caller
/// who may not see private definitions asks the public view, so a private action is neither listed
/// nor told apart from a made-up one.
pub fn unknown_action(ont: &Ontology, name: &str) -> String {
    if let Some(said) = patch_op_named(name) {
        return said;
    }
    if ont.actions.is_empty() {
        return format!("unknown action `{}`. There are no actions here", name);
    }
    format!("unknown action `{}`. Known actions: {}", name, ont.actions.keys().cloned().collect::<Vec<_>>().join(", "))
}

/// A check for a caller who may not see private definitions reads `kinds` against the public view
/// (#36): an entity the view hasn't, private or made up, is no entity here, in the words the check
/// itself uses, so a guess is never told apart. `None` when each entity `kinds` names for one of
/// the action's inputs is shown, or when the view hasn't the action.
pub fn kinds_not_shown(public: &Ontology, action: &str, kinds: &IndexMap<String, String>) -> Option<String> {
    let a = public.action(action.trim())?;
    for (input, written) in &a.inputs {
        if InputSpec::parse(written).value.is_some() {
            continue;
        }
        if let Some(k) = kinds.get(input).filter(|k| public.type_(k).is_none()) {
            return Some(format!("`kinds.{}` names {}, which is no entity here", input, k));
        }
    }
    None
}

/// The main entry point: can this action be taken with these inputs? `kinds`: input name → the
/// kind of entity it is (a kind of the type the action takes, or which of several it takes);
/// `metrics`: the values of metrics the agent read, what `metric("name")` in a rule reads; `who`:
/// who is asking (format 5): an action limited by `may_be_called_by` wants it.
pub fn check_action_full(ont: &Ontology, data: &DataLayer, action_name: &str, raw: &IndexMap<String, Json>, kinds: &IndexMap<String, String>, metrics: &IndexMap<String, Json>, who: &crate::approvals::Asker) -> Result<CheckReport> {
    let metric_values = metric_values_read(metrics.clone());
    set_metric_values(metric_values.clone());
    set_space(&ont.root);
    app_check_begins();
    let action = ont.action(action_name).ok_or_else(|| anyhow!("{}", unknown_action(ont, action_name)))?;
    let mut notes = Vec::new();
    // a retired action still checks, with the same verdict; the note says what replaced it (format 5, D6)
    if let Some(r) = action.retired.as_ref() {
        notes.push(crate::retired::check_note(r));
    }
    let mut read = Vec::new();
    // `today()` reads the space's own time zone (format 4)
    set_zone(ont.manifest.time_zone.as_deref().and_then(|z| z.trim().parse::<chrono_tz::Tz>().ok()));
    let mut inputs = resolve_inputs(ont, data, action, raw, kinds, &mut notes, &mut read)?;
    let plan = ont.check_plan(action);
    let mut results = evaluate_all(ont, data, action, &plan, &inputs, &mut notes);
    // a waiver lets one row through one rule: on the action, or on the row's entity (format 4)
    apply_waivers(ont, action, &inputs, &mut results, &mut notes);
    // a metric's value the caller passed, read by a rule (format 4): said, so nobody takes it for
    // a number Lorefile read. Lorefile never computes a metric
    let mut metrics_read: Vec<(String, String)> = Vec::new();
    if !metric_values.is_empty() {
        let mut seen: Vec<&str> = Vec::new();
        for r in &results {
            if seen.contains(&r.id.as_str()) {
                continue;
            }
            seen.push(r.id.as_str());
            let Some(c) = ont.constraint(&r.id) else { continue };
            let Ok(p) = compile(&c.rule) else { continue };
            for (_, name) in literal_calls(&p, &["metric"]) {
                let Some(v) = metric_values.get(&name) else { continue };
                let shown = match v {
                    Json::String(s) => format!("{:?}", s),
                    other => other.to_string(),
                };
                let note = format!("{} read `{}` = {} as you passed it; Lorefile did not compute it", r.id, name, shown);
                if !notes.contains(&note) {
                    notes.push(note);
                }
                if !metrics_read.iter().any(|(n, _)| *n == name) {
                    metrics_read.push((name, shown));
                }
            }
        }
    }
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
        // the action itself, graded in format 5 (D5)
        let st = ont.grade_of(TK::Action, &action.name);
        match (&st.grade, &st.record) {
            (Some(Grade::Proposed), Some(rec)) if crate::trust::imported_by_person(rec) => unverified.push(format!("action {}: imported by {} ({}), not yet reviewed", action.name, crate::trust::who_said(&rec.by), crate::trust::short_date(&rec.at))),
            (Some(Grade::Proposed), Some(rec)) => unverified.push(format!("action {}: an agent proposed it ({}) and no person has accepted it", action.name, crate::trust::short_date(&rec.at))),
            (None, Some(rec)) if st.changed => unverified.push(format!("action {}: changed since it was {} ({}, {}); no person has reviewed the new version", action.name, rec.grade.word(), crate::trust::who_said(&rec.by), crate::trust::short_date(&rec.at))),
            _ => {}
        }
    }
    // a metric value the caller passed is relied on as given: no person here read it
    for (name, shown) in &metrics_read {
        unverified.push(format!("metric {} = {}: passed with the check as the caller read it, not computed by Lorefile", name, shown));
    }
    // a key no row matched: rules that needed its fields could not run, so the
    // answer is "unknown", never "blocked" (an agent would repeat a wrong reason)
    let missing: Vec<&ResolvedInput> = inputs.iter().filter(|i| !i.resolved).collect();
    let unknown = !missing.is_empty() && results.iter().any(|r| r.error.is_some() && r.bound_to.iter().any(|b| missing.iter().any(|m| &m.name == b)));
    let verdict = if unknown { "unknown" } else { verdict_of(&results) };
    // who approves, and who may ask (format 5, part A): a caller that may not ask stops it as a
    // blocking rule does; a limited action asked by nobody, or an approver that can't be worked
    // out, leaves it unknown. A function's own list counts once the space is format 5 on disk
    let gate = crate::approvals::gate(&ont.functions, action, who, ont.older_format.is_none(), |w| when_holds(&inputs, w));
    if let Some(n) = &gate.caller.note {
        notes.push(n.clone());
    }
    let rules_verdict = verdict;
    let verdict = match (rules_verdict, gate.fails(), gate.unknowns(&action.name).is_empty()) {
        ("fail", _, _) | (_, Some(_), _) => "fail",
        ("unknown", _, _) | (_, None, false) => "unknown",
        (v, None, true) => v,
    };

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
                    let label = shown_label(ont, &cand, t, &ck);
                    suggestions.push(Suggestion { input: input.clone(), replace_with: ck, label });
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
    let tail = |label: &str, ids: &Vec<String>| if ids.is_empty() { String::new() } else { format!("; {}: {}", crate::review::plural(ids.len(), label), ids.join(", ")) };
    let summary = match rules_verdict {
        "unknown" => {
            let mut parts: Vec<String> = missing.iter().map(|m| format!("`{}` = {} was not found in {} data", m.name, m.key, m.type_name)).collect();
            // what fixes it: data the agent can fetch, or the app's functions, which no data replaces
            let (mut data, mut not_given, mut app_failed) = (!missing.is_empty(), Vec::<String>::new(), false);
            for r in results.iter().filter(|r| !r.passed && r.error.is_some() && r.severity != Severity::Info) {
                let error = r.error.clone().unwrap_or_default();
                match app_failure(&error) {
                    Some(AppFailure::NotGiven(name)) => {
                        parts.push(format!("{} could not be evaluated, as it reads app(\"{}\"), which this copy of Lorefile wasn't given", r.id, name));
                        if !not_given.contains(&name) {
                            not_given.push(name);
                        }
                    }
                    Some(AppFailure::Failed) => {
                        app_failed = true;
                        parts.push(format!("{} could not be evaluated ({})", r.id, error));
                    }
                    None => {
                        data = true;
                        parts.push(format!("{} could not be evaluated ({})", r.id, error));
                    }
                }
            }
            format!("{} could not be checked: {}. {}", action.name, parts.join("; "), what_fixes_it(data || parts.is_empty(), not_given.len(), app_failed).join(" "))
        }
        "pass" if infos.is_empty() => format!("{} may proceed: all {} rules hold.", action.name, results.len()),
        "pass" => format!("{} may proceed{}.", action.name, tail("note", &infos)),
        "warn" => format!("{} may proceed with warnings: {}{}.", action.name, warns.join(", "), tail("note", &infos)),
        _ => format!("{} is blocked by {}{}{}.", action.name, blocks.join(", "), tail("warning", &warns), tail("note", &infos)),
    };
    // the gate's own reasons, after the rules' (or in their place when the rules let it through)
    let summary = match (rules_verdict, gate.fails()) {
        ("fail", Some(why)) => format!("{} {}.", summary, why.trim_end_matches('.')),
        ("unknown", Some(why)) => format!("{} is blocked: {}. {}", action.name, why.trim_end_matches('.'), summary),
        (_, Some(why)) => format!("{} is blocked: {}{}{}.", action.name, why.trim_end_matches('.'), tail("warning", &warns), tail("note", &infos)),
        ("fail", None) => summary,
        ("unknown", None) => [summary].into_iter().chain(gate.unknowns(&action.name)).collect::<Vec<_>>().join(" "),
        (_, None) if verdict == "unknown" => gate.unknowns(&action.name).join(" "),
        (_, None) => summary,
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

    // the rows as the answer shows them: a personal or restricted value masked (format 4), as
    // `instances` and the page show it. Every rule above read the values themselves
    for ri in inputs.iter_mut() {
        let mut rows = vec![std::mem::take(&mut ri.record)];
        for ty in std::iter::once(&ri.type_name).chain(ri.checked_as.iter()) {
            crate::data::mask_rows(ont, ty, &mut rows);
        }
        ri.record = rows.pop().unwrap_or_default();
    }

    // the previews whose keys this check read: on the action, an input's entity, or a rule it ran
    let mut previews: Vec<String> = Vec::new();
    if !ont.preview_uses.is_empty() {
        let owner_of = |o: &str| o.split('.').next().unwrap_or(o).to_string();
        let read: Vec<String> = std::iter::once(action.name.clone()).chain(inputs.iter().map(|i| i.type_name.clone())).chain(results.iter().map(|r| r.id.clone())).collect();
        for u in ont.preview_uses.iter().filter(|u| read.contains(&owner_of(&u.owner))) {
            if let Some(n) = ont.previews_on.iter().find(|n| n.name == u.preview) {
                let w = n.to_string();
                if !previews.contains(&w) {
                    previews.push(w);
                }
            }
        }
    }
    // a review date past (preview `review-by@1`, #77): a note for each definition the check read
    // that is past it; the verdict, the summary and the results stay as they are (rule 2)
    {
        let entities: Vec<String> = inputs.iter().flat_map(|i| std::iter::once(i.type_name.clone()).chain(i.checked_as.iter().cloned())).collect();
        let rules: Vec<String> = results.iter().map(|r| r.id.clone()).collect();
        notes.extend(crate::review_dates::check_notes(ont, &action.name, &entities, &rules));
    }
    Ok(CheckReport {
        action: action.name.clone(),
        verdict: verdict.to_string(),
        summary,
        inputs,
        results,
        requires_approval_from: gate.pick.requires_approval_from(),
        approval: gate.pick.answer(),
        caller: gate.caller.caller.clone(),
        side_effects: action.side_effects.clone(),
        suggestions,
        notes,
        unverified,
        skipped,
        previews,
    })
}

#[cfg(test)]
mod tests {
    fn app_fns(name: &str, f: impl Fn(&[Json]) -> Result<Json, String> + Send + Sync + 'static) -> AppFunctions {
        let mut all = IndexMap::new();
        all.insert(name.to_string(), Arc::new(f) as AppFunction);
        Arc::new(all)
    }

    /// The review's probe: five calls of a function that hangs took 10 s and left five threads behind.
    /// The first call that fails makes the rule unknown, and the other four are not made.
    #[test]
    fn after_one_app_call_fails_the_rule_makes_no_more() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let fns = app_fns("slow", move |_| {
            n.fetch_add(1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(2500));
            Ok(json!(1))
        });
        let p = compile(r#"[1, 2, 3, 4, 5].all(x, app("slow", x) > 0)"#).unwrap();
        let began = std::time::Instant::now();
        let out = with_app_functions(Some(&fns), || eval(&p, &IndexMap::new()));
        assert!(matches!(&out, Err(e) if e.contains("took longer than 2 s")), "{:?}", out);
        assert!(began.elapsed() < std::time::Duration::from_millis(2400), "{:?}", began.elapsed());
        assert_eq!(calls.load(SeqCst), 1);
    }

    /// The calls of one request share `APP_FUNCTIONS_BUDGET`: four slow ones fit, the fifth has what is
    /// left, and after it nothing more is called in that request. The next request has its own.
    #[test]
    fn the_app_calls_of_one_request_share_a_budget() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let fns = app_fns("steady", move |_| {
            n.fetch_add(1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(1200));
            Ok(json!(1))
        });
        let (many, one) = (compile(r#"[1, 2, 3, 4, 5, 6].all(x, app("steady", x) > 0)"#).unwrap(), compile(r#"app("steady", 1) > 0"#).unwrap());
        with_app_functions(Some(&fns), || {
            let began = std::time::Instant::now();
            let out = eval(&many, &IndexMap::new());
            assert!(matches!(&out, Err(e) if e.contains("had 5 s in all for this request and used them")), "{:?}", out);
            assert!(began.elapsed() < std::time::Duration::from_millis(5800), "{:?}", began.elapsed());
            assert_eq!(calls.load(SeqCst), 5);
            // the next check of the same request
            app_check_begins();
            let out = eval(&one, &IndexMap::new());
            assert!(matches!(&out, Err(e) if e.contains("used them, so `steady` was not called")), "{:?}", out);
            assert_eq!(calls.load(SeqCst), 5);
        });
        assert_eq!(with_app_functions(Some(&fns), || eval(&one, &IndexMap::new())), Ok(true));
    }

    /// One failed call stops the check's other `app(…)` calls, in every guardrail after it, until the next
    /// check (engineer review): a function that hangs is waited for once a check.
    #[test]
    fn after_one_app_call_fails_the_check_makes_no_more() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let fns = app_fns("slow", move |_| {
            n.fetch_add(1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(2500));
            Ok(json!(1))
        });
        let (first, second) = (compile(r#"app("slow", 1) > 0"#).unwrap(), compile(r#"app("slow", 2) > 0"#).unwrap());
        with_app_functions(Some(&fns), || {
            app_check_begins();
            assert!(eval(&first, &IndexMap::new()).is_err());
            let began = std::time::Instant::now();
            let out = eval(&second, &IndexMap::new());
            assert!(matches!(&out, Err(e) if e.contains("not called again in this check after `slow` failed")), "{:?}", out);
            assert!(began.elapsed() < std::time::Duration::from_millis(500), "{:?}", began.elapsed());
            assert_eq!(calls.load(SeqCst), 1);
            assert!(matches!(app_failure(out.as_ref().unwrap_err()), Some(AppFailure::Failed)));
            // the next check calls it again
            app_check_begins();
            assert!(eval(&second, &IndexMap::new()).is_err());
            assert_eq!(calls.load(SeqCst), 2);
        });
    }

    /// A folder with no space beside it is found by the name it was added by and by its real path; it is
    /// on the list until forgotten as many times as it was added, and a folder never added is left alone.
    #[test]
    fn a_folder_is_alone_until_forgotten_as_often_as_it_was_added() {
        let at = std::env::temp_dir().join(format!("lorefile-alone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("acme")).unwrap();
        let (acme, never) = (at.join("acme"), at.join("never"));
        assert!(!is_alone(&acme));
        alone(&acme);
        alone(&acme);
        assert!(is_alone(&acme) && !is_alone(&never));
        assert!(is_alone(&std::fs::canonicalize(&acme).unwrap()), "by its real path");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&acme, at.join("link")).unwrap();
            assert!(is_alone(&at.join("link")), "by another name for it");
        }
        forget_alone(&never);
        forget_alone(&acme);
        assert!(is_alone(&acme), "added twice, forgotten once");
        forget_alone(&acme);
        assert!(!is_alone(&acme) && !is_alone(&std::fs::canonicalize(&acme).unwrap()));
        forget_alone(&acme);
        assert!(!is_alone(&acme));
        let _ = std::fs::remove_dir_all(&at);
    }

    /// A function that never comes back ties up `APP_GIVEN_UP_MOST` threads at most: after that it is not
    /// called, and the rule is unknown at once. When its calls come back it is called again.
    #[test]
    fn a_function_that_hangs_ties_up_few_threads() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::{Condvar, Mutex};
        let open = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let (o, n) = (open.clone(), calls.clone());
        let f: AppFunction = Arc::new(move |_: &[Json]| {
            n.fetch_add(1, SeqCst);
            let mut done = o.0.lock().unwrap();
            while !*done {
                done = o.1.wait(done).unwrap();
            }
            Ok(json!(1))
        });
        let short = std::time::Duration::from_millis(50);
        for _ in 0..APP_GIVEN_UP_MOST {
            let e = call_app("hangs", f.clone(), vec![], short).unwrap_err();
            assert!(e.contains("took longer"), "{}", e);
        }
        let e = call_app("hangs", f.clone(), vec![], short).unwrap_err();
        assert!(e.contains(&format!("has {} calls that never came back", APP_GIVEN_UP_MOST)), "{}", e);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while calls.load(SeqCst) < APP_GIVEN_UP_MOST && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(calls.load(SeqCst), APP_GIVEN_UP_MOST, "the refused one was called");
        // they come back, and it is called again
        *open.0.lock().unwrap() = true;
        open.1.notify_all();
        let key = Arc::as_ptr(&f) as *const u8 as usize;
        while given_up(key, 0) > 0 && std::time::Instant::now() < until + std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(call_app("hangs", f.clone(), vec![], std::time::Duration::from_secs(2)), Ok(json!(1)));
    }

    #[test]
    fn shorthands_are_written_out_as_plain_cel() {
        assert_eq!(sugar(r#"count(rows(e, "D.for_e"), d, d.ok) == 0"#), r#"(rows(e, "D.for_e")).filter(d, d.ok).size() == 0"#);
        assert_eq!(sugar(r#"exists(xs, x, x.a == "count(1, 2, 3)")"#), r#"(xs).exists(x, x.a == "count(1, 2, 3)")"#);
        assert_eq!(sugar("all(xs, x, count(x.ys, y, y > 1) > 0)"), "(xs).all(x, (x.ys).filter(y, y > 1).size() > 0)");
        assert_eq!(sugar(r#"d < duration("7d") && e > duration('1.5d')"#), r#"d < duration("168h") && e > duration('36h')"#);
        // a member call and a name that ends in the word are left alone
        assert_eq!(sugar("xs.all(x, x > 0) && recount(a, b, c)"), "xs.all(x, x > 0) && recount(a, b, c)");
        let p = compile(r#"count([1, 2, 3], n, n > 1) == 2 && exists([1], n, n == 1) && all([2, 4], n, n % 2 == 0)"#).unwrap();
        assert_eq!(eval(&p, &IndexMap::new()), Ok(true));
    }

    use super::*;

    #[test]
    fn a_column_pattern_that_picks_a_field_reads_it() {
        // COLUMNS('regex'): matched anywhere in the name, whatever the case
        for sql in ["select columns('am.*') from P", "select COLUMNS ( \"AM.*\" ) from P", "select columns('x|amount') from P", "select columns('ou') from P", "select columns('it''s|amount') from P"] {
            assert!(wildcard_covers(sql, "amount"), "{}", sql);
        }
        // a lambda or another expression could pick any column, and so could a pattern that doesn't compile
        for sql in ["select columns(c -> c like 'am%') from P", "select columns(lambda c: c like 'am%') from P", "select columns(cols) from P", "select columns('(') from P"] {
            assert!(wildcard_covers(sql, "amount"), "{}", sql);
        }
        // * LIKE, ILIKE, GLOB and SIMILAR TO, and NOT before any of them
        for sql in ["select * like 'am%' from P", "select * ILIKE 'AM%' from P", "select * glob 'a*t' from P", "select * glob '[a-c]mount' from P", "select * similar to 'am.*' from P", "select * not like 'id%' from P", "select * not like 'am%' from P"] {
            assert!(wildcard_covers(sql, "amount"), "{}", sql);
        }
        // patterns that pick other columns, a list of names, `*` and COLUMNS(*), and words that only look like one
        for sql in ["select columns('^co') from P", "select columns(['cost']) from P", "select * from P", "select columns(*) from P", "select count(*) from P", "select mycolumns('am.*') from P", "select * like 'co%' from P", "select * glob 'c*' from P", "select * similar to 'mount' from P", "select * likely from P"] {
            assert!(!wildcard_covers(sql, "amount"), "{}", sql);
        }
    }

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
        let rec = |v: &Json| crate::schema::TrustRecord { accepted_by: None, accepted_at: None, grade: crate::schema::Grade::Proposed, by: "agent via MCP".into(), at: "2026-11-24".into(), of: fingerprint(v), against: None, note: None };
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
            ("ontology.yaml", "name: kinds\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: d\n"),
            ("data/sales.csv", "sale_id,kind,amount,Promo_Active,promo_pct,promo_note\nS1,promo,10,true,12,spring\nS2,promo,10,false,4,\nS3,plain,10,,,\n"),
            ("types/sale.yaml", "entity: Sale\ndescription: s\nproperties: { sale_id: { type: string, key: true }, kind: string, amount: number }\nsource: { connection: files, table: sales, key: sale_id }\n"),
            ("types/promo_sale.yaml", "entity: PromoSale\ndescription: p\nextends: Sale\nwhere: { kind: promo }\nproperties: { promo_active: boolean, promo_pct: integer, promo_note: string }\n"),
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
        let rec = |v: &Json| crate::schema::TrustRecord { accepted_by: None, accepted_at: None, grade: crate::schema::Grade::Proposed, by: "Priya via CLI".into(), at: "2026-11-24".into(), of: fingerprint(v), against: None, note: None };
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

    /// Neither name was taken (spec D2: check first): not CEL's (its standard library and macros
    /// declare neither, so registering is accepted, not refused as a clash), not a word CEL keeps,
    /// not a shorthand. They are Lorefile's own and known (no W104), and format 5's: a rule that
    /// calls one does not mark its space format 4.
    #[test]
    fn filled_and_round_are_free_names_and_format_5s_own() {
        for f in FORMAT_5_FUNCTIONS {
            assert!(!RESERVED.contains(&f) && !SHORTHANDS.contains(&f), "{}", f);
            assert!(KNOWN_FUNCTIONS.contains(&f) && OWN_FUNCTIONS.contains(&f), "{}", f);
        }
        let mut ctx = Context::default();
        assert!(ctx.add_function("filled", fn_filled).is_ok());
        assert!(ctx.add_function("round", fn_round).is_ok());
        let both = "filled(a) && round(b, 2) == 1.0";
        assert!(unknown_functions(&compile(both).unwrap()).is_empty());
        assert!(rule_format_4(both, None).is_empty(), "{:?}", rule_format_4(both, None));
        assert_eq!(rule_format_4("filled(a) && today() > b", None).functions, vec!["today"]);
    }

    /// `filled(x)`: null, blank text, an empty list and an empty map are not filled. Decided: text of
    /// only spaces is blank (as a blank cell, and as `overlaps()` reads a blank end); a zero and
    /// `false` are filled, since a person gave them. `==` and `!=` with null are as they were.
    #[test]
    fn filled_is_false_for_null_blank_text_and_empty_lists_and_true_for_a_zero() {
        let f = |v: Json| holds("filled(x)", json!({ "x": v }));
        assert_eq!(f(Json::Null), Ok(false));
        assert_eq!(f(json!("")), Ok(false));
        assert_eq!(f(json!("  \t")), Ok(false), "only spaces is blank");
        assert_eq!(f(json!([])), Ok(false));
        assert_eq!(f(json!({})), Ok(false), "an empty map holds nothing either");
        assert_eq!(f(json!(0)), Ok(true), "a zero is a value");
        assert_eq!(f(json!(0.0)), Ok(true));
        assert_eq!(f(json!(false)), Ok(true), "false is a value");
        assert_eq!(f(json!("1Z999")), Ok(true));
        assert_eq!(f(json!(" x ")), Ok(true));
        assert_eq!(f(json!([""])), Ok(true), "a list with an item in it");
        assert_eq!(f(json!({ "a": 1 })), Ok(true));
        let null_row = json!({ "order": { "tracking_code": null } });
        assert_eq!(holds("filled(order.tracking_code)", null_row.clone()), Ok(false));
        assert_eq!(holds(r#"order.tracking_code != """#, null_row.clone()), Ok(true), "null != \"\" still holds");
        assert_eq!(holds("order.tracking_code == null", null_row), Ok(true));
        assert_eq!(holds("filled(a, b)", json!({ "a": 1, "b": 2 })), Err("filled() takes one value: filled(order.tracking_code)".to_string()));
    }

    /// A declared field the row leaves out reads as null, so `filled()` is false where `!= ""`
    /// holds: D2's before and after, through a check.
    #[test]
    fn filled_is_false_for_a_field_the_row_leaves_out() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-filled-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in [
            ("ontology.yaml", "name: filled\nversion: 0.1.0\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: o\nproperties: { order_id: { type: string, key: true }, status: string, tracking_code: string }\n"),
            ("actions/ship.yaml", "action: ship\ndescription: Ship an order.\ninputs: { order: Order }\n"),
            (
                "constraints/ship.yaml",
                "constraints:\n  - { id: OR-019, name: before, applies_to: Order, rule: 'order.tracking_code != \"\"', severity: block, rationale: r }\n  - { id: OR-020, name: after, applies_to: Order, rule: 'filled(order.tracking_code)', severity: block, rationale: r }\n",
            ),
        ] {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let (ont, _) = crate::load_ontology(&dir).unwrap();
        let data = DataLayer::new(&ont);
        let passed = |row: Json| -> Vec<(String, bool)> {
            let rep = check_action(&ont, &data, "ship", &[("order".to_string(), row)].into_iter().collect()).unwrap();
            assert!(rep.results.iter().all(|r| r.error.is_none()), "{:?}", rep.results);
            let mut out: Vec<(String, bool)> = rep.results.iter().map(|r| (r.id.clone(), r.passed)).collect();
            out.sort();
            out
        };
        let pair = |before: bool, after: bool| vec![("OR-019".to_string(), before), ("OR-020".to_string(), after)];
        assert_eq!(passed(json!({ "order_id": "O-1", "status": "packed" })), pair(true, false), "left out: `!= \"\"` lets it through, filled() does not");
        assert_eq!(passed(json!({ "order_id": "O-2", "status": "packed", "tracking_code": "" })), pair(false, false));
        assert_eq!(passed(json!({ "order_id": "O-3", "status": "packed", "tracking_code": "1Z999" })), pair(true, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Half away from zero at .5, on both sides of zero (half to even would give 2 for 2.5).
    #[test]
    fn round_goes_half_away_from_zero_to_0_to_6_places() {
        let r = |rule: &str| holds(rule, json!({}));
        assert_eq!(r("round(2.5, 0) == 3.0 && round(-2.5, 0) == -3.0"), Ok(true));
        assert_eq!(r("round(0.5, 0) == 1.0 && round(-0.5, 0) == -1.0 && round(1.5, 0) == 2.0"), Ok(true));
        assert_eq!(r("round(2.4, 0) == 2.0 && round(-2.4, 0) == -2.0 && round(0.4, 0) == 0.0"), Ok(true));
        // a whole number comes back as it is; a decimal compares with a whole number
        assert_eq!(r("round(7, 2) == 7 && round(2.5, 0) == 3"), Ok(true));
        // places 0 and 6
        assert_eq!(r("round(1234.5678, 0) == 1235.0 && round(1234.5678, 6) == 1234.5678"), Ok(true));
        assert_eq!(r("round(0.1234565, 6) == 0.123457 && round(-0.0000005, 6) == -0.000001 && round(0.0000004, 6) == 0.0"), Ok(true));
        assert_eq!(round_half_away(9007199254740992.0, 0), 9007199254740992.0, "digits left of the point are never touched");
        assert_eq!(round_half_away(1e300, 2), 1e300);
    }

    /// Money at 2 places, as people mean the numbers. Decided: `0.125`, `1.005` and `2.675` all round
    /// up to 0.13, 1.01 and 2.68, though `1.005` and `2.675` are stored a little below the half
    /// (rounding the stored binary exactly gives 1.00 and 2.67, and scaling `1.005` by 100 first
    /// gives 100.49999999999999). The number is read as the shortest decimal that is the same double,
    /// and a fraction past 15 significant digits as arithmetic's noise: `2.05 * 30 / 100` is
    /// `0.6149999999999999` in binary and rounds as 0.615, which a person checking by hand gets.
    #[test]
    fn round_on_money_compares_as_people_mean_the_numbers() {
        assert_eq!((1.005f64 * 100.0).round() / 100.0, 1.0, "what scaling the binary gives, which round() does not do");
        let r = |rule: &str| holds(rule, json!({}));
        assert_eq!(r("round(0.125, 2) == 0.13 && round(1.005, 2) == 1.01 && round(2.675, 2) == 2.68"), Ok(true));
        assert_eq!(r("round(-0.125, 2) == -0.13 && round(-1.005, 2) == -1.01 && round(-2.675, 2) == -2.68"), Ok(true));
        // the spec's spelling, after arithmetic
        let share = |amount: f64, pct: Json, share: f64| holds("round(amount * pct / 100, 2) == share", json!({ "amount": amount, "pct": pct, "share": share }));
        assert_eq!(share(2.05, json!(30), 0.62), Ok(true));
        assert_eq!(share(16.65, json!(30), 5.0), Ok(true), "4.994999999999999 reads as 4.995, which carries to 5.00");
        assert_eq!(share(19.99, json!(12.5), 2.5), Ok(true));
        assert_eq!(holds("amount * pct / 100 == share", json!({ "amount": 2.05, "pct": 30, "share": 0.615 })), Ok(false), "without round() the binary does not compare");
        assert_eq!(r("round(0.1 + 0.2, 2) == 0.3 && 0.1 + 0.2 != 0.3"), Ok(true));
        // a number a person wrote below the half stays below
        assert_eq!(r("round(2.67499, 2) == 2.67 && round(1.00499999999999, 2) == 1.0"), Ok(true));
    }

    /// `places` outside 0 to 6, or not a whole number, is an evaluation error in words; so is a
    /// value that is no number, said without repeating it (it may be masked).
    #[test]
    fn round_refuses_places_outside_0_to_6_in_words() {
        let err = |rule: &str, x: Json| holds(rule, json!({ "x": x })).unwrap_err();
        assert_eq!(err("round(x, 7) == 1.5", json!(1.5)), "round() rounds to 0 to 6 places, not 7");
        assert_eq!(err("round(x, -1) == 1.5", json!(1.5)), "round() rounds to 0 to 6 places, not -1");
        assert_eq!(err("round(x, 2.5) == 1.5", json!(1.5)), "round() takes places as a whole number from 0 to 6, not 2.5");
        assert_eq!(err(r#"round(x, "2") == 1.5"#, json!(1.5)), "round() takes places as a whole number from 0 to 6, not text");
        assert_eq!(err("round(x, 2) == 1.0", Json::Null), "round() needs a number, not null");
        assert_eq!(err("round(x, 2) == 1.0", json!("secret")), "round() needs a number, not text");
        assert_eq!(err("round(x) == 1.0", json!(1.5)), "round() takes a number and how many places to keep: round(amount * pct / 100, 2)");
        assert_eq!(holds("round(x, 2.0) == 1.5", json!({ "x": 1.5 })), Ok(true), "a decimal that is a whole number counts");
    }

    /// W164: a field compared with `""` where a missing value passes, in the spec's words; the
    /// comparison either way round, in single quotes, under `implies` and `!`.
    #[test]
    fn w164_is_found_where_a_missing_value_passes_a_comparison_with_empty_text() {
        let found = |rule: &str| empty_text_compares("OR-020", rule, |_| false);
        let words = |path: &str, write: &str| (path.to_string(), format!("OR-020 compares {} with \"\". A missing value passes that. Write {}.", path, write));
        assert_eq!(found(r#"order.tracking_code != """#), vec![("order.tracking_code".to_string(), "OR-020 compares order.tracking_code with \"\". A missing value passes that. Write filled(order.tracking_code).".to_string())]);
        assert_eq!(found(r#""" != order.tracking_code"#), vec![words("order.tracking_code", "filled(order.tracking_code)")]);
        assert_eq!(found("tracking_code != ''"), vec![words("tracking_code", "filled(tracking_code)")]);
        assert_eq!(found(r#"status == "shipped" implies tracking_code != """#), vec![words("tracking_code", "filled(tracking_code)")]);
        // `x == ""` lets a missing value through where it is negated: an `implies` before the arrow, a `!`
        assert_eq!(found(r#"tracking_code == "" implies status != "shipped""#), vec![words("tracking_code", "!filled(tracking_code)")]);
        assert_eq!(found(r#"!(self.tracking_code == "")"#), vec![words("self.tracking_code", "!filled(self.tracking_code)")]);
        // inside a list's rule: `all` keeps the sense, `count` (a filter) can go either way
        assert_eq!(found(r#"items.all(i, i.note != "")"#), vec![words("i.note", "filled(i.note)")]);
        assert_eq!(found(r#"count(items, i, i.note == "") == 0"#), vec![words("i.note", "!filled(i.note)")]);
        // one line per field, in the order written
        assert_eq!(found(r#"carrier != "" && tracking_code != "" && carrier != """#), vec![words("carrier", "filled(carrier)"), words("tracking_code", "filled(tracking_code)")]);
    }

    /// W164 is not found where a missing value can't pass: a required field, a field the rule also
    /// compares with null or passes to `filled()`, a comparison a missing value fails, a list's item,
    /// text inside quotes, or a rule that does not parse.
    #[test]
    fn w164_is_not_found_on_a_required_field_or_inside_a_string() {
        let required = |p: &str| p == "order.tracking_code";
        assert!(empty_text_compares("OR-020", r#"order.tracking_code != """#, required).is_empty());
        assert_eq!(empty_text_compares("OR-020", r#"order.tracking_code != "" && order.carrier != """#, required).into_iter().map(|(p, _)| p).collect::<Vec<_>>(), vec!["order.carrier"]);
        let found = |rule: &str| empty_text_compares("OR-020", rule, |_| false);
        for rule in [
            r#"note == "tracking_code != \"\"""#,
            r#"note != 'x == ""'"#,
            r#"tracking_code != "n/a""#,
            r#"tracking_code != "" && tracking_code != null"#,
            r#"filled(tracking_code) && tracking_code != """#,
            r#"status == "draft" implies submitted_at == """#,
            r#"!(tracking_code != "")"#,
            r#"tags.all(t, t != "")"#,
            r#"tracking_code != "" &&"#,
        ] {
            assert!(found(rule).is_empty(), "{}: {:?}", rule, found(rule));
        }
    }
}
