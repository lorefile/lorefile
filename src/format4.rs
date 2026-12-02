//! What format 4 (Lorefile 0.3.4) added, found in a file's YAML text: a save that brings in the
//! first of them writes `format: 4` into `ontology.yaml` in the same commit, so Lorefile 0.3.3
//! and earlier refuse the space in words instead of stopping at an unknown key.
//!
//! The compiled space asks the same question (`Ontology::format_needed`), in the same words (the
//! constants below). The text is asked too, because a compiled space has lost some spellings: a
//! binding's `key:` as a list of one, an input's long form, a format-4 key written empty. The
//! loader records what each of the space's own files spells (`uses_4`), and the space's answer
//! is the larger of the two.

use serde_yaml::Value as Yaml;

/// The words W118 names a format-4 feature by, shared by the compiled check and the text check.
pub const VIA: &str = "a link's `via:`";
pub const TIME_ZONE: &str = "`time_zone:`";
pub const USES: &str = "`uses:`, `params:` or `overrides:`";
pub const FORBIDDEN: &str = "`forbidden:` or a field's `sensitivity`";
pub const WORD_IN: &str = "a word's `in:`";
pub const DECIDED: &str = "`decided:`";
pub const WAIVERS: &str = "`waivers:`";
pub const SKIP_WHO: &str = "a skip's `by`, `at` or `source`";
pub const DOES: &str = "an action's `does:`";
pub const INPUT: &str = "an optional, either-or or value input";
pub const BINDING: &str = "a binding's `filter:` or `convert:`, `copies:`, `rows: kinds` or a link's `resolved:`";
pub const COMPOSITE: &str = "a composite key";
pub const JSON_PATH: &str = "a path inside JSON in a binding's `columns:` (`metadata.status`)";
pub const FIELD_SET_RULE: &str = "a rule on a field set";
pub const METRIC: &str = "a metric's `time`, `grain`, `must_fix`, `window`, `unit`, `events`, `cohort`, `as_of`, `settles_after` or `refreshed`";
pub const DERIVED: &str = "a derived metric (`derived:`, `combines:`, a variant's `name`)";
pub const BASIS: &str = "a basis format 4 added (self_reported, contracted, scheduled, allocated, quoted)";
pub const FUNCTION: &str = "a function's `auth:`, `steps:` or several `writes_back`";
/// Spellings only the text shows: the compiled space keeps a key list of one as text, and folds an
/// input's long form into its short one.
pub const KEY_LIST: &str = "a binding's `key:` written as a list";
pub const LONG_INPUT: &str = "an input written in its long form (`{ type: … }`)";

/// The items of a file: the one object it holds, or each item of its list (`types:`, `actions:` …).
fn items<'a>(v: &'a Yaml, one: &str, many: &str) -> Vec<&'a Yaml> {
    if v.get(one).is_some() {
        return vec![v];
    }
    v.get(many).and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default()
}

/// The key is written, even empty (`waivers: []`) or with nothing after it (`time_zone:`): an
/// older copy refuses the key, whatever it holds.
fn has(m: &Yaml, key: &str) -> bool {
    m.get(key).is_some()
}

/// What format 4 added that a file says, in W118's words, gathered without repeats.
struct Found(Vec<&'static str>);

impl Found {
    fn say(&mut self, yes: bool, what: &'static str) {
        if yes && !self.0.contains(&what) {
            self.0.push(what);
        }
    }
}

/// `decided:` is written, even empty (`decided: []`): Lorefile 0.3.3 refuses the key.
fn decided(m: &Yaml) -> bool {
    has(m, "decided")
}

fn any_seq(m: &Yaml, key: &str, f: impl Fn(&Yaml) -> bool) -> bool {
    m.get(key).and_then(|l| l.as_sequence()).map(|l| l.iter().any(f)).unwrap_or(false)
}

/// A `properties:` map (an entity's, a field set's or a link's) with a field that says
/// `sensitivity` or `decided` (format 4).
fn fields(m: &Yaml, out: &mut Found) {
    let Some(p) = m.get("properties").and_then(|p| p.as_mapping()) else { return };
    out.say(p.values().any(|f| has(f, "sensitivity")), FORBIDDEN);
    out.say(p.values().any(decided), DECIDED);
}

/// A link (inline in a type, or in its own file): `via`, `decided`, `resolved`, or a field of its
/// own with `sensitivity` or `decided`.
fn link(r: &Yaml, out: &mut Found) {
    out.say(has(r, "via"), VIA);
    out.say(decided(r), DECIDED);
    out.say(has(r, "resolved"), BINDING);
    fields(r, out);
}

/// A binding (`source:` or `sample:`): rows kept or columns converted, its `decided:`, a key as a
/// list, a path inside JSON as a column.
fn binding(b: &Yaml, out: &mut Found) {
    out.say(decided(b), DECIDED);
    out.say(has(b, "filter") || has(b, "convert"), BINDING);
    if let Some(k) = b.get("key").and_then(|k| k.as_sequence()) {
        // several columns are a composite key, which the compiled space sees; one is only spelled
        out.say(k.len() > 1, COMPOSITE);
        out.say(k.len() <= 1, KEY_LIST);
    }
    let path = |c: &Yaml| c.as_str().map(|c| crate::schema::TypeSource::path_of(c).is_some()).unwrap_or(false);
    out.say(b.get("columns").and_then(|c| c.as_mapping()).map(|c| c.values().any(path)).unwrap_or(false), JSON_PATH);
}

/// A type: `decided:` on it, a field, a link, its binding or sample, an inline row (when it
/// declares no field `decided`); `waivers:`, `forbidden:`, `copies:`, `rows:`, several key fields.
fn type_(t: &Yaml, out: &mut Found) {
    let props = t.get("properties").and_then(|p| p.as_mapping());
    let field_named_decided = props.map(|p| p.contains_key(Yaml::String("decided".into()))).unwrap_or(false);
    out.say(decided(t), DECIDED);
    out.say(has(t, "waivers"), WAIVERS);
    out.say(has(t, "forbidden"), FORBIDDEN);
    fields(t, out);
    if let Some(r) = t.get("relationships").and_then(|r| r.as_mapping()) {
        for l in r.values() {
            link(l, out);
        }
    }
    for b in [t.get("source"), t.get("sample")].into_iter().flatten() {
        binding(b, out);
    }
    out.say(has(t, "copies") || has(t, "rows"), BINDING);
    out.say(props.map(|p| p.values().filter(|f| f.get("key").and_then(|k| k.as_bool()).unwrap_or(false)).count() > 1).unwrap_or(false), COMPOSITE);
    out.say(!field_named_decided && any_seq(t, "instances", |row| row.get("decided").is_some()), DECIDED);
}

/// An action: `decided:`, `waivers:`, `does:`, a skip that says who, when or where, an optional,
/// either-or or value input, an input in its long form.
fn action(a: &Yaml, out: &mut Found) {
    out.say(decided(a), DECIDED);
    out.say(has(a, "waivers"), WAIVERS);
    out.say(has(a, "does"), DOES);
    out.say(any_seq(a, "skips", |k| has(k, "by") || has(k, "at") || has(k, "source")), SKIP_WHO);
    let Some(inputs) = a.get("inputs").and_then(|i| i.as_mapping()) else { return };
    out.say(inputs.values().any(|v| v.as_str().map(|s| crate::schema::InputSpec::parse(s).is_format_4()).unwrap_or(false)), INPUT);
    out.say(inputs.values().any(|v| v.is_mapping()), LONG_INPUT);
}

/// A function: `decided:`, `auth:`, `writes_back` as a list, or `runs.steps`.
fn function(f: &Yaml, out: &mut Found) {
    out.say(decided(f), DECIDED);
    out.say(has(f, "auth") || f.get("writes_back").map(|w| w.is_sequence()).unwrap_or(false) || f.get("runs").map(|r| has(r, "steps")).unwrap_or(false), FUNCTION);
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

/// A metric, or one of its variants: structured time, grain, windows, units, events, cohorts,
/// `as_of`, settling, `derived`, `combines`, a variant's `name`, a new basis word.
fn metric(m: &Yaml, out: &mut Found) {
    out.say(decided(m), DECIDED);
    out.say(["time", "must_fix", "window", "unit", "events", "cohort", "as_of", "settles_after", "refreshed"].iter().any(|k| has(m, k)) || m.get("grain").map(|g| g.is_mapping()).unwrap_or(false), METRIC);
    out.say(has(m, "derived") || has(m, "combines") || (has(m, "name") && m.get("metric").is_none()), DERIVED);
    out.say(new_basis(m), BASIS);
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

/// Does this file's text use something format 4 added? Its keys and spellings (`uses_4`), or the
/// rule language in a guardrail.
pub fn needs_4(file: &str, v: &Yaml) -> bool {
    !uses_4(file, v).is_empty() || items(v, "id", "constraints").into_iter().any(rule_needs_4)
}

/// What this file's text writes that format 4 added, in W118's words (the constants above): every
/// key and spelling, written empty or not. The rule language is left to the compiled space, which
/// reads the same rules with the same helper and names each function.
pub fn uses_4(file: &str, v: &Yaml) -> Vec<&'static str> {
    let mut out = Found(Vec::new());
    let name = file.rsplit('/').next().unwrap_or(file);
    if name == "ontology.yaml" || name == "ontology.yml" {
        out.say(has(v, "time_zone"), TIME_ZONE);
        out.say(has(v, "uses") || has(v, "params") || has(v, "overrides"), USES);
    }
    for t in items(v, "type", "types") {
        type_(t, &mut out);
    }
    // a link in its own file
    for r in items(v, "relationship", "relationships").into_iter().filter(|r| r.get("relationship").is_some()) {
        link(r, &mut out);
    }
    for a in items(v, "action", "actions") {
        action(a, &mut out);
    }
    for s in items(v, "field_set", "field_sets") {
        fields(s, &mut out);
    }
    for c in items(v, "id", "constraints") {
        out.say(decided(c), DECIDED);
    }
    for m in items(v, "metric", "metrics") {
        metric(m, &mut out);
        for x in m.get("variants").and_then(|l| l.as_sequence()).into_iter().flatten() {
            metric(x, &mut out);
        }
    }
    for f in items(v, "function", "functions") {
        function(f, &mut out);
    }
    for g in v.get("terms").and_then(|t| t.as_sequence()).into_iter().flatten() {
        out.say(decided(g), DECIDED);
        out.say(has(g, "in"), WORD_IN);
    }
    for s in items(v, "connection", "sources") {
        out.say(decided(s), DECIDED);
    }
    out.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The two checks name the same features in the same words: the text check names nothing the
    /// compiled space can see that the compiled check misses, and the reverse, on the fixture that
    /// uses every key. Only the spellings a compiled space has lost (text) and the rule language and
    /// a rule on a field set (compiled: they need the whole space) are one side's alone.
    #[test]
    fn the_text_and_the_compiled_space_name_format_4_alike_on_the_everything_fixture() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format4-everything");
        let ont = crate::load_ontology(&dir).unwrap().0;
        let compiled = ont.compiled_4_uses();
        let text: Vec<String> = ont.spelled_4.iter().map(|w| w.to_string()).collect();
        let text_only = [KEY_LIST, LONG_INPUT];
        for w in &text {
            assert!(text_only.contains(&w.as_str()) || compiled.contains(w), "the files say {:?}; the compiled space doesn't ({:?})", w, compiled);
        }
        for w in &compiled {
            assert!(crate::ontology::is_rule_language(w) || w == FIELD_SET_RULE || text.contains(w), "the compiled space says {:?}; the files don't ({:?})", w, text);
        }
        // and the fixture shows both of the text's own spellings, so each is exercised
        for w in text_only {
            assert!(text.iter().any(|t| t == w), "the everything fixture doesn't spell {:?}", w);
        }
    }

    #[test]
    fn a_format_4_key_written_empty_is_named() {
        for (file, text, word) in [
            ("types/t.yaml", "type: T\nwaivers: []\n", WAIVERS),
            ("types/t.yaml", "type: T\nforbidden: []\n", FORBIDDEN),
            ("types/t.yaml", "type: T\ncopies: []\n", BINDING),
            ("types/t.yaml", "type: T\nsource: { filter: {} }\n", BINDING),
            ("types/t.yaml", "type: T\nsource: { key: [id] }\n", KEY_LIST),
            ("types/t.yaml", "type: T\nsource: { key: [a, b] }\n", COMPOSITE),
            ("actions/a.yaml", "action: a\ninputs: { o: { type: T } }\n", LONG_INPUT),
            ("actions/a.yaml", "action: a\nwaivers: []\n", WAIVERS),
            ("ontology.yaml", "name: s\nuses: []\n", USES),
            ("ontology.yml", "name: s\noverrides: []\n", USES),
            ("metrics.yaml", "metrics:\n  - { metric: m, must_fix: [] }\n", METRIC),
            ("metrics.yaml", "metrics:\n  - { metric: m, combines: [] }\n", DERIVED),
            ("functions.yaml", "function: f\nruns: { steps: [] }\n", FUNCTION),
        ] {
            let v: Yaml = serde_yaml::from_str(text).unwrap();
            assert!(uses_4(file, &v).contains(&word), "{}: {:?}", text, uses_4(file, &v));
            assert!(needs_4(file, &v));
        }
        // written with nothing after it, or as an empty list of decisions: still the key 0.3.3 refuses
        for (file, text, word) in [
            ("types/t.yaml", "type: T\ndecided: []\n", DECIDED),
            ("types/t.yaml", "type: T\nproperties:\n  a: { type: string, decided: [] }\n", DECIDED),
            ("types/t.yaml", "type: T\nproperties:\n  a: { type: string, sensitivity: ~ }\n", FORBIDDEN),
            ("types/t.yaml", "type: T\nsource: { key: id, decided: [] }\n", DECIDED),
            ("types/t.yaml", "type: T\nrows:\n", BINDING),
            ("actions/a.yaml", "action: a\ndecided: []\n", DECIDED),
            ("actions/a.yaml", "action: a\ndoes:\n", DOES),
            ("constraints.yaml", "constraints:\n  - { id: X-1, rule: 'true', decided: [] }\n", DECIDED),
            ("glossary.yaml", "terms:\n  - { term: t, decided: [], in: ~ }\n", WORD_IN),
            ("functions.yaml", "function: f\nauth: ~\n", FUNCTION),
            ("ontology.yaml", "name: s\ntime_zone:\n", TIME_ZONE),
        ] {
            let v: Yaml = serde_yaml::from_str(text).unwrap();
            assert!(uses_4(file, &v).contains(&word), "{}: {:?}", text, uses_4(file, &v));
        }
        // and what format 4 didn't add stays unmarked
        for (file, text) in [("types/t.yaml", "type: T\nsource: { key: id, columns: { a: b } }\n"), ("actions/a.yaml", "action: a\ninputs: { o: T }\n")] {
            let v: Yaml = serde_yaml::from_str(text).unwrap();
            assert!(uses_4(file, &v).is_empty(), "{}: {:?}", text, uses_4(file, &v));
        }
    }
}
