//! What format 4 (Lorefile 0.3.4) added, found in a file's YAML text: a save that brings in the
//! first of them writes `format: 4` into `ontology.yaml` in the same commit, so Lorefile 0.3.3
//! and earlier refuse the space in words instead of stopping at an unknown key.

use serde_yaml::Value as Yaml;

/// The items of a file: the one object it holds, or each item of its list (`types:`, `actions:` …).
fn items<'a>(v: &'a Yaml, one: &str, many: &str) -> Vec<&'a Yaml> {
    if v.get(one).is_some() {
        return vec![v];
    }
    v.get(many).and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default()
}

fn has(m: &Yaml, key: &str) -> bool {
    m.get(key).map(|x| !x.is_null()).unwrap_or(false)
}

/// Does this link (inline in a type, or in its own file) say something format 4 added: `via`,
/// `decided`, `resolved`, or a field of its own with `sensitivity` or `decided`?
fn link_needs_4(r: &Yaml) -> bool {
    has(r, "via") || decided(r) || has(r, "resolved") || fields_need_4(r)
}

/// A `properties:` map (an entity's, a field set's or a link's) with a field that says
/// `sensitivity` or `decided` (format 4).
fn fields_need_4(m: &Yaml) -> bool {
    m.get("properties").and_then(|p| p.as_mapping()).map(|p| p.values().any(|f| has(f, "sensitivity") || decided(f))).unwrap_or(false)
}

/// A binding that keeps only some rows or converts a column (format 4).
fn binding_needs_4(b: &Yaml) -> bool {
    decided(b) || has(b, "filter") || has(b, "convert")
}

/// A list of decisions that says something (`decided: []` doesn't).
fn decided(m: &Yaml) -> bool {
    match m.get("decided") {
        Some(Yaml::Sequence(l)) => !l.is_empty(),
        Some(Yaml::Mapping(_)) => true,
        _ => false,
    }
}

fn any_seq(m: &Yaml, key: &str, f: impl Fn(&Yaml) -> bool) -> bool {
    m.get(key).and_then(|l| l.as_sequence()).map(|l| l.iter().any(f)).unwrap_or(false)
}

/// A type that says something format 4 added: `decided:` on it, a field, a link, its binding or
/// sample, or an inline row (when it declares no field `decided`); `waivers:`.
fn type_needs_4(t: &Yaml) -> bool {
    let props = t.get("properties").and_then(|p| p.as_mapping());
    let field_named_decided = props.map(|p| p.contains_key(Yaml::String("decided".into()))).unwrap_or(false);
    decided(t)
        || has(t, "waivers")
        || has(t, "forbidden")
        || fields_need_4(t)
        || t.get("relationships").and_then(|r| r.as_mapping()).map(|r| r.values().any(link_needs_4)).unwrap_or(false)
        || t.get("source").map(binding_needs_4).unwrap_or(false)
        || t.get("sample").map(binding_needs_4).unwrap_or(false)
        || has(t, "copies")
        || has(t, "rows")
        || props.map(|p| p.values().filter(|f| f.get("key").and_then(|k| k.as_bool()).unwrap_or(false)).count() > 1).unwrap_or(false)
        || t.get("source").and_then(|b| b.get("key")).map(|k| k.is_sequence()).unwrap_or(false)
        || (!field_named_decided && any_seq(t, "instances", |row| row.get("decided").is_some()))
}

/// An action that says something format 4 added: `decided:`, `waivers:`, `does:`, a skip that
/// says who, when or where, an optional, either-or or value input.
fn action_needs_4(a: &Yaml) -> bool {
    decided(a) || has(a, "waivers") || has(a, "does") || any_seq(a, "skips", |k| has(k, "by") || has(k, "at") || has(k, "source")) || a.get("inputs").and_then(|i| i.as_mapping()).map(|i| i.values().any(input_needs_4)).unwrap_or(false)
}

/// An action input written with format 4's spellings: optional, one of several, or a value.
fn input_needs_4(v: &Yaml) -> bool {
    match v {
        Yaml::String(s) => crate::schema::InputSpec::parse(s).is_format_4(),
        Yaml::Mapping(_) => true,
        _ => false,
    }
}

/// A function that says something format 4 added: `decided:`, `auth:`, `writes_back` as a list,
/// or `runs.steps`.
fn function_needs_4(f: &Yaml) -> bool {
    decided(f) || has(f, "auth") || f.get("writes_back").map(|w| w.is_sequence()).unwrap_or(false) || f.get("runs").map(|r| has(r, "steps")).unwrap_or(false)
}

/// A guardrail whose rule calls one of Lorefile's own functions or uses a shorthand, or whose
/// `sql:` holds a `{{…}}` template: the same helper the compiled space asks (`rules::rule_format_4`).
fn rule_needs_4(c: &Yaml) -> bool {
    let rule = c.get("rule").and_then(|r| r.as_str()).unwrap_or("");
    let sql = c.get("sql").and_then(|s| s.as_str());
    !crate::rules::rule_format_4(rule, sql).is_empty()
}

/// A basis word format 4 added.
fn new_basis(m: &Yaml) -> bool {
    m.get("basis").and_then(|b| b.as_str()).and_then(crate::schema::Basis::parse).map(|b| b.is_format_4()).unwrap_or(false)
}

/// A metric that says something format 4 added: structured time, grain, windows, units,
/// events, cohorts, `as_of`, settling, `derived`, `combines`, or one of the new basis words.
fn metric_needs_4(m: &Yaml) -> bool {
    ["time", "must_fix", "window", "unit", "events", "cohort", "as_of", "settles_after", "refreshed", "derived", "combines"].iter().any(|k| has(m, k)) || m.get("grain").map(|g| g.is_mapping()).unwrap_or(false) || new_basis(m)
}

fn variant_needs_4(x: &Yaml) -> bool {
    ["name", "derived", "unit", "time", "must_fix", "window"].iter().any(|k| has(x, k)) || new_basis(x)
}

/// An importer's files (path, text), with the format they need set in the `ontology.yaml` it made,
/// as a save would: 4 when any uses something format 4 added, 3 when an action skips a rule (the
/// importers already say 3 for sub-areas, field sets, samples and shared logic files). An import
/// then reads as what it is, and an older Lorefile refuses it in words.
pub fn mark_imported(files: &mut [(String, String)]) {
    let parsed: Vec<(String, Yaml)> = files.iter().filter_map(|(p, text)| serde_yaml::from_str::<Yaml>(text).ok().map(|v| (p.clone(), v))).collect();
    let need = if parsed.iter().any(|(p, v)| needs_4(p, v)) {
        4
    } else if parsed.iter().any(|(_, v)| items(v, "action", "actions").into_iter().any(|a| any_seq(a, "skips", |_| true))) {
        3
    } else {
        return;
    };
    if let Some((_, text)) = files.iter_mut().find(|(p, _)| p == "ontology.yaml") {
        let mut out: Vec<String> = Vec::new();
        let mut set = false;
        for line in text.lines() {
            if !set && line.starts_with("format:") {
                let had: u32 = line["format:".len()..].trim().parse().unwrap_or(0);
                out.push(format!("format: {}", had.max(need)));
                set = true;
            } else {
                out.push(line.to_string());
            }
        }
        if !set {
            // after `version:` when there is one, else at the end
            let line = format!("format: {}", need);
            match out.iter().position(|l| l.starts_with("version:")) {
                Some(i) => out.insert(i + 1, line),
                None => out.push(line),
            }
        }
        *text = out.join("\n") + "\n";
    }
}

/// Does this file's text use something format 4 added?
pub fn needs_4(file: &str, v: &Yaml) -> bool {
    if file == "ontology.yaml" && (has(v, "time_zone") || has(v, "uses") || has(v, "params") || has(v, "overrides")) {
        return true;
    }
    if items(v, "type", "types").into_iter().any(type_needs_4) {
        return true;
    }
    // a link in its own file
    if items(v, "relationship", "relationships").into_iter().any(|r| r.get("relationship").is_some() && link_needs_4(r)) {
        return true;
    }
    if items(v, "action", "actions").into_iter().any(action_needs_4) {
        return true;
    }
    if items(v, "field_set", "field_sets").into_iter().any(fields_need_4) {
        return true;
    }
    for c in items(v, "id", "constraints") {
        if decided(c) || rule_needs_4(c) {
            return true;
        }
    }
    for m in items(v, "metric", "metrics") {
        if decided(m) || metric_needs_4(m) || any_seq(m, "variants", |x| decided(x) || variant_needs_4(x)) {
            return true;
        }
    }
    for f in items(v, "function", "functions") {
        if function_needs_4(f) {
            return true;
        }
    }
    for g in v.get("terms").and_then(|t| t.as_sequence()).map(|l| l.iter().collect::<Vec<_>>()).unwrap_or_default() {
        if decided(g) || has(g, "in") {
            return true;
        }
    }
    for s in items(v, "connection", "sources") {
        if decided(s) {
            return true;
        }
    }
    false
}
