//! The file format, written out from the code (format freeze spec, steps 4a and 4b). Every key,
//! value word, kind of file and rule function format 4 has, flattened into sorted lines and checked
//! in as `stability/format-4.txt`, so a pull request that adds or removes one shows it as a changed
//! line, and the test fails until the list is regenerated. Test builds only: the shipped program
//! never links `schemars`.
//!
//! The keys come from a JSON Schema derived beside the parser on every struct the loader parses
//! (`schemars` reads the same serde attributes the parser does), and `schema_and_parser_agree`
//! checks the schema against serde's own "expected one of" answer for each strict struct. A field
//! that holds any YAML has no schema of its own: it says what it takes with a shape below, or the
//! code doesn't compile. The words, rule functions and kinds of file come from the code's constants.
//!
//! `LOREFILE_BLESS=1 cargo test surface` writes the list; without it a difference fails.

use schemars::JsonSchema;
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// What a field that holds any YAML takes, said for the list (and only for it: nothing parses
/// with these).
#[allow(dead_code)]
pub mod shape {
    use crate::schema::OneOrMany;
    use indexmap::IndexMap;
    use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
    use std::borrow::Cow;

    /// A plain value: text, a number, true or false (a date is text).
    pub struct Plain;
    impl JsonSchema for Plain {
        fn schema_name() -> Cow<'static, str> {
            "plain".into()
        }
        fn inline_schema() -> bool {
            true
        }
        fn json_schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({ "x-words": "a plain value" })
        }
    }

    /// What `extra:` holds under each key (format 5): a plain value, or a list of plain values; never
    /// a map (E038).
    pub struct Extra;
    impl JsonSchema for Extra {
        fn schema_name() -> Cow<'static, str> {
            "extra".into()
        }
        fn inline_schema() -> bool {
            true
        }
        fn json_schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({ "x-words": "a plain value or a list of them, read by no check" })
        }
    }

    /// One field's conversion (`schema::Convert`): a word, or `{ divide_by: n }` and no other key
    /// (format 5 refuses one beside it in the loader; format 4 kept it with W165).
    #[derive(JsonSchema)]
    #[serde(untagged)]
    #[schemars(inline)]
    pub enum Conversion {
        Word(String),
        Divide(DivideBy),
    }

    #[derive(JsonSchema)]
    #[serde(deny_unknown_fields, rename = "conversion")]
    pub struct DivideBy {
        pub divide_by: f64,
    }

    /// Any value at all: a binding's parameters, a function's arguments, an inline row.
    pub struct Any;
    impl JsonSchema for Any {
        fn schema_name() -> Cow<'static, str> {
            "any".into()
        }
        fn inline_schema() -> bool {
            true
        }
        fn json_schema(_: &mut SchemaGenerator) -> Schema {
            json_schema!({ "x-words": "any value" })
        }
    }

    /// An action input (`schema::input_text`): an entity, `A | B`, `Name?`, a value, or the long form.
    #[derive(JsonSchema)]
    #[serde(untagged)]
    #[schemars(inline)]
    pub enum Input {
        Short(String),
        Long(InputLong),
    }

    /// The long form of an action input; `input_text` refuses any other key.
    #[derive(JsonSchema)]
    #[serde(deny_unknown_fields, rename = "action_input")]
    pub struct InputLong {
        #[serde(rename = "type")]
        pub kind: Option<OneOrMany<String>>,
        pub one_of: Option<OneOrMany<String>>,
        pub values: Option<Vec<Plain>>,
        pub optional: Option<bool>,
    }

    /// An action's `does:` (`ActionDef::does_steps`): a function's name, a step, or a list of them.
    #[derive(JsonSchema)]
    #[serde(untagged)]
    #[schemars(inline)]
    pub enum Does {
        One(Step),
        Many(Vec<Step>),
    }

    #[derive(JsonSchema)]
    #[serde(untagged)]
    #[schemars(inline)]
    pub enum Step {
        Name(String),
        Long(DoesStep),
    }

    /// One step of `does:`; `does_steps` refuses any other key.
    #[derive(JsonSchema)]
    #[serde(deny_unknown_fields, rename = "does_step")]
    pub struct DoesStep {
        pub function: String,
        pub when: Option<String>,
        pub with: Option<IndexMap<String, Any>>,
    }

    /// One `params:` entry (`compose::param_value`): a value, or a base's declaration of it.
    #[derive(JsonSchema)]
    #[serde(untagged)]
    #[schemars(inline)]
    pub enum Param {
        Value(Plain),
        Declared(ParamDeclared),
    }

    /// A base's declaration of a param. `compose` reads these four keys; format 5 refuses any other
    /// (format 4 kept it with W165).
    #[derive(JsonSchema)]
    #[serde(deny_unknown_fields, rename = "param_declaration")]
    pub struct ParamDeclared {
        pub description: Option<String>,
        pub values: Option<Vec<Plain>>,
        pub default: Option<Plain>,
        pub value: Option<Plain>,
    }
}

/// Every kind of file the loader parses, each by the struct it parses into: since format 5 also
/// `trust.yaml` and `people.yaml`, which Lorefile writes itself (format 5 spec, D5).
#[derive(JsonSchema)]
#[allow(dead_code)]
struct Files {
    ontology: crate::schema::Manifest,
    entity: crate::schema::TypeDef,
    entities: crate::schema::TypesFile,
    trust: crate::schema::TrustFile,
    people: crate::schema::PeopleFile,
    relationship: crate::schema::RelationshipStandalone,
    relationships: crate::schema::RelationshipsFile,
    constraints: crate::schema::ConstraintsFile,
    action: crate::schema::ActionDef,
    actions: crate::schema::ActionsFile,
    connection: crate::schema::SourceDef,
    sources: crate::schema::SourcesFile,
    logic: crate::schema::LogicFile,
    field_set: crate::schema::FieldSet,
    field_sets: crate::schema::FieldSetsFile,
    metric: crate::schema::MetricDef,
    metrics: crate::schema::MetricsFile,
    function: crate::schema::FunctionDef,
    functions: crate::schema::FunctionsFile,
    terms: crate::schema::Glossary,
}

/// Structs that derive `Deserialize` in `src/schema.rs` and are not in the list on purpose. Since
/// format 5, `trust.yaml` and `people.yaml` are in it: a 1.0 copy has to read what 1.4 writes.
const INTERNAL: [&str; 0] = [];

/// The derived schema of every kind of file, as JSON.
pub fn schema() -> Json {
    serde_json::to_value(schemars::schema_for!(Files)).unwrap()
}

/// The schema's definitions, by the name a line uses: `ActionDef` is `action`, `Manifest` is
/// `ontology`, `TypeSource` is `entity_source`.
pub fn defs(schema: &Json) -> BTreeMap<String, Json> {
    schema["$defs"].as_object().map(|d| d.iter().map(|(k, v)| (label(k), v.clone())).collect()).unwrap_or_default()
}

fn label(def: &str) -> String {
    // format 5's words for the two kinds it renamed (`entity:`, `areas:`)
    match def {
        "Manifest" => return "ontology".into(),
        "TypeDef" => return "entity".into(),
        "TypesFile" => return "entities_file".into(),
        "Domain" => return "area".into(),
        // an entity's binding (`source:` on an entity), named for format 5 before the list freezes
        "TypeSource" => return "entity_source".into(),
        _ => {}
    }
    let mut out = String::new();
    for (i, c) in def.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out.strip_suffix("_def").map(|s| s.to_string()).unwrap_or(out)
}

/// The alternatives of a union (`anyOf`, `oneOf`, nested ones flattened), without `null`: `None`
/// when the schema is no union.
fn alternatives(s: &Json) -> Option<Vec<&Json>> {
    let o = s.as_object()?;
    let list = o.get("anyOf").or_else(|| o.get("oneOf"))?.as_array()?;
    let mut out = Vec::new();
    for a in list {
        if a.get("type").and_then(|t| t.as_str()) == Some("null") {
            continue;
        }
        match alternatives(a) {
            Some(inner) => out.extend(inner),
            None => out.push(a),
        }
    }
    Some(out)
}

fn types_of(o: &serde_json::Map<String, Json>) -> Vec<&str> {
    match o.get("type") {
        Some(Json::String(t)) => vec![t.as_str()],
        Some(Json::Array(ts)) => ts.iter().filter_map(|t| t.as_str()).filter(|t| *t != "null").collect(),
        _ => vec![],
    }
}

fn group(w: String) -> String {
    if w.contains(" | ") {
        format!("({})", w)
    } else {
        w
    }
}

/// What a schema takes, in a few words: `text`, `list of decision`, `one of: info, warn, block`.
pub fn words(s: &Json) -> String {
    let Some(o) = s.as_object() else { return if s == &Json::Bool(true) { "any value".into() } else { "nothing".into() } };
    if o.is_empty() {
        return "any value".into();
    }
    if let Some(w) = o.get("x-words").and_then(|w| w.as_str()) {
        return w.into();
    }
    if let Some(r) = o.get("$ref").and_then(|r| r.as_str()) {
        return label(r.rsplit('/').next().unwrap_or(r));
    }
    if let Some(alts) = alternatives(s) {
        if !alts.is_empty() && alts.iter().all(|a| a.get("const").is_some()) {
            return format!("one of: {}", alts.iter().map(|a| scalar(&a["const"])).collect::<Vec<_>>().join(", "));
        }
        return alts.iter().map(|a| words(a)).collect::<Vec<_>>().join(" | ");
    }
    if let Some(e) = o.get("enum").and_then(|e| e.as_array()) {
        return format!("one of: {}", e.iter().filter(|v| !v.is_null()).map(scalar).collect::<Vec<_>>().join(", "));
    }
    if let Some(c) = o.get("const") {
        return scalar(c);
    }
    let ts = types_of(o);
    let one = |t: &str| -> String {
        match t {
            "string" => "text".into(),
            "integer" => "whole number".into(),
            "number" => "number".into(),
            "boolean" => "true or false".into(),
            "array" => format!("list of {}", group(o.get("items").map(words).unwrap_or_else(|| "any value".into()))),
            "object" => match (o.get("properties").and_then(|p| p.as_object()), o.get("additionalProperties")) {
                (Some(p), extra) => {
                    let mut keys: Vec<String> = p.keys().cloned().collect();
                    if !matches!(extra, Some(Json::Bool(false))) {
                        keys.push("any other key".into());
                    }
                    format!("{{{}}}", keys.join(", "))
                }
                (None, Some(ap)) if ap != &Json::Bool(false) => format!("map of {}", group(words(ap))),
                _ => "map".into(),
            },
            other => other.into(),
        }
    };
    if ts.is_empty() {
        return "any value".into();
    }
    ts.into_iter().map(one).collect::<Vec<_>>().join(" | ")
}

fn scalar(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Does this schema hold an object of its own (not a definition named elsewhere), so its keys
/// need lines of their own?
fn has_inline_object(s: &Json) -> bool {
    let Some(o) = s.as_object() else { return false };
    if o.contains_key("x-words") || o.contains_key("$ref") {
        return false;
    }
    if let Some(alts) = alternatives(s) {
        return alts.iter().any(|a| has_inline_object(a));
    }
    let ts = types_of(o);
    (ts.contains(&"array") && o.get("items").map(has_inline_object).unwrap_or(false))
        || (ts.contains(&"object") && (o.get("properties").is_some() || o.get("additionalProperties").map(has_inline_object).unwrap_or(false)))
}

fn line(path: String, s: &Json, required: bool, out: &mut Vec<(String, String)>) {
    let mut w = words(s);
    if required {
        w.push_str(", required");
    }
    out.push((path.clone(), w));
    children(&path, s, out);
}

/// The lines for what sits inside an inline object: `path.key`, a list's items `path[]`, a map's
/// values `path.*`.
fn children(path: &str, s: &Json, out: &mut Vec<(String, String)>) {
    let Some(o) = s.as_object() else { return };
    if o.contains_key("x-words") || o.contains_key("$ref") {
        return;
    }
    if let Some(alts) = alternatives(s) {
        for a in alts {
            children(path, a, out);
        }
        return;
    }
    let ts = types_of(o);
    if ts.contains(&"array") {
        if let Some(items) = o.get("items").filter(|i| has_inline_object(i)) {
            line(format!("{}[]", path), items, false, out);
        }
    }
    if ts.contains(&"object") {
        let required: Vec<&str> = o.get("required").and_then(|r| r.as_array()).map(|r| r.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        if let Some(p) = o.get("properties").and_then(|p| p.as_object()) {
            for (k, v) in p {
                line(format!("{}.{}", path, k), v, required.contains(&k.as_str()), out);
            }
        }
        if let Some(ap) = o.get("additionalProperties").filter(|ap| has_inline_object(ap)) {
            line(format!("{}.*", path), ap, false, out);
        }
    }
}

/// One definition's lines: whether it is strict, then each key.
fn def_lines(name: &str, s: &Json, out: &mut Vec<(String, String)>) {
    let o = s.as_object().cloned().unwrap_or_default();
    if o.get("properties").is_some() {
        let strict = matches!(o.get("additionalProperties"), Some(Json::Bool(false)));
        out.push((name.to_string(), if strict { "strict".into() } else { "open: keeps any other key".into() }));
        let required: Vec<&str> = o.get("required").and_then(|r| r.as_array()).map(|r| r.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        for (k, v) in o.get("properties").and_then(|p| p.as_object()).cloned().unwrap_or_default() {
            line(format!("{}.{}", name, k), &v, required.contains(&k.as_str()), out);
        }
        if let Some(ap) = o.get("additionalProperties").filter(|ap| !matches!(ap, Json::Bool(false))) {
            line(format!("{}.*", name), ap, false, out);
        }
    } else {
        line(name.to_string(), s, false, out);
    }
}

/// The top key of each kind of file the loader recognises, read from the loader's own code.
pub fn file_kinds() -> Vec<String> {
    let src = include_str!("loader.rs");
    let re = regex::Regex::new(r#"has\(&value, "([a-z_]+)"\)"#).unwrap();
    let mut out: BTreeSet<String> = re.captures_iter(src).map(|c| c[1].to_string()).collect();
    // a kind of file a preview adds is listed by the preview table, not by the frozen format
    out.retain(|k| !crate::preview::FILE_KINDS.iter().any(|(top, _)| top == k));
    out.insert("ontology.yaml".into());
    out.into_iter().collect()
}

/// Every line of the format's list, sorted (the header aside).
pub fn format_lines() -> Vec<String> {
    let schema = schema();
    let mut kv: Vec<(String, String)> = Vec::new();
    for (name, s) in defs(&schema) {
        def_lines(&name, &s, &mut kv);
    }
    // a preview's keys are real keys in the code, listed by the preview table instead (3a)
    kv.retain(|(path, _)| !crate::preview::is_preview_line(path));
    kv.push(("file".into(), file_kinds().join(" | ")));
    let words_of = |xs: &[&str]| format!("one of: {}", xs.join(", "));
    fn firsts(xs: &[(&'static str, &'static str)]) -> Vec<&'static str> {
        xs.iter().map(|(k, _)| *k).collect()
    }
    let mut inputs: Vec<&str> = crate::schema::INPUT_VALUES.to_vec();
    inputs.push("enum[a, b]");
    for (path, w) in [
        ("word action.inputs (a value)", words_of(&inputs)),
        ("word area.color", words_of(&firsts(&crate::schema::AREA_COLORS))),
        ("word function.auth", words_of(&crate::schema::FUNCTION_AUTH)),
        ("word property.sensitivity", words_of(&crate::migrate::SENSITIVITY)),
        ("word approval.by", "a name, a list of names, or the kept word nobody".to_string()),
        ("word action.may_be_called_by[]", "a caller's name, or the kept word nobody".to_string()),
        ("word source.authority", words_of(&firsts(&crate::schema::SOURCE_AUTHORITY))),
        ("word source.sensitivity", words_of(&firsts(&crate::schema::SOURCE_SENSITIVITY))),
        ("word entity_source.convert.*", words_of(&crate::schema::CONVERT_WORDS)),
        ("word entity.rows", words_of(&crate::schema::ROWS_WORDS)),
        ("word relationship_inline.resolved", words_of(&crate::schema::RESOLVED_WORDS)),
        ("word relationship_standalone.resolved", words_of(&crate::schema::RESOLVED_WORDS)),
        ("word derived_spec.op", words_of(&crate::schema::DERIVED_OPS)),
        ("word runs.kind", words_of(&crate::schema::RUNS_KINDS)),
        ("word decision.status", words_of(&crate::schema::DECISION_STATUS)),
        ("word source.status", words_of(&crate::sources::SOURCE_STATUS)),
        // read as written, with no closed list (STABILITY.md; format 5 spec, amendment M6)
        ("word property.type", "read as written: integer (int), number (float, decimal), boolean (bool), date, datetime, json, enum; any other word, string included, reads as text".to_string()),
        // closed in format 5 (spec C4): another word is E042
        ("word relationship_inline.cardinality", words_of(&crate::migrate::CARDINALITY)),
        ("word relationship_standalone.cardinality", words_of(&crate::migrate::CARDINALITY)),
    ] {
        kv.push((path.to_string(), w));
    }
    for f in crate::rules::KNOWN_FUNCTIONS {
        let own = crate::rules::OWN_FUNCTIONS.contains(&f);
        // `app` (#114): the one rule function a 0.4.x release adds, by the maintainer's decision
        let words = if f == "app" {
            "a function the app running Lorefile gives, by name (format 5, from 0.4.11)".into()
        } else if crate::rules::FORMAT_5_FUNCTIONS.contains(&f) {
            "Lorefile's own (format 5)".into()
        } else if own {
            "Lorefile's own (format 4)".into()
        } else {
            "the rule language's (CEL)".into()
        };
        kv.push((format!("rule fn {}", f), words));
    }
    for f in crate::rules::SHORTHANDS {
        kv.push((format!("rule shorthand {}(xs, x, P)", f), "written out as CEL (format 4)".into()));
    }
    kv.push(("rule shorthand duration(\"<n>d\")".into(), "a duration in days, written out in hours (format 4)".into()));
    kv.push(("rule shorthand A implies B".into(), "written out as !(A) || (B)".into()));
    kv.push(("rule arithmetic + - * /".into(), "on numbers, dates and durations written as text (Lorefile's own)".into()));
    kv.sort();
    kv.dedup();
    kv.into_iter().map(|(k, v)| format!("{:<44} {}", k, v).trim_end().to_string()).collect()
}

/// The checked-in list for `format`, as the code makes it.
pub fn format_file(format: u32) -> String {
    let mut out = format!(
        "# Lorefile file format {}: every key, closed set of value words, kind of file and rule function a space may use.\n\
         # Generated from the code by `LOREFILE_BLESS=1 cargo test surface`. Don't edit it by hand.\n\
         # A `word` line is a set of words the code checks a value against; `read as written` says a value has none.\n\
         # Frozen for every release of its line (STABILITY.md: format 4 is 0.3.x, format 5 is 0.4.x): CI compares it with the last release's.\n\
         # trust.yaml and people.yaml are in it: Lorefile writes them itself, and an older copy of the line reads what a newer one writes.\n\
         # The spellings inside a value (`Client?`, `A | B`, `enum[a, b]`, `{{{{param}}}}`, `Top / Sub`, `a\\|b`) are\n\
         # shown by tests/fixtures/format{}-everything/, which uses every line below.\n",
        format, format
    );
    for l in format_lines() {
        out.push_str(&l);
        out.push('\n');
    }
    out
}

pub fn stability(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stability").join(file)
}

/// The lines in `want` and not in `have` (`+`), and the other way (`-`).
pub fn difference(have: &str, want: &str) -> Vec<String> {
    let h: BTreeSet<&str> = have.lines().collect();
    let w: BTreeSet<&str> = want.lines().collect();
    let mut out: Vec<String> = w.difference(&h).map(|l| format!("  + {}", l)).collect();
    out.extend(h.difference(&w).map(|l| format!("  - {}", l)));
    out
}

/// `generated` equals the checked-in `file`, or the test fails with each line that differs and
/// `why`; `LOREFILE_BLESS=1` writes it instead.
pub fn same_as_checked_in(file: &str, generated: &str, why: &str) {
    let path = stability(file);
    if std::env::var("LOREFILE_BLESS").map(|v| v == "1").unwrap_or(false) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, generated).unwrap();
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    if have != generated {
        let lines = difference(&have, generated);
        panic!("\n\n{}\n\n{}\n\n(stability/{} differs from what the code generates.)\n", why, lines.join("\n"), file);
    }
}

/// The lines of the list a value uses: walked along the same schema the list is made from, so a
/// key, a list's items (`path[]`), a map's values (`path.*`) and each definition count once seen.
struct Walk<'a> {
    defs: &'a BTreeMap<String, Json>,
    used: BTreeSet<String>,
}

impl Walk<'_> {
    fn def(&mut self, name: &str, v: &serde_yaml::Value) {
        self.used.insert(name.to_string());
        let s = self.defs.get(name).cloned().unwrap_or(Json::Null);
        if s.get("properties").is_some() {
            self.object(name, &s, v);
        } else {
            self.value(name, &s, v, false);
        }
    }

    /// The keys of a mapping against an object schema.
    fn object(&mut self, path: &str, s: &Json, v: &serde_yaml::Value) {
        let Some(m) = v.as_mapping() else { return };
        for (k, val) in m {
            let k = k.as_str().unwrap_or_default();
            if let Some(ps) = s["properties"].get(k) {
                self.value(&format!("{}.{}", path, k), &ps.clone(), val, true);
            } else if let Some(ap) = s.get("additionalProperties").filter(|ap| !matches!(ap, Json::Bool(false))) {
                let ap = ap.clone();
                let line = has_inline_object(&ap) || s.get("properties").is_some();
                self.value(&format!("{}.*", path), &ap, val, line);
            }
        }
    }

    /// Does this alternative take a value of this YAML shape?
    fn fits(&self, s: &Json, v: &serde_yaml::Value) -> bool {
        let Some(o) = s.as_object() else { return true };
        if o.contains_key("x-words") || o.is_empty() {
            return !v.is_mapping() || o.get("x-words").and_then(|w| w.as_str()) == Some("any value");
        }
        if let Some(r) = o.get("$ref").and_then(|r| r.as_str()) {
            let d = &self.defs[&label(r.rsplit('/').next().unwrap_or(r))];
            return if d.get("properties").is_some() { v.is_mapping() } else { self.fits(d, v) };
        }
        if let Some(alts) = alternatives(s) {
            return alts.iter().any(|a| self.fits(a, v));
        }
        if o.contains_key("enum") || o.contains_key("const") {
            return !v.is_mapping() && !v.is_sequence();
        }
        let ts = types_of(o);
        match v {
            serde_yaml::Value::Sequence(_) => ts.contains(&"array"),
            serde_yaml::Value::Mapping(_) => ts.contains(&"object"),
            _ => ts.iter().any(|t| matches!(*t, "string" | "number" | "integer" | "boolean")),
        }
    }

    /// A value at `path` (a line when `line`), against its schema.
    fn value(&mut self, path: &str, s: &Json, v: &serde_yaml::Value, line: bool) {
        if line {
            self.used.insert(path.to_string());
        }
        let Some(o) = s.as_object() else { return };
        if o.contains_key("x-words") {
            return;
        }
        if let Some(r) = o.get("$ref").and_then(|r| r.as_str()) {
            let name = label(r.rsplit('/').next().unwrap_or(r));
            self.def(&name, v);
            return;
        }
        if let Some(alts) = alternatives(s) {
            let fitting: Vec<Json> = alts.into_iter().filter(|a| self.fits(a, v)).cloned().collect();
            for a in &fitting {
                self.value(path, a, v, false);
            }
            return;
        }
        let ts = types_of(o);
        if let (true, Some(items), Some(list)) = (ts.contains(&"array"), o.get("items"), v.as_sequence()) {
            let items = items.clone();
            let inline = has_inline_object(&items);
            for item in list {
                self.value(&format!("{}[]", path), &items, item, inline);
            }
        }
        if ts.contains(&"object") && v.is_mapping() {
            if o.get("properties").is_some() {
                self.object(path, s, v);
            } else if let (Some(ap), Some(m)) = (o.get("additionalProperties").cloned(), v.as_mapping()) {
                let inline = has_inline_object(&ap);
                for val in m.values() {
                    self.value(&format!("{}.*", path), &ap, val, inline);
                }
            }
        }
    }
}

/// The definition a file's top key picks, as the loader classifies it.
fn root_of(rel: &str, v: &serde_yaml::Value) -> &'static str {
    let has = |k: &str| v.get(k).is_some();
    if has("entity") {
        "entity"
    } else if has("entities") {
        "entities_file"
    } else if has("relationship") {
        "relationship_standalone"
    } else if has("relationships") {
        "relationships_file"
    } else if has("constraints") {
        "constraints_file"
    } else if has("action") {
        "action"
    } else if has("actions") {
        "actions_file"
    } else if has("connection") {
        "source"
    } else if has("sources") {
        "sources_file"
    } else if has("metrics") && has("functions") {
        "logic_file"
    } else if has("field_set") {
        "field_set"
    } else if has("field_sets") {
        "field_sets_file"
    } else if has("metric") {
        "metric"
    } else if has("metrics") {
        "metrics_file"
    } else if has("function") {
        "function"
    } else if has("functions") {
        "functions_file"
    } else if has("trust") {
        "trust_file"
    } else if has("people") {
        "people_file"
    } else if has("terms") {
        "glossary"
    } else if rel.ends_with("ontology.yaml") || has("areas") {
        "ontology"
    } else {
        "(unrecognised)"
    }
}

/// The lines of `format_lines()` a folder's files use, and the kinds of file it has.
pub fn used_by(dir: &std::path::Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let schema = schema();
    let defs = defs(&schema);
    let mut w = Walk { defs: &defs, used: BTreeSet::new() };
    let mut kinds: BTreeSet<String> = BTreeSet::new();
    for e in walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_map(|e| e.ok()) {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("yaml") {
            continue;
        }
        let rel = p.strip_prefix(dir).unwrap().to_string_lossy().to_string();
        let v: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let root = root_of(&rel, &v);
        for k in file_kinds() {
            let top = v.get(k.as_str()).is_some() || (k == "ontology.yaml" && rel == "ontology.yaml");
            if top {
                kinds.insert(k);
            }
        }
        w.def(root, &v);
    }
    (w.used, kinds)
}

// ---- N6: the MCP tools, the CLI and the codes, as they stand (step 4c) ----

/// Every MCP tool, whether it only reads, and each argument with what it takes, from
/// `mcp::tool_definitions()`. 0.x promises none of it (STABILITY.md), so the list only makes every
/// change show as a changed line, each tool says its level, and a stable line may not go within 0.4.x.
pub fn mcp_lines() -> Vec<String> {
    let mut tools: Vec<Json> = crate::mcp::tool_definitions().as_array().cloned().unwrap_or_default();
    tools.push(crate::mcp::spaces_tool());
    tools.push(crate::mcp::make_space_tool(&crate::mcp::MayMake::Now));
    let mut kv: Vec<(String, String)> = Vec::new();
    let tag = |experimental: bool, w: String| if experimental { format!("{} {}", EXPERIMENTAL, w) } else { w };
    for t in &tools {
        let name = t["name"].as_str().unwrap_or("?").to_string();
        let read = t["annotations"]["readOnlyHint"].as_bool() == Some(true);
        let lvl = t["_meta"]["lorefile/level"].as_str().unwrap_or("experimental");
        // a tool that records what an AI saw (0.4.37, `learn_tools`) changes no definition, and nobody accepts it
        let does = if read {
            "reads only"
        } else if name == "make_space" {
            // 0.4.38: a new, empty space changes nothing that is there
            "makes a new space at once when its person may make one, else suggests it; changes none that is there"
        } else if crate::mcp::RECORD_TOOLS.contains(&name.as_str()) {
            "records what an AI saw, beside the space; changes no definition"
        } else {
            "may change the space (a person accepts)"
        };
        kv.push((name.clone(), format!("{}, {}", lvl, does)));
        let required: Vec<&str> = t["inputSchema"]["required"].as_array().map(|r| r.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        for (arg, s) in t["inputSchema"]["properties"].as_object().cloned().unwrap_or_default() {
            // an argument whose description starts "[experimental]" may change within 0.4.x
            let exp = s["description"].as_str().is_some_and(|d| d.starts_with("[experimental]"));
            let from = kv.len();
            line(format!("{} {}", name, arg), &s, required.contains(&arg.as_str()), &mut kv);
            for (_, w) in kv[from..].iter_mut() {
                *w = tag(exp, std::mem::take(w));
            }
        }
    }
    // the keys a save's answer adds that may change (0.4.34)
    for (tool, key, holds) in crate::mcp::EXPERIMENTAL_ANSWER_KEYS {
        kv.push((format!("{} (answer) {}", tool, key), tag(true, holds.to_string())));
    }
    // the op table: each op, and each field it needs or takes
    for (op, needs, takes, lvl) in crate::patch::op_table() {
        let exp = lvl == "experimental";
        kv.push((format!("propose_patch op {}", op), tag(exp, "an op".into())));
        for f in needs {
            kv.push((format!("propose_patch op {}.{}", op, f.trim_start_matches('?')), tag(exp, "a value, required".into())));
        }
        for f in takes {
            // a field of a stable op may be experimental on its own (an MCP source's settings, 0.4.37)
            let exp = exp || crate::patch::EXPERIMENTAL_FIELDS.contains(&(op, *f));
            kv.push((format!("propose_patch op {}.{}", op, f), tag(exp, "a value".into())));
        }
    }
    kv.push(("* space".into(), "text: with several spaces, every tool takes it, and `spaces` lists them".into()));
    kv.sort();
    kv.into_iter().map(|(k, v)| format!("{:<width$} {}", k, v, width = MCP_KEY).trim_end().to_string()).collect()
}

/// How wide the name column of `stability/mcp.txt` is: room for the longest op field.
const MCP_KEY: usize = 64;

/// What marks a line of `stability/mcp.txt` that may change within 0.4.x (an experimental argument or op).
const EXPERIMENTAL: &str = "[experimental]";

/// Every preview in the table but the test-only ones: `name@revision  since  state  keys`.
pub fn preview_lines() -> Vec<String> {
    crate::preview::table()
        .iter()
        .filter(|p| !p.name.starts_with("test-"))
        .map(|p| format!("{:<28} since {:<6} {:<24} {}", format!("{}@{}", p.name, p.revision), p.since, p.state.words(), p.keys.iter().map(|(k, y)| format!("{} {}", k, y)).collect::<Vec<_>>().join(", ")).trim_end().to_string())
        .collect()
}

/// Every CLI command and flag, from clap (the program's: `cli` feature).
#[cfg(feature = "cli")]
pub fn cli_lines() -> Vec<String> {
    use clap::CommandFactory;
    fn walk(cmd: &clap::Command, path: &str, out: &mut Vec<(String, String)>) {
        out.push((path.to_string(), "command".into()));
        for a in cmd.get_arguments() {
            let id = a.get_id().as_str();
            if id == "help" || id == "version" {
                continue;
            }
            let name = match (a.get_long(), a.get_short()) {
                (Some(l), _) => format!("--{}", l),
                (None, Some(c)) => format!("-{}", c),
                (None, None) => format!("<{}>", id),
            };
            let mut w: String = match a.get_action() {
                clap::ArgAction::SetTrue | clap::ArgAction::SetFalse | clap::ArgAction::Count => "flag".into(),
                clap::ArgAction::Append => "a value, repeatable".into(),
                _ => "a value".into(),
            };
            let values: Vec<String> = a.get_possible_values().iter().map(|v| v.get_name().to_string()).collect();
            if !values.is_empty() && w != "flag" {
                w = format!("one of: {}", values.join(", "));
            }
            if a.is_required_set() {
                w.push_str(", required");
            }
            if a.is_global_set() {
                w.push_str(", on every command");
            }
            if a.is_hide_set() {
                w.push_str(", hidden");
            }
            out.push((format!("{} {}", path, name), w));
        }
        for sub in cmd.get_subcommands() {
            if sub.get_name() == "help" {
                continue;
            }
            walk(sub, &format!("{} {}", path, sub.get_name()), out);
        }
    }
    let mut kv = Vec::new();
    walk(&crate::Cli::command(), "lorefile", &mut kv);
    kv.sort();
    kv.dedup();
    kv.into_iter().map(|(k, v)| format!("{:<44} {}", k, v).trim_end().to_string()).collect()
}

/// Every E and W code the code gives, read from the literals in `src/`.
pub fn code_lines() -> Vec<String> {
    let re = regex::Regex::new(r#""([EW][0-9]{3})""#).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut codes: BTreeSet<String> = BTreeSet::new();
    for e in walkdir::WalkDir::new(&src).into_iter().filter_map(|e| e.ok()) {
        if e.path().extension().and_then(|x| x.to_str()) != Some("rs") || e.path().ends_with("surface.rs") {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        codes.extend(re.captures_iter(&text).map(|c| c[1].to_string()));
    }
    codes.into_iter().collect()
}

/// What a later list loses against a baseline (format freeze spec, step 4c, "nothing stable is
/// lost"): a tool or an argument gone, a type changed, a word dropped from a word list, an optional
/// argument made required, and a required argument new on a tool the baseline has. In 1.0 the
/// baseline is `stability/mcp-0.4.txt`, narrowed to the tools STABILITY.md calls stable.
pub fn lost(baseline: &[String], now: &[String]) -> Vec<String> {
    let parse = |ls: &[String]| -> BTreeMap<String, String> {
        ls.iter().filter(|l| !l.starts_with('#')).filter_map(|l| {
            let (k, v) = l.split_at(l.len().min(MCP_KEY));
            let k = k.trim();
            (!k.is_empty()).then(|| (k.to_string(), v.trim().to_string()))
        }).collect()
    };
    let (mut was, is) = (parse(baseline), parse(now));
    // what may change within 0.4.x: an experimental tool and everything under it, and a line marked so
    let experimental: BTreeSet<String> = was.iter().filter(|(k, v)| !k.contains(' ') && v.starts_with("experimental")).map(|(k, _)| k.clone()).collect();
    was.retain(|k, v| !v.starts_with(EXPERIMENTAL) && !experimental.contains(k.split(' ').next().unwrap_or("")));
    let words_of = |w: &str| -> Option<BTreeSet<String>> { w.split(", required").next().unwrap().strip_prefix("one of: ").map(|x| x.split(", ").map(|s| s.to_string()).collect()) };
    let mut out = Vec::new();
    for (k, w) in &was {
        let Some(n) = is.get(k) else {
            out.push(format!("{} is gone", k));
            continue;
        };
        match (words_of(w), words_of(n)) {
            (Some(a), Some(b)) => {
                let gone: Vec<&String> = a.difference(&b).collect();
                if !gone.is_empty() {
                    out.push(format!("{} lost {:?}", k, gone));
                }
            }
            _ if w.split(", required").next() != n.split(", required").next() => out.push(format!("{} changed from `{}` to `{}`", k, w, n)),
            _ => {}
        }
        if !w.ends_with(", required") && n.ends_with(", required") {
            out.push(format!("{} became required", k));
        }
    }
    for (k, n) in &is {
        // an op's field belongs to its op (a new op may need fields); an argument to its tool
        let owner = match k.strip_prefix("propose_patch op ").and_then(|r| r.split_once('.')) {
            Some((op, _)) => format!("propose_patch op {}", op),
            None => k.split(' ').next().unwrap_or("").to_string(),
        };
        let tool = k.split(' ').next().unwrap_or("");
        if !was.contains_key(k) && n.ends_with(", required") && was.contains_key(&owner) {
            out.push(format!("{} is a new required argument of {}", k, tool));
        }
    }
    out
}

/// A generated list as its checked-in file: a header, then the lines.
pub fn list_file(header: &str, lines: &[String]) -> String {
    let mut out = String::new();
    for h in header.lines() {
        out.push_str("# ");
        out.push_str(h);
        out.push('\n');
    }
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// serde's own list of the keys a strict struct takes: the "expected one of" it answers for a key
/// it doesn't know.
fn serde_keys<T: serde::de::DeserializeOwned>() -> Vec<String> {
    let err = match serde_yaml::from_str::<T>("__not_a_key__: 1") {
        Ok(_) => return vec!["(took an unknown key)".into()],
        Err(e) => e.to_string(),
    };
    let tail = err.split("expected").nth(1).unwrap_or("");
    let re = regex::Regex::new(r"`([^`]+)`").unwrap();
    let mut out: Vec<String> = re.captures_iter(tail).map(|c| c[1].to_string()).collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::*;

    #[test]
    fn the_format_is_frozen() {
        same_as_checked_in(
            &format!("format-{}.txt", FORMAT),
            &format_file(FORMAT),
            &format!(
                "The file format changed. Format {} is frozen for every release of its line (0.4.x).\n\n\
                 A new key needs the next format (with the next breaking version), a preview, or `extra:`.\n\
                 See STABILITY.md and specs/2026-12-02-format-freeze.md, step 2.",
                FORMAT
            ),
        );
    }

    /// Each strict struct's keys, as the schema has them and as serde refuses an unknown key with.
    #[test]
    fn schema_and_parser_agree() {
        let defs = defs(&schema());
        let mut checked: BTreeSet<String> = BTreeSet::new();
        macro_rules! agree {
            ($($t:ty),* $(,)?) => {$(
                let name = label(stringify!($t));
                let s = defs.get(&name).unwrap_or_else(|| panic!("{} is not in the schema", name));
                let mut keys: Vec<String> = s["properties"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default();
                keys.sort();
                assert_eq!(keys, serde_keys::<$t>(), "{}: the schema and the parser take different keys", name);
                checked.insert(name);
            )*};
        }
        agree!(
            Manifest, OverrideNote, UseSpec, Domain, SubArea, Property, RelationshipInline, RelationshipStandalone, TypeSource, CopyBinding, EdgeSource, TypeDef, PrefixedInclude, FieldSet,
            Constraint, EdgeRef, Effect, Skip, ActionDef, Glossary, GlossaryTerm, MetricDef, GrainSpec, TimeSpec, WindowSpec, UnitFrom, EventsSpec, CohortSpec, DerivedSpec, MetricSource,
            MetricVariant, FunctionDef, Runs, RunStep, WritesBack, FunctionsFile, MetricsFile, LogicFile, FieldSetsFile, TypesFile, RelationshipsFile, ConstraintsFile, ActionsFile,
            SourcesFile, Decision, DecisionSource, Waiver, Approval, Retired, TrustFile, TrustBook, TrustRecord, Distinct, PeopleFile, Person,
        );
        // every strict definition of a serde struct was compared (the shapes are checked below)
        let strict: BTreeSet<String> = defs.iter().filter(|(_, s)| s["additionalProperties"] == Json::Bool(false)).map(|(n, _)| n.clone()).filter(|n| n != "action_input" && n != "does_step" && n != "param_declaration" && n != "conversion").collect();
        assert_eq!(strict, checked, "a strict struct the comparison above does not list");
        // the one open struct keeps any other key as a setting, as the parser does
        assert_eq!(defs["source"]["additionalProperties"]["x-words"], "any value");

        // the shapes of the fields Lorefile reads by hand: the same keys the hand-written code takes
        let input = |y: &str| serde_yaml::from_str::<ActionDef>(&format!("action: a\ninputs:\n  x: {}\n", y));
        for ok in ["{ type: Client }", "{ one_of: [A, B] }", "{ type: enum, values: [a, b] }", "{ type: Client, optional: true }"] {
            assert!(input(ok).is_ok(), "{} is refused", ok);
        }
        assert!(input("{ nope: 1 }").is_err());
        // each shape lists exactly the keys its hand parser checks against (the parser refuses any
        // key not in its list before it reads one, so a key added to it lands in the list, and here)
        let keys_of = |def: &str| -> Vec<String> {
            let mut k: Vec<String> = defs[def]["properties"].as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let sorted = |xs: &[&str]| -> Vec<String> {
            let mut v: Vec<String> = xs.iter().map(|x| x.to_string()).collect();
            v.sort();
            v
        };
        assert_eq!(keys_of("action_input"), sorted(&crate::schema::INPUT_KEYS));
        assert_eq!(keys_of("does_step"), sorted(&crate::schema::DOES_KEYS));
        assert_eq!(keys_of("param_declaration"), sorted(&crate::compose::PARAM_KEYS));
        // and the real parsers take each listed key and refuse another
        let values = |k: &str| match k {
            "type" => "Client",
            "one_of" => "[A, B]",
            "values" => "[a, b]",
            _ => "true",
        };
        for k in crate::schema::INPUT_KEYS {
            let y = if k == "values" { "{ type: enum, values: [a, b] }".to_string() } else if k == "type" || k == "one_of" { format!("{{ {}: {} }}", k, values(k)) } else { format!("{{ type: Client, {}: {} }}", k, values(k)) };
            assert!(input(&y).is_ok(), "{} is refused", y);
        }
        let does = |y: &str| ActionDef { does: Some(serde_yaml::from_str(y).unwrap()), ..Default::default() }.does_steps();
        assert!(does("{ function: f, when: 'x == 1', with: { a: '{{b}}' } }").is_ok() && does("{ function: f, nope: 1 }").is_err());
        for k in crate::schema::DOES_KEYS.iter().filter(|k| **k != "function") {
            let v = if *k == "with" { "{ a: b }" } else { "'x == 1'" };
            assert!(does(&format!("{{ function: f, {}: {} }}", k, v)).is_ok(), "does: {} is refused", k);
        }
    }

    /// Every rule function the evaluator registers is in the list (`KNOWN_FUNCTIONS`, and Lorefile's
    /// own in `OWN_FUNCTIONS`), and every one of Lorefile's own is registered (`rows`, which a
    /// check rewrites before it runs, is the one that needs no registration).
    #[test]
    fn every_registered_rule_function_is_listed() {
        let src = include_str!("rules.rs");
        let re = regex::Regex::new(r#"add_function\("(\w+)""#).unwrap();
        let registered: BTreeSet<String> = re.captures_iter(src).map(|c| c[1].to_string()).collect();
        for f in &registered {
            assert!(crate::rules::KNOWN_FUNCTIONS.contains(&f.as_str()) && crate::rules::OWN_FUNCTIONS.contains(&f.as_str()), "the evaluator registers `{}()`, which KNOWN_FUNCTIONS and OWN_FUNCTIONS don't list", f);
        }
        let mut own: BTreeSet<String> = crate::rules::OWN_FUNCTIONS.iter().map(|f| f.to_string()).collect();
        own.remove("rows");
        assert_eq!(own, registered, "OWN_FUNCTIONS and the functions the evaluator registers differ");
        for f in crate::rules::OWN_FUNCTIONS {
            assert!(crate::rules::KNOWN_FUNCTIONS.contains(&f), "{} is Lorefile's own and not a known function", f);
        }
    }

    /// The closed word sets the list prints are the ones the code checks: each word is taken, and
    /// a word not in the set is refused or warned about.
    #[test]
    fn the_listed_words_are_the_ones_the_code_checks() {
        use crate::schema::*;
        let base = "name: w\nversion: 0.1.0\nformat: 4\n";
        let check = |files: &[(&str, String)]| -> Vec<String> {
            let dir = std::env::temp_dir().join(format!("lorefile-words-{}-{}", std::process::id(), files.len() + files.iter().map(|f| f.1.len()).sum::<usize>()));
            let _ = std::fs::remove_dir_all(&dir);
            for (rel, text) in files {
                let p = dir.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            let (_, report) = crate::load_ontology(&dir).unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            report.diags.iter().map(|d| format!("{} {}", d.code, d.message)).collect()
        };
        let function = |kind: &str| check(&[("ontology.yaml", base.into()), ("functions.yaml", format!("function: f\ndescription: F.\nruns: {{ kind: {}, url: https://example.test, server: s, tool: t }}\n", kind))]);
        for w in RUNS_KINDS {
            assert!(!function(w).iter().any(|d| d.contains("runs.kind")), "{}: {:?}", w, function(w));
        }
        assert!(function("grpc").iter().any(|d| d.starts_with("E014") && d.contains("runs.kind")));
        let op = |w: &str| check(&[("ontology.yaml", base.into()), ("metrics.yaml", format!("metrics:\n  - {{ metric: a, description: A. }}\n  - {{ metric: b, description: B. }}\n  - {{ metric: c, description: C., derived: {{ op: {}, from: [a, b] }} }}\n", w))]);
        for w in DERIVED_OPS {
            assert!(!op(w).iter().any(|d| d.contains("derived.op")), "{}: {:?}", w, op(w));
        }
        assert!(op("average").iter().any(|d| d.starts_with("E033") && d.contains("derived.op")));
        let link = |w: &str| check(&[("ontology.yaml", base.into()), ("types.yaml", format!("types:\n  - {{ type: A, description: A., properties: {{ id: {{ type: string, key: true, description: I. }} }}, relationships: {{ to_b: {{ to: B, cardinality: many-to-one, description: L., resolved: {} }} }} }}\n  - {{ type: B, description: B., properties: {{ id: {{ type: string, key: true, description: I. }} }} }}\n", w))]);
        for w in RESOLVED_WORDS {
            assert!(!link(w).iter().any(|d| d.contains("resolved:")), "{}: {:?}", w, link(w));
        }
        assert!(link("there").iter().any(|d| d.starts_with("W149") && d.contains("resolved: there")));
        let status = |w: &str| crate::decisions::problems(&serde_yaml::from_str::<Decision>(&format!("{{ by: Ops lead, at: 2026-11-01, statement: Agreed., status: {} }}", w)).unwrap());
        for w in DECISION_STATUS {
            assert!(!status(w).iter().any(|p| p.contains("status:")), "{}: {:?}", w, status(w));
        }
        assert!(status("maybe").iter().any(|p| p.contains("status: maybe")));
        assert!(ROWS_WORDS.iter().all(|w| TypeDef { rows: Some(w.to_string()), ..Default::default() }.rows_are_kinds()));
    }

    #[test]
    fn every_parsed_struct_is_listed() {
        let src = include_str!("schema.rs");
        let defs: BTreeSet<String> = schema()["$defs"].as_object().unwrap().keys().cloned().collect();
        let re = regex::Regex::new(r"(?m)^#\[derive\(([^)]*)\)\]\n((?:#\[[^\n]*\]\n)*)pub (?:struct|enum) (\w+)").unwrap();
        let mut seen = 0;
        for c in re.captures_iter(src) {
            if !c[1].contains("Deserialize") {
                continue;
            }
            seen += 1;
            let name = &c[3];
            if INTERNAL.contains(&name) {
                continue;
            }
            let inline = c[2].contains("schemars(inline)");
            assert!(c[2].contains("derive(schemars::JsonSchema)"), "{} derives Deserialize and not the schema: add #[cfg_attr(test, derive(schemars::JsonSchema))]", name);
            assert!(inline || defs.contains(name), "{} is parsed but no kind of file reaches it", name);
        }
        assert!(seen > 50, "the scan found only {} structs", seen);
    }

    /// N5: every key line of the format's list is used by the everything fixture, and every kind
    /// of file is there. A new key can't arrive without its example.
    #[test]
    fn the_fixture_uses_every_line() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/format{}-everything", FORMAT));
        let (used, kinds) = used_by(&dir);
        let mut unused: Vec<String> = Vec::new();
        for l in format_lines() {
            let path = l.split_whitespace().next().unwrap_or("").to_string();
            if l.starts_with("rule ") || l.starts_with("word ") || path == "file" {
                continue;
            }
            // the fixture turns on no preview: every real binary reads it, and a preview may change
            // or be withdrawn in any 0.4.x release (rule 4)
            if path == "ontology.preview" && !crate::preview::HAS_TEST_PREVIEW {
                continue;
            }
            if !used.contains(&path) {
                unused.push(l);
            }
        }
        assert!(unused.is_empty(), "tests/fixtures/format{}-everything uses none of these lines of the format; add an example of each:\n{}", FORMAT, unused.join("\n"));
        // the kinds of file: `areas` is the manifest under another name, and one space has one manifest
        let missing: Vec<String> = file_kinds().into_iter().filter(|k| !kinds.contains(k) && k != "areas").collect();
        assert!(missing.is_empty(), "no file of these kinds in the fixture: {:?}", missing);
    }

    /// Format 5's keys that nothing reads yet (build step 4): parsed and kept, no check, answer or
    /// screen uses them. Each build step that wired a key took it off; empty since steps 8 and 9
    /// (callers, approvals by input, private), and `every_key_has_a_reader` holds it so (step 15).
    const NOT_READ_YET: &[&str] = &[];

    /// Every key `NOT_READ_YET` names is a line of the format (a key wired and renamed can't stay on
    /// the list unseen).
    #[test]
    fn no_key_without_a_reader() {
        let lines: BTreeSet<String> = format_lines().iter().map(|l| l.split_whitespace().next().unwrap_or("").to_string()).collect();
        let stale: Vec<&&str> = NOT_READ_YET.iter().filter(|k| !lines.contains(**k)).collect();
        assert!(stale.is_empty(), "NOT_READ_YET names keys the format doesn't have: {:?}", stale);
    }

    /// At the release candidate every key has a reader (format 5 spec, step 15).
    #[test]
    fn every_key_has_a_reader() {
        let left: Vec<&&str> = NOT_READ_YET.iter().collect();
        assert!(left.is_empty(), "keys nothing reads yet: {:?}", left);
    }

    /// The 0.4.37 review (engineer note): an MCP source's settings on `add_source` and `set_source_info` are
    /// experimental, as the spec says, though their ops are stable; each is a field its op takes.
    #[test]
    fn an_experimental_field_of_a_stable_op_is_marked() {
        let table = crate::patch::op_table();
        let lines = mcp_lines();
        for (op, f) in crate::patch::EXPERIMENTAL_FIELDS {
            assert!(table.iter().any(|(o, _, takes, lvl)| *o == op && *lvl == "stable" && takes.contains(&f)), "{}.{}", op, f);
            assert!(lines.iter().any(|l| l.starts_with(&format!("propose_patch op {}.{} ", op, f)) && l.ends_with("[experimental] a value")), "{}.{}", op, f);
        }
        assert!(lines.iter().any(|l| l.starts_with("propose_patch op add_source.url ") && l.ends_with(" a value") && !l.contains("[experimental]")), "a website's `url` stays stable");
    }

    #[test]
    fn the_mcp_cli_and_codes_lists_equal_the_code() {
        same_as_checked_in(
            "mcp.txt",
            &list_file("Every MCP tool with its level, its arguments, the keys a save's answer adds that may change, and every propose_patch op with its fields, as they stand. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nWithin 0.4.x a stable line is never removed, retyped or made required (STABILITY.md); [experimental] marks what may change.", &mcp_lines()),
            "An MCP tool or argument changed. An addition, or a change to an experimental line, is allowed; regenerate the list so the change shows in review, and say it in the CHANGELOG. A stable line may not go within 0.4.x.",
        );
        #[cfg(feature = "cli")]
        same_as_checked_in(
            "cli.txt",
            &list_file("Every CLI command and flag, as they stand. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nWithin 0.4.x a stable command stays (STABILITY.md); this list makes every change show in review.", &cli_lines()),
            "A CLI command or flag changed. An addition is allowed; regenerate the list so the change shows in review, and say it in the CHANGELOG. A stable command may not go within 0.4.x.",
        );
        same_as_checked_in(
            "codes.txt",
            &list_file("Every E and W code Lorefile gives. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nA code is never removed or used for something else; E036 to E038 and W153 to W157 are kept for format 5.", &code_lines()),
            "The codes changed. A code is never removed or reused: a new one needs a row in the README's code table.",
        );
        // the kinds of source Lorefile knows by name (0.3.6 review, D1): not part of the file format, and
        // the list may grow, but each new one is a visible, intended addition
        let mut kinds: Vec<String> = crate::sources::KNOWN_KINDS.iter().map(|k| k.to_string()).collect();
        kinds.sort();
        same_as_checked_in(
            "source-kinds.txt",
            &list_file("The kinds of source Lorefile knows by name (`source.kind`), as they stand. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nNot part of the file format (STABILITY.md): a source's kind is read as written, and an older copy keeps a kind it doesn't know with W138 and never refuses it.\nThe list may grow; this file makes each new kind show in review.", &kinds),
            "A source kind Lorefile knows by name was added or removed. That is allowed (it is not part of the format); regenerate the list so it shows in review, and say it in the CHANGELOG.",
        );
        // the kinds of a decision's source Lorefile knows by name (format 5 spec, amendment M5): like a
        // source's kind, not part of the file format, and the list may grow in a 0.4.x release
        let mut kinds: Vec<String> = crate::schema::DECISION_SOURCES.iter().map(|k| k.to_string()).collect();
        kinds.sort();
        same_as_checked_in(
            "decision-source-kinds.txt",
            &list_file("The kinds of a decision's source Lorefile knows by name (`source.kind` on a decision, a skip or a waiver), as they stand. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nNot part of the file format (STABILITY.md): another word is kept as written with W139, and an older copy keeps a kind it doesn't know the same way and never refuses it.\nThe list may grow in a 0.4.x release; this file makes each new kind show in review.", &kinds),
            "A decision source kind Lorefile knows by name was added or removed. That is allowed (it is not part of the format); regenerate the list so it shows in review, and say it in the CHANGELOG.",
        );
        same_as_checked_in(
            "previews.txt",
            &list_file("Every preview this Lorefile has: name@revision, what it adds, when it arrived and where it stands. Generated by `LOREFILE_BLESS=1 cargo test surface`.\nA preview is opt-in and may change or be withdrawn in any 0.4.x release (STABILITY.md); none ships in 0.4.0. The test-only ones (`test-…`) are left out.", &preview_lines()),
            "A preview was added, replaced, withdrawn or made stable. Regenerate the list so it shows in review, and say it in the CHANGELOG.",
        );
    }

    /// Every code the code gives is one `review.rs` turns back into a diagnostic, and one the
    /// README's table explains (a row may give a range, `E005–E007`).
    #[test]
    fn every_code_is_known_to_review_and_the_readme() {
        let readme = include_str!("../README.md");
        let table = &readme[readme.find("## Validation codes").expect("the README's code table")..];
        let mut rows: BTreeSet<String> = BTreeSet::new();
        let re = regex::Regex::new(r"(?m)^\| ([EW])([0-9]{3})(?:–[EW]?([0-9]{3}))? \|").unwrap();
        for c in re.captures_iter(table) {
            let from: u32 = c[2].parse().unwrap();
            let to: u32 = c.get(3).map(|m| m.as_str().parse().unwrap()).unwrap_or(from);
            for n in from..=to {
                rows.insert(format!("{}{:03}", &c[1], n));
            }
        }
        for code in code_lines() {
            assert!(crate::review::known_code(&code), "{} is not in review.rs's CODES", code);
            assert!(rows.contains(&code), "{} has no row in the README's code table", code);
        }
    }

    /// Switched on by the 0.4.0 commit, which writes `stability/mcp-0.4.txt`: until then there is no baseline.
    #[test]
    fn nothing_stable_is_lost() {
        let fmt = |l: &str, w: &str| format!("{:<width$} {}", l, w, width = MCP_KEY);
        let base = vec![fmt("validate", "reads only"), fmt("validate action", "text, required"), fmt("list kind", "one of: entity, link")];
        assert!(lost(&base, &base).is_empty());
        assert_eq!(lost(&base, &[fmt("validate", "reads only"), fmt("list kind", "one of: entity, link")]), ["validate action is gone"]);
        assert_eq!(lost(&base, &[fmt("validate", "reads only"), fmt("validate action", "text, required"), fmt("list kind", "one of: entity")]), ["list kind lost [\"link\"]"]);
        assert_eq!(lost(&base, &[fmt("validate", "reads only"), fmt("validate action", "text, required"), fmt("validate space", "text, required"), fmt("list kind", "one of: entity, link")]), ["validate space is a new required argument of validate"]);
        // what may change within 0.4.x: an experimental tool, an argument or op marked so
        let base = vec![fmt("validate", "stable, reads only"), fmt("query", "experimental, reads only"), fmt("query sql", "text, required"), fmt("summary task", "[experimental] text"), fmt("propose_patch op set_extra", "an op"), fmt("propose_patch op set_extra.key", "a value, required"), fmt("propose_patch op add_site_note", "[experimental] an op")];
        assert!(lost(&base, &[fmt("validate", "stable, reads only"), fmt("propose_patch op set_extra", "an op"), fmt("propose_patch op set_extra.key", "a value, required")]).is_empty(), "the experimental lines may go");
        assert_eq!(lost(&base, &[fmt("validate", "stable, reads only"), fmt("propose_patch op set_extra", "an op")]), ["propose_patch op set_extra.key is gone"]);
        assert_eq!(lost(&base, &[fmt("validate", "stable, reads only"), fmt("propose_patch op set_extra", "an op"), fmt("propose_patch op set_extra.key", "a value, required"), fmt("propose_patch op set_extra.scope", "a value, required")]), ["propose_patch op set_extra.scope is a new required argument of propose_patch"]);
        assert!(lost(&base, &[fmt("validate", "stable, reads only"), fmt("propose_patch op set_extra", "an op"), fmt("propose_patch op set_extra.key", "a value, required"), fmt("propose_patch op set_more", "an op"), fmt("propose_patch op set_more.what", "a value, required")]).is_empty(), "a new op may need fields");
        let Ok(baseline) = std::fs::read_to_string(stability("mcp-0.4.txt")) else { return };
        let baseline: Vec<String> = baseline.lines().map(String::from).collect();
        let gone = lost(&baseline, &mcp_lines());
        assert!(gone.is_empty(), "a stable MCP tool lost something since 0.4.0:\n{}", gone.join("\n"));
    }

    /// The tools STABILITY.md calls stable are exactly the stable tools in the level table.
    #[test]
    fn stability_md_names_the_stable_tools() {
        let text = include_str!("../STABILITY.md");
        let stable = &text[text.find("## Stable").expect("a Stable section")..];
        let block = &stable[stable.find("MCP tools").expect("an MCP tools list")..];
        let names: BTreeSet<String> = block.lines().skip(1).take_while(|l| !l.trim().is_empty()).flat_map(|l| l.split(',')).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
        let table: BTreeSet<String> = crate::mcp::STABLE_TOOLS.iter().map(|t| t.to_string()).collect();
        assert_eq!(names, table, "STABILITY.md's stable MCP tools and mcp::STABLE_TOOLS differ");
    }

    /// Every tool has a level, the stable ones exist, every experimental tool says so first in its
    /// description, and the op table names exactly the ops `propose_patch` takes.
    #[test]
    fn every_tool_has_a_level_and_every_op_is_in_the_table() {
        let mut tools: Vec<Json> = crate::mcp::tool_definitions().as_array().cloned().unwrap_or_default();
        tools.push(crate::mcp::spaces_tool());
        tools.push(crate::mcp::make_space_tool(&crate::mcp::MayMake::Now));
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for s in crate::mcp::STABLE_TOOLS {
            assert!(names.contains(&s), "STABLE_TOOLS names {}, which is no tool", s);
        }
        for t in &tools {
            let lvl = t["_meta"]["lorefile/level"].as_str().unwrap_or("");
            assert!(lvl == "stable" || lvl == "experimental", "{}: {:?}", t["name"], lvl);
            let experimental_first = t["description"].as_str().unwrap_or("").starts_with("[experimental]");
            assert_eq!(lvl == "experimental", experimental_first, "{}", t["name"]);
        }
        let patch = tools.iter().find(|t| t["name"] == "propose_patch").unwrap();
        let listed: Vec<&str> = patch["inputSchema"]["properties"]["op"]["enum"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        let table: Vec<&str> = crate::patch::op_table().iter().map(|o| o.0).collect();
        assert_eq!(listed, table);
        let words = patch["description"].as_str().unwrap();
        for (op, _, _, level) in crate::patch::op_table() {
            assert!(words.contains(&format!("{} {{", op)), "propose_patch's description doesn't explain {}", op);
            // a stable op is never called experimental where agents read it (amendment M8)
            if level == "stable" {
                assert!(!words.contains(&format!("[experimental] {} {{", op)), "propose_patch's description calls the stable op {} experimental", op);
            }
        }
        assert!(!words.contains("[experimental]") || crate::patch::EXPERIMENTAL_OPS.iter().any(|op| words.contains(&format!("[experimental] {} {{", op))), "propose_patch's description says [experimental] of something stable");
    }

    /// The format moves only with the version's first non-zero part (semver's breaking part): the
    /// line in Cargo.toml (`0.4`) names schema::FORMAT (5).
    #[test]
    fn format_follows_the_line() {
        let line = crate::schema::release_line(env!("CARGO_PKG_VERSION"));
        let want = FORMAT_OF_LINE.iter().find(|(l, _)| *l == line).map(|(_, f)| *f);
        assert_eq!(want, Some(FORMAT), "Lorefile {} is line {}, whose format is {:?}; schema::FORMAT says {}", env!("CARGO_PKG_VERSION"), line, want, FORMAT);
        #[cfg(feature = "rdf")]
        assert_eq!(crate::rdf::FORMAT_VERSION, FORMAT as i64, "the Turtle export's formatVersion is not schema::FORMAT");
    }
}

// ---------------- the library's public API (stability/api.txt) ----------------

/// Every public item of the library, one sorted line each, read from `src/api.rs` (which holds the
/// whole API by rule; `api_exports_only_the_api` checks `src/lib.rs`): constants, structs with
/// their derives and `[non_exhaustive]`, public fields, enums and their cases, public functions
/// with their signatures, `cfg(feature = ..)` on an item compiled only with a feature, and trait
/// impls. A function, struct or enum whose docs start with `\[experimental\]` has the mark
/// `[experimental]` at the end of its line, and so does each field or case of an experimental
/// struct or enum. Docs write the mark escaped, so rustdoc doesn't take it for a link, and only
/// that form marks an item.
pub fn api_lines() -> Vec<String> {
    api_lines_of(include_str!("api.rs"))
}

/// `api_lines` over any text of `src/api.rs`: what the guard's own tests feed it.
fn api_lines_of(src: &str) -> Vec<String> {
    use quote::ToTokens;
    let file = syn::parse_file(src).expect("src/api.rs parses");
    // `#[cfg_attr(.., serde(rename = ..))]` changes what an answer serializes to behind the list's
    // back: never in src/api.rs
    struct CfgAttr(Vec<String>);
    impl<'a> syn::visit::Visit<'a> for CfgAttr {
        fn visit_attribute(&mut self, a: &'a syn::Attribute) {
            if a.path().is_ident("cfg_attr") {
                self.0.push(tidy_tokens(&a.meta.to_token_stream().to_string()));
            }
        }
    }
    let mut cfg_attrs = CfgAttr(Vec::new());
    syn::visit::Visit::visit_file(&mut cfg_attrs, &file);
    assert!(cfg_attrs.0.is_empty(), "src/api.rs: `#[{}]` may change an item the API list can't see; write the attribute out", cfg_attrs.0.join("], #["));
    let public = |v: &syn::Visibility| matches!(v, syn::Visibility::Public(_));
    let tidy = |t: &dyn ToTokens| tidy_tokens(&t.to_token_stream().to_string());
    // what an item's `#[serde(..)]` says, as written: a renamed field or case, `rename_all`, a
    // field left out when empty. It is the JSON an answer serializes to, so it is on the item's line.
    let serde_of = |attrs: &[syn::Attribute]| -> String {
        let said: Vec<String> = attrs.iter().filter(|a| a.path().is_ident("serde")).map(|a| tidy(&a.meta).replacen("serde (", "serde(", 1)).collect();
        if said.is_empty() {
            String::new()
        } else {
            format!("; {}", said.join("; "))
        }
    };
    let header = |attrs: &[syn::Attribute]| -> String {
        let mut derives: Vec<String> = Vec::new();
        let mut closed_off = false;
        for a in attrs {
            if a.path().is_ident("non_exhaustive") {
                closed_off = true;
            }
            if a.path().is_ident("derive") {
                let _ = a.parse_nested_meta(|m| {
                    derives.push(tidy(&m.path));
                    Ok(())
                });
            }
        }
        derives.sort();
        format!("{}{}{}", if closed_off { " [non_exhaustive]" } else { "" }, if derives.is_empty() { String::new() } else { format!(" {}", derives.join(", ")) }, serde_of(attrs))
    };
    // an item compiled only with a feature says so on its line (`cfg(feature = "serve")`, #38): the
    // list holds every item whatever the build
    let cfg_of = |attrs: &[syn::Attribute]| -> String {
        attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| format!(" {}", tidy(&a.meta).replacen("cfg (", "cfg(", 1).replace(" = ", "=").replace('=', " = "))).collect()
    };
    // the mark at the end of an experimental item's line (and of each field or case of one); docs
    // write it `\[experimental\]`, so rustdoc doesn't take it for a link
    let experimental = |attrs: &[syn::Attribute]| if doc_of(attrs).starts_with("\\[experimental\\]") { "   [experimental]" } else { "" };
    // a function's signature as the list writes it: `mut self` is the function's own business
    let sig_of = |sig: &syn::Signature| -> String {
        let s = tidy(sig);
        s.strip_prefix("fn ").unwrap_or(&s).replacen(" (", "(", 1).replace("(mut self", "(self")
    };
    let mut out = Vec::new();
    for item in &file.items {
        match item {
            syn::Item::Const(c) if public(&c.vis) => out.push(format!("const {}: {}", c.ident, tidy(&c.ty))),
            syn::Item::Static(st) if public(&st.vis) => out.push(format!("static {}{}: {}", if matches!(st.mutability, syn::StaticMutability::Mut(_)) { "mut " } else { "" }, st.ident, tidy(&st.ty))),
            syn::Item::Type(t) if public(&t.vis) => out.push(format!("type {}{} = {}", t.ident, tidy(&t.generics), tidy(&t.ty))),
            syn::Item::Fn(f) if public(&f.vis) => out.push(format!("fn {}{}{}", sig_of(&f.sig), cfg_of(&f.attrs), experimental(&f.attrs))),
            syn::Item::Struct(s) if public(&s.vis) => {
                let head = header(&s.attrs);
                let mark = experimental(&s.attrs);
                out.push(format!("struct {}{}{}{}", s.ident, head, cfg_of(&s.attrs), mark));
                // a private field of an answer that serializes is in its JSON all the same
                let serialized = head.split("; ").next().unwrap_or("").split([',', ' ']).any(|d| d == "Serialize");
                for f in s.fields.iter().filter(|f| public(&f.vis) || serialized) {
                    out.push(format!("struct {}.{}: {}{}{}{}", s.ident, f.ident.as_ref().map(|i| i.to_string()).unwrap_or_default(), tidy(&f.ty), serde_of(&f.attrs), if public(&f.vis) { "" } else { "   [serialized, not public]" }, mark));
                }
            }
            syn::Item::Enum(e) if public(&e.vis) => {
                let mark = experimental(&e.attrs);
                out.push(format!("enum {}{}{}", e.ident, header(&e.attrs), mark));
                for v in &e.variants {
                    // a case with named fields says them `{ name: Type }`, a tuple case its types `(Type)`
                    let shown = match &v.fields {
                        syn::Fields::Unnamed(u) => format!("({})", u.unnamed.iter().map(|f| format!("{}{}", tidy(&f.ty), serde_of(&f.attrs))).collect::<Vec<_>>().join(", ")),
                        fields if fields.is_empty() => String::new(),
                        fields => format!(" {{ {} }}", fields.iter().map(|f| format!("{}: {}{}", f.ident.as_ref().map(|i| i.to_string()).unwrap_or_default(), tidy(&f.ty), serde_of(&f.attrs))).collect::<Vec<_>>().join(", ")),
                    };
                    out.push(format!("enum {}::{}{}{}{}", e.ident, v.ident, shown, serde_of(&v.attrs), mark));
                }
            }
            syn::Item::Trait(t) if public(&t.vis) => {
                // an experimental trait (#72's `Store`) marks its line and each of its items, as an
                // experimental struct marks its fields
                let mark = experimental(&t.attrs);
                out.push(format!("trait {}{}{}", t.ident, if t.supertraits.is_empty() { String::new() } else { format!(": {}", tidy(&t.supertraits)) }, mark));
                for it in &t.items {
                    match it {
                        syn::TraitItem::Fn(f) => out.push(format!("fn {}::{}{}", t.ident, sig_of(&f.sig), mark)),
                        syn::TraitItem::Const(c) => out.push(format!("const {}::{}: {}{}", t.ident, c.ident, tidy(&c.ty), mark)),
                        syn::TraitItem::Type(ty) => out.push(format!("type {}::{}{}", t.ident, ty.ident, mark)),
                        other => panic!("src/api.rs: trait {} has an item the API list can't say: {}", t.ident, tidy(other)),
                    }
                }
            }
            syn::Item::Impl(i) => {
                let ty = tidy(&i.self_ty);
                let cfg = cfg_of(&i.attrs);
                if let Some((_, tr, _)) = &i.trait_ {
                    out.push(format!("impl {} for {}{}", tidy(tr), ty, cfg));
                    continue;
                }
                for it in &i.items {
                    match it {
                        syn::ImplItem::Fn(f) if public(&f.vis) => out.push(format!("fn {}::{}{}{}", ty, sig_of(&f.sig), cfg, experimental(&f.attrs))),
                        syn::ImplItem::Const(c) if public(&c.vis) => out.push(format!("const {}::{}: {}", ty, c.ident, tidy(&c.ty))),
                        syn::ImplItem::Type(t) if public(&t.vis) => panic!("src/api.rs: `pub type {}::{}` in an inherent impl: the API list can't say it", ty, t.ident),
                        _ => {}
                    }
                }
            }
            // `pub use` would make another module's item public with no line here, `pub mod` its
            // whole inside, an exported macro a name the list never sees: never in src/api.rs
            syn::Item::Use(u) if public(&u.vis) => panic!("src/api.rs: `pub use {}` exports an item defined elsewhere; define it in src/api.rs so the API list shows it", tidy(&u.tree)),
            syn::Item::Mod(m) if public(&m.vis) => panic!("src/api.rs: `pub mod {}` makes the module's insides public; the API is src/api.rs's own items", m.ident),
            // a macro call (`sneak!();`) may expand to a public item the list never sees
            syn::Item::Macro(m) => panic!("src/api.rs: a macro at the top level (`{}!`) may make an item the API list can't see; write the item out", tidy(&m.mac.path)),
            syn::Item::Union(u) if public(&u.vis) => panic!("src/api.rs: `pub union {}`: the API list can't say it", u.ident),
            syn::Item::ExternCrate(x) if public(&x.vis) => panic!("src/api.rs: `pub extern crate {}`: the API list can't say it", x.ident),
            syn::Item::TraitAlias(t) if public(&t.vis) => panic!("src/api.rs: `pub trait {} = ..`: the API list can't say it", t.ident),
            syn::Item::ForeignMod(_) | syn::Item::Verbatim(_) => panic!("src/api.rs: an item the API list can't read: {}", tidy(item)),
            _ => {}
        }
    }
    out.sort();
    out
}

/// A token stream's text as Rust is written: `& self , x : Option < T >` → `&self, x: Option<T>`.
fn tidy_tokens(s: &str) -> String {
    let mut t = s.to_string();
    for (from, to) in [(" ,", ","), (" :: ", "::"), (":: ", "::"), (" ::", "::"), ("& ", "&"), ("( ", "("), (" )", ")"), ("[ ", "["), (" ]", "]"), (" <", "<"), ("< ", "<"), (" >", ">"), (" ;", ";"), (" :", ":"), ("' ", "'"), ("# ", "#"), (" .", "."), (". ", ".")] {
        while t.contains(from) {
            t = t.replace(from, to);
        }
    }
    // `->` lost the space before it above
    t.replace(")->", ") ->")
}

/// An item's doc comment, its lines joined.
fn doc_of(attrs: &[syn::Attribute]) -> String {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value().trim().to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a later list loses against the 0.4 baseline (STABILITY.md, rule 11): a line gone or
/// changed (a field's type, a function's signature, a case's fields), a derive dropped,
/// `[non_exhaustive]` added, or a new case of an enum that was closed. A new item is not lost.
/// A line marked `[experimental]` may change.
pub fn api_lost(baseline: &[String], now: &[String]) -> Vec<String> {
    let lines = |ls: &[String]| -> Vec<String> { ls.iter().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).cloned().collect() };
    let (was, is) = (lines(baseline), lines(now));
    // `struct X [non_exhaustive] A, B; serde(..)` → (X, closed off, derives, what serde says)
    let head = |l: &str| -> Option<(String, bool, BTreeSet<String>, String)> {
        let l = l.trim_end_matches("   [experimental]");
        let rest = l.strip_prefix("struct ").or_else(|| l.strip_prefix("enum "))?;
        let (name, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        if name.contains('.') || name.contains("::") {
            return None;
        }
        let name = name.trim_end_matches(';');
        let (tail, serde) = match tail.split_once("; ") {
            Some((t, s)) => (t, s.to_string()),
            None if rest.starts_with(&format!("{}; ", name)) => ("", rest[name.len() + 2..].to_string()),
            None => (tail, String::new()),
        };
        let closed_off = tail.starts_with("[non_exhaustive]");
        let derives = tail.trim_start_matches("[non_exhaustive]").split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
        Some((format!("{} {}", l.split(' ').next().unwrap_or(""), name), closed_off, derives, serde))
    };
    let mut out = Vec::new();
    for l in was.iter().filter(|l| !l.ends_with("[experimental]")) {
        if is.contains(l) {
            continue;
        }
        match head(l) {
            Some((name, closed_off, derives, serde)) => match is.iter().filter_map(|n| head(n)).find(|(n, ..)| *n == name) {
                None => out.push(format!("{} is gone", name)),
                Some((_, now_closed_off, now_derives, now_serde)) => {
                    if now_closed_off && !closed_off {
                        out.push(format!("{} became [non_exhaustive]", name));
                    }
                    let dropped: Vec<&String> = derives.difference(&now_derives).collect();
                    if !dropped.is_empty() {
                        out.push(format!("{} no longer derives {:?}", name, dropped));
                    }
                    if now_serde != serde {
                        out.push(format!("{} serializes differently: `{}` was `{}`", name, now_serde, serde));
                    }
                }
            },
            None => out.push(format!("`{}` is gone or changed", l)),
        }
    }
    // a new case of an enum the baseline had closed (a caller's `match` stops compiling)
    for l in is.iter().filter(|l| !was.contains(l) && !l.ends_with("[experimental]")) {
        let Some((en, _)) = l.strip_prefix("enum ").and_then(|r| r.split_once("::")) else { continue };
        if was.iter().filter_map(|w| head(w)).any(|(n, closed_off, ..)| n == format!("enum {}", en) && !closed_off) {
            out.push(format!("`{}` is a new case of the closed enum {}", l, en));
        }
    }
    out
}

#[cfg(test)]
mod api_tests {
    use super::*;

    /// The Python and Node packages carry the program too: what it can do by default, `npx lorefile` and `pip install
    /// lorefile` can. (Their own lists of features are easily forgotten when the program gets a new one.)
    #[test]
    fn the_python_and_node_packages_have_the_programs_own_features() {
        let defaults = |at: &str| -> Vec<String> {
            let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(at)).unwrap();
            let line = text.lines().find(|l| l.starts_with("default = [")).unwrap_or_else(|| panic!("{}: no default features", at));
            line.split('"').skip(1).step_by(2).map(str::to_string).filter(|f| f != "cli").collect()
        };
        let ours = defaults("Cargo.toml");
        assert!(ours.contains(&"team-tools".to_string()), "{:?}", ours);
        for package in ["bindings/python/Cargo.toml", "bindings/node/Cargo.toml"] {
            assert_eq!(defaults(package), ours, "{}", package);
        }
    }

    /// The combined 0.4.2 (eng S7.5): lanes A and C wrote the experimental mark two ways. Only
    /// `\[experimental\]` marks an item, so a doc in `src/api.rs` that starts with the unescaped
    /// form would make an experimental item stable without a word: none does, and the guard's
    /// reading of the unescaped form marks nothing.
    #[test]
    fn the_experimental_mark_is_written_one_way() {
        let unescaped: Vec<&str> = include_str!("api.rs").lines().filter(|l| l.trim_start().starts_with("/// [experimental]")).collect();
        assert!(unescaped.is_empty(), "write it `/// \\[experimental\\]`: {:?}", unescaped);
        assert_eq!(api_lines_of("/// [experimental] Not marked.\npub fn f() {}\n"), ["fn f()"]);
        assert_eq!(api_lines_of("/// \\[experimental\\] Marked.\npub fn f() {}\n"), ["fn f()   [experimental]"]);
        // a trait's mark goes on its line and each of its items' (#72)
        assert_eq!(api_lines_of("/// \\[experimental\\] Marked.\npub trait T: Send {\n    fn a(&self) -> u8;\n}\n"), ["fn T::a(&self) -> u8   [experimental]", "trait T: Send   [experimental]"]);
        assert_eq!(api_lines_of("/// Stable.\npub trait T {\n    fn a(&self);\n}\n"), ["fn T::a(&self)", "trait T"]);
    }

    /// What a text of `src/lib.rs` makes public, by any kind of item: a `pub use`'s path, `fn name`
    /// for a `#[doc(hidden)]` function (`(not #[doc(hidden)])` when it isn't), and the kind and
    /// name of anything else (`mod areas`, `struct X`). `pub(crate)` is not public; `pub(super)`
    /// is counted, to be safe; an exported macro is `macro`.
    fn lib_public(src: &str) -> Vec<String> {
        use quote::ToTokens;
        let file = syn::parse_file(src).expect("src/lib.rs parses");
        let open = |v: &syn::Visibility| match v {
            syn::Visibility::Public(_) => true,
            syn::Visibility::Restricted(r) => !r.path.is_ident("crate"),
            syn::Visibility::Inherited => false,
        };
        let mut out = Vec::new();
        for item in &file.items {
            let (vis, said) = match item {
                syn::Item::Use(u) => (&u.vis, tidy_tokens(&u.tree.to_token_stream().to_string())),
                syn::Item::Fn(f) => {
                    let hidden = f.attrs.iter().any(|a| a.path().is_ident("doc") && a.meta.to_token_stream().to_string().contains("hidden"));
                    (&f.vis, format!("fn {}{}", f.sig.ident, if hidden { "" } else { " (not #[doc(hidden)])" }))
                }
                syn::Item::Mod(m) => (&m.vis, format!("mod {}", m.ident)),
                syn::Item::Struct(x) => (&x.vis, format!("struct {}", x.ident)),
                syn::Item::Enum(x) => (&x.vis, format!("enum {}", x.ident)),
                syn::Item::Union(x) => (&x.vis, format!("union {}", x.ident)),
                syn::Item::Const(x) => (&x.vis, format!("const {}", x.ident)),
                syn::Item::Static(x) => (&x.vis, format!("static {}", x.ident)),
                syn::Item::Type(x) => (&x.vis, format!("type {}", x.ident)),
                syn::Item::Trait(x) => (&x.vis, format!("trait {}", x.ident)),
                syn::Item::TraitAlias(x) => (&x.vis, format!("trait {}", x.ident)),
                syn::Item::ExternCrate(x) => (&x.vis, format!("extern crate {}", x.ident)),
                syn::Item::Macro(m) => {
                    if m.attrs.iter().any(|a| a.path().is_ident("macro_export")) {
                        out.push("macro".to_string());
                    }
                    continue;
                }
                _ => continue,
            };
            if open(vis) {
                out.push(said);
            }
        }
        out.sort();
        out
    }

    #[test]
    fn the_library_api_equals_the_checked_in_list() {
        let file = list_file(
            "The library's public API, as it stands. Generated from src/api.rs by `LOREFILE_BLESS=1 cargo test surface`.\nWithin 0.4.x a stable line is never removed or changed (STABILITY.md, rule 11): a release that must waits for 0.5.\nA new line is allowed; stability/api-0.4.txt is the list 0.4.1 shipped, and a test compares the two.",
            &api_lines(),
        );
        same_as_checked_in("api.txt", &file, "The library's public API changed. A new item is allowed: regenerate the list so it shows in review, and say it in the CHANGELOG. A line gone or changed waits for 0.5 (STABILITY.md, rule 11).");
    }

    /// From 0.4.1 on, no 0.4.x release loses or changes a stable line of the API it shipped.
    #[test]
    fn nothing_stable_in_the_library_is_lost_since_0_4_1() {
        let baseline: Vec<String> = std::fs::read_to_string(stability("api-0.4.txt")).expect("stability/api-0.4.txt, the list 0.4.1 shipped").lines().map(String::from).collect();
        let gone = api_lost(&baseline, &api_lines());
        assert!(gone.is_empty(), "the library's API lost something since 0.4.1 (STABILITY.md, rule 11):\n{}", gone.join("\n"));
        // what the comparison calls lost
        let l = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let base = l(&["enum Verdict Clone, Copy", "enum Verdict::Pass", "enum Error [non_exhaustive] Debug", "enum Error::Io { message: String }", "struct Check [non_exhaustive] Clone, Debug", "struct Check.verdict: Verdict", "fn Space::dir(&self) -> &std::path::Path", "fn SummaryAsk::task(self) -> SummaryAsk   [experimental]"]);
        assert!(api_lost(&base, &base).is_empty());
        let mut grown = base.clone();
        grown.extend(l(&["enum Error::Busy { message: String }", "struct Check.caller: Option<Caller>", "fn Space::search(&self, q: &str) -> Vec<String>", "struct Check [non_exhaustive] Clone, Debug, Serialize"]));
        grown.retain(|x| x != "struct Check [non_exhaustive] Clone, Debug" && !x.starts_with("fn SummaryAsk::task"));
        assert!(api_lost(&base, &grown).is_empty(), "{:?}", api_lost(&base, &grown));
        let mut broken = base.clone();
        broken.retain(|x| x != "struct Check.verdict: Verdict" && x != "fn Space::dir(&self) -> &std::path::Path" && x != "enum Verdict Clone, Copy");
        broken.extend(l(&["struct Check.verdict: String", "enum Verdict Copy", "enum Verdict::Maybe"]));
        let found = api_lost(&base, &broken);
        assert_eq!(found.len(), 4, "{:?}", found);
        assert!(found.iter().any(|f| f.contains("Check.verdict")) && found.iter().any(|f| f.contains("Space::dir")) && found.iter().any(|f| f.contains("no longer derives")) && found.iter().any(|f| f.contains("closed enum Verdict")), "{:?}", found);
    }

    /// `src/lib.rs` makes public only the API (`pub use api::*`) and the hidden doors for
    /// `src/main.rs` and the Python package's `lorefile` command; every module is private.
    #[test]
    fn api_exports_only_the_api() {
        assert_eq!(lib_public(include_str!("lib.rs")), ["api::*", "fn __cli_main", "fn __cli_main_from"]);
        // what it calls public, whatever the kind of item
        for (text, said) in [
            ("pub mod areas;", "mod areas"),
            ("pub use crate::spaces::Loaded;", "crate::spaces::Loaded"),
            ("pub struct X;", "struct X"),
            ("pub static N: u32 = 1;", "static N"),
            ("pub type T = u32;", "type T"),
            ("pub trait Tr {}", "trait Tr"),
            ("pub(super) fn f() {}", "fn f (not #[doc(hidden)])"),
            ("#[macro_export] macro_rules! m { () => {}; }", "macro"),
            ("pub fn shown() {}", "fn shown (not #[doc(hidden)])"),
        ] {
            assert!(lib_public(text).iter().any(|p| p == said), "{} -> {:?}", text, lib_public(text));
        }
        assert!(lib_public("pub(crate) fn f() {} pub(crate) use crate::x::Y; mod m; #[doc(hidden)] pub fn __cli_main() {}") == ["fn __cli_main"]);
    }

    /// Every type a public signature or field names is the library's own, from `std`, or
    /// `serde_json::Value`: no internal type (`pub` inside a private module) leaks out.
    #[test]
    fn no_internal_type_leaks_through_the_api() {
        use syn::visit::Visit;
        let file = syn::parse_file(include_str!("api.rs")).unwrap();
        let mut own: BTreeSet<String> = BTreeSet::new();
        for item in &file.items {
            match item {
                syn::Item::Struct(s) => drop(own.insert(s.ident.to_string())),
                syn::Item::Enum(e) => drop(own.insert(e.ident.to_string())),
                syn::Item::Trait(t) => drop(own.insert(t.ident.to_string())),
                syn::Item::Type(t) if matches!(t.vis, syn::Visibility::Public(_)) => drop(own.insert(t.ident.to_string())),
                _ => {}
            }
        }
        struct Names(Vec<String>);
        impl<'a> Visit<'a> for Names {
            fn visit_path(&mut self, p: &'a syn::Path) {
                self.0.push(p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::"));
                syn::visit::visit_path(self, p);
            }
        }
        let mut names = Names(Vec::new());
        let public = |v: &syn::Visibility| matches!(v, syn::Visibility::Public(_));
        for item in &file.items {
            match item {
                syn::Item::Const(c) if public(&c.vis) => names.visit_type(&c.ty),
                syn::Item::Static(st) if public(&st.vis) => names.visit_type(&st.ty),
                syn::Item::Type(t) if public(&t.vis) => names.visit_type(&t.ty),
                syn::Item::Fn(f) if public(&f.vis) => names.visit_signature(&f.sig),
                // a trait's signatures and supertraits, never a provided method's body (#72's `Store`)
                syn::Item::Trait(t) if public(&t.vis) => {
                    t.supertraits.iter().for_each(|b| names.visit_type_param_bound(b));
                    for it in &t.items {
                        if let syn::TraitItem::Fn(f) = it {
                            names.visit_signature(&f.sig);
                        }
                    }
                }
                syn::Item::Struct(s) if public(&s.vis) => s.fields.iter().filter(|f| public(&f.vis)).for_each(|f| names.visit_type(&f.ty)),
                syn::Item::Enum(e) if public(&e.vis) => e.variants.iter().flat_map(|v| v.fields.iter()).for_each(|f| names.visit_type(&f.ty)),
                syn::Item::Impl(i) => {
                    for it in &i.items {
                        if let syn::ImplItem::Fn(f) = it {
                            if public(&f.vis) {
                                names.visit_signature(&f.sig);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // std's own names, written without `std::` (`Arc`, `Fn`, `Send` and `Sync` are a callback's, #74;
        // `FnOnce` a store's lock release, #72)
        let builtin = ["String", "Vec", "Option", "Result", "bool", "u16", "u32", "u64", "i64", "usize", "str", "Self", "AsRef", "Into", "IntoIterator", "Iterator", "Arc", "Fn", "FnOnce", "Send", "Sync", "serde_json::Value"];
        let leaks: BTreeSet<String> = names.0.into_iter().filter(|n| !own.contains(n) && !builtin.contains(&n.as_str()) && !n.starts_with("std::")).collect();
        assert!(leaks.is_empty(), "a public signature or field in src/api.rs names a type that is not the library's own, std's or serde_json::Value: {:?}", leaks);
        // the list says it too: no `crate::` anywhere
        assert!(!api_lines().iter().any(|l| l.contains("crate::") || l.contains("anyhow") || l.contains("indexmap") || l.contains("serde_yaml")));
    }

    /// The guard sees every kind of public item, and a change in what an answer serializes to:
    /// each of these, added to src/api.rs, changes the list or stops it being made.
    #[test]
    fn the_api_list_sees_every_public_item_and_every_serde_name() {
        let src = include_str!("api.rs");
        let base = api_lines_of(src);
        // a new item shows as a new line
        for (added, line) in [
            ("pub fn unlisted_function() -> u32 { 1 }", "fn unlisted_function() -> u32"),
            ("pub type UnlistedAlias = Report;", "type UnlistedAlias = Report"),
            ("pub trait Unlisted { fn go(&self); }", "trait Unlisted"),
            ("pub static UNLISTED: u32 = 1;", "static UNLISTED: u32"),
            ("impl Space { pub const UNLISTED: u32 = 1; }", "const Space::UNLISTED: u32"),
        ] {
            let now = api_lines_of(&format!("{}\n{}\n", src, added));
            assert!(now.iter().any(|l| l == line), "{} -> no line {:?}", added, line);
            assert!(!base.iter().any(|l| l == line));
        }
        // an experimental struct or enum: its line and each of its field or case lines carry the
        // mark, and a later list may change or drop any of them
        let added = "/// \\[experimental\\] A thing being tried.\n#[derive(Debug, Clone, Serialize)]\n#[non_exhaustive]\npub struct Tried {\n    /// \\[experimental\\] One.\n    pub one: String,\n    two: u32,\n}\n/// \\[experimental\\] A choice being tried.\n#[derive(Debug, Clone, Copy)]\npub enum Pick {\n    /// A.\n    A,\n}\n";
        let now = api_lines_of(&format!("{}\n{}", src, added));
        let new: Vec<&String> = now.iter().filter(|l| !base.contains(l)).collect();
        assert_eq!(new, ["enum Pick Clone, Copy, Debug   [experimental]", "enum Pick::A   [experimental]", "struct Tried [non_exhaustive] Clone, Debug, Serialize   [experimental]", "struct Tried.one: String   [experimental]", "struct Tried.two: u32   [serialized, not public]   [experimental]"], "{:?}", new);
        let mut changed = now.clone();
        changed.retain(|l| !l.starts_with("struct Tried.one") && !l.starts_with("enum Pick "));
        changed.extend(["struct Tried.one: u64   [experimental]".to_string(), "enum Pick::B   [experimental]".to_string(), "enum Pick Clone, Debug   [experimental]".to_string()]);
        assert!(api_lost(&now, &changed).is_empty(), "an experimental line may change or go: {:?}", api_lost(&now, &changed));
        changed.retain(|l| !l.contains("Tried"));
        assert!(api_lost(&now, &changed).is_empty(), "or the whole type: {:?}", api_lost(&now, &changed));
        // an item defined elsewhere, a module, an exported macro: the list can't be made
        for added in ["pub use crate::spaces::Loaded as UnlistedInternal;", "pub mod unlisted {}", "#[macro_export] macro_rules! unlisted { () => {}; }", "sneak!();", "macro_rules! sneak { () => { pub fn sneaked() {} }; }", "#[cfg_attr(all(), derive(Default))]\npub struct Unlisted;"] {
            let text = format!("{}\n{}\n", src, added);
            assert!(std::panic::catch_unwind(|| api_lines_of(&text)).is_err(), "{} was not refused", added);
        }
        // a changed serde name, a field renamed or left out when empty, is a line lost
        for (from, to) in [
            ("#[serde(rename_all = \"lowercase\")]\npub enum Verdict", "#[serde(rename_all = \"UPPERCASE\")]\npub enum Verdict"),
            ("#[serde(rename = \"type\")]", "#[serde(rename = \"type_name\")]"),
            ("pub struct Report {\n    diagnostics: Vec<Diagnostic>,", "pub struct Report {\n    #[serde(rename = \"diags\")]\n    diagnostics: Vec<Diagnostic>,"),
            ("#[derive(Debug, Clone, Serialize)]\n#[non_exhaustive]\npub struct Check {", "#[derive(Debug, Clone, Serialize)]\n#[non_exhaustive]\n#[serde(deny_unknown_fields)]\npub struct Check {"),
        ] {
            assert!(src.contains(from), "src/api.rs no longer says {:?}: update this test", from);
            let now = api_lines_of(&src.replacen(from, to, 1));
            assert!(!api_lost(&base, &now).is_empty(), "{:?} -> {:?}: nothing lost", from, to);
        }
    }

    /// A `cfg_attr` on a field of `src/api.rs` stops the list being made (it could rename what an
    /// answer serializes to), and no module of the crate exports a macro (`#[macro_export]` puts it
    /// at the crate's root, outside the list).
    #[test]
    fn no_cfg_attr_in_the_api_and_no_exported_macro_anywhere() {
        let src = include_str!("api.rs");
        let from = "pub struct Check {\n    /// The action checked.\n    pub action: String,";
        assert!(src.contains(from), "src/api.rs no longer says {:?}: update this test", from);
        let renamed = src.replacen(from, "pub struct Check {\n    /// The action checked.\n    #[cfg_attr(all(), serde(rename = \"ACTION\"))]\n    pub action: String,", 1);
        assert!(std::panic::catch_unwind(|| api_lines_of(&renamed)).is_err(), "a cfg_attr serde rename was not refused");
        struct Exported(Vec<String>);
        impl<'a> syn::visit::Visit<'a> for Exported {
            fn visit_item_macro(&mut self, m: &'a syn::ItemMacro) {
                if m.attrs.iter().any(|a| a.path().is_ident("macro_export")) {
                    self.0.push(m.ident.as_ref().map(|i| i.to_string()).unwrap_or_default());
                }
                syn::visit::visit_item_macro(self, m);
            }
        }
        let mut todo = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut files = Vec::new();
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(&dir).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    todo.push(path);
                } else if path.extension().is_some_and(|x| x == "rs") {
                    files.push(path);
                }
            }
        }
        let mut seen = 0;
        for path in files {
            {
                let file = syn::parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
                let mut found = Exported(Vec::new());
                syn::visit::Visit::visit_file(&mut found, &file);
                assert!(found.0.is_empty(), "{}: #[macro_export] on {:?} puts a macro at the crate's root, outside stability/api.txt", path.display(), found.0);
                seen += 1;
            }
        }
        assert!(seen > 40, "only {} files read in src/", seen);
        let mut found = Exported(Vec::new());
        syn::visit::Visit::visit_file(&mut found, &syn::parse_file("mod m { #[macro_export] macro_rules! x { () => {}; } }").unwrap());
        assert_eq!(found.0, ["x"], "a nested exported macro is found");
    }

    /// `Space` and `Error` cross threads: load once, share, and carry an error into `anyhow`.
    #[test]
    fn space_and_error_are_send_and_sync() {
        fn shared<T: Send + Sync + 'static>() {}
        shared::<crate::Space>();
        shared::<crate::Error>();
        shared::<crate::Check>();
    }
}
