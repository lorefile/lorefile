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

    /// A base's declaration of a param. `compose` reads these four keys and keeps any other.
    #[derive(JsonSchema)]
    #[serde(rename = "param_declaration")]
    pub struct ParamDeclared {
        pub description: Option<String>,
        pub values: Option<Vec<Plain>>,
        pub default: Option<Plain>,
        pub value: Option<Plain>,
        #[serde(flatten)]
        pub other: IndexMap<String, Any>,
    }
}

/// Every kind of file the loader parses, each by the struct it parses into. `trust.yaml` and
/// `people.yaml` are left out: Lorefile writes them itself, and their layout may change before 1.0
/// (STABILITY.md).
#[derive(JsonSchema)]
#[allow(dead_code)]
struct Files {
    ontology: crate::schema::Manifest,
    r#type: crate::schema::TypeDef,
    types: crate::schema::TypesFile,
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

/// Structs that derive `Deserialize` in `src/schema.rs` and are not in the list on purpose:
/// `trust.yaml` and `people.yaml`, which Lorefile writes itself.
const INTERNAL: [&str; 7] = ["TrustFile", "TrustBook", "TrustRecord", "Distinct", "Grade", "PeopleFile", "Person"];

/// The derived schema of every kind of file, as JSON.
pub fn schema() -> Json {
    serde_json::to_value(schemars::schema_for!(Files)).unwrap()
}

/// The schema's definitions, by the name a line uses: `ActionDef` is `action`, `Manifest` is
/// `ontology`, `TypeSource` is `type_source`.
pub fn defs(schema: &Json) -> BTreeMap<String, Json> {
    schema["$defs"].as_object().map(|d| d.iter().map(|(k, v)| (label(k), v.clone())).collect()).unwrap_or_default()
}

fn label(def: &str) -> String {
    if def == "Manifest" {
        return "ontology".into();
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
    let mut out: BTreeSet<String> = re.captures_iter(src).map(|c| c[1].to_string()).filter(|k| k != "trust" && k != "people").collect();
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
    kv.push(("file".into(), file_kinds().join(" | ")));
    let words_of = |xs: &[&str]| format!("one of: {}", xs.join(", "));
    fn firsts(xs: &[(&'static str, &'static str)]) -> Vec<&'static str> {
        xs.iter().map(|(k, _)| *k).collect()
    }
    let mut inputs: Vec<&str> = crate::schema::INPUT_VALUES.to_vec();
    inputs.push("enum[a, b]");
    for (path, w) in [
        ("word action.inputs (a value)", words_of(&inputs)),
        ("word decision_source.kind", words_of(&crate::schema::DECISION_SOURCES)),
        ("word domain.color", words_of(&firsts(&crate::schema::AREA_COLORS))),
        ("word function.auth", words_of(&crate::schema::FUNCTION_AUTH)),
        ("word property.sensitivity", words_of(&firsts(&crate::schema::SOURCE_SENSITIVITY))),
        ("word source.authority", words_of(&firsts(&crate::schema::SOURCE_AUTHORITY))),
        ("word source.sensitivity", words_of(&firsts(&crate::schema::SOURCE_SENSITIVITY))),
        ("word type_source.convert.*", words_of(&crate::schema::CONVERT_WORDS)),
    ] {
        kv.push((path.to_string(), w));
    }
    for f in crate::rules::KNOWN_FUNCTIONS {
        let own = crate::rules::OWN_FUNCTIONS.contains(&f);
        kv.push((format!("rule fn {}", f), if own { "Lorefile's own (format 4)".into() } else { "the rule language's (CEL)".into() }));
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
        "# Lorefile file format {}: every key, value word, kind of file and rule function a space may use.\n\
         # Generated from the code by `LOREFILE_BLESS=1 cargo test surface`. Don't edit it by hand.\n\
         # Frozen from Lorefile 0.3.5 until 1.0 (STABILITY.md): CI compares it with the last release's.\n\
         # trust.yaml and people.yaml are left out: Lorefile writes them itself, and their layout may change.\n\
         # The spellings inside a value (`Client?`, `A | B`, `enum[a, b]`, `{{{{param}}}}`, `Top / Sub`) are\n\
         # shown by tests/fixtures/format4-everything/, which uses every line below.\n",
        format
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
                "The file format changed. Format {} is frozen until Lorefile 1.0.\n\n\
                 A new key needs format 5 (Lorefile 1.0), a preview, or `extra:`.\n\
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
            SourcesFile, Decision, DecisionSource, Waiver,
        );
        // every strict definition of a serde struct was compared (the shapes are checked below)
        let strict: BTreeSet<String> = defs.iter().filter(|(_, s)| s["additionalProperties"] == Json::Bool(false)).map(|(n, _)| n.clone()).filter(|n| n != "action_input" && n != "does_step").collect();
        assert_eq!(strict, checked, "a strict struct the comparison above does not list");
        // the one open struct keeps any other key as a setting, as the parser does
        assert_eq!(defs["source"]["additionalProperties"]["x-words"], "any value");

        // the shapes of the fields Lorefile reads by hand: the same keys the hand-written code takes
        let input = |y: &str| serde_yaml::from_str::<ActionDef>(&format!("action: a\ninputs:\n  x: {}\n", y));
        for ok in ["{ type: Client }", "{ one_of: [A, B] }", "{ type: enum, values: [a, b] }", "{ type: Client, optional: true }"] {
            assert!(input(ok).is_ok(), "{} is refused", ok);
        }
        assert!(input("{ nope: 1 }").is_err());
        let mut keys: Vec<String> = defs["action_input"]["properties"].as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["one_of", "optional", "type", "values"]);
        let does = |y: &str| ActionDef { does: Some(serde_yaml::from_str(y).unwrap()), ..Default::default() }.does_steps();
        assert!(does("{ function: f, when: 'x == 1', with: { a: '{{b}}' } }").is_ok() && does("{ function: f, nope: 1 }").is_err());
        let mut keys: Vec<String> = defs["does_step"]["properties"].as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["function", "when", "with"]);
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

    #[test]
    fn format_follows_the_major() {
        let major: u64 = env!("CARGO_PKG_VERSION").split('.').next().unwrap().parse().unwrap();
        let want = FORMAT_OF_MAJOR.iter().find(|(m, _)| *m == major).map(|(_, f)| *f);
        assert_eq!(want, Some(FORMAT), "Lorefile {} is major {}, whose format is {:?}; schema::FORMAT says {}", env!("CARGO_PKG_VERSION"), major, want, FORMAT);
        #[cfg(feature = "rdf")]
        assert_eq!(crate::rdf::FORMAT_VERSION, FORMAT as i64, "the Turtle export's formatVersion is not schema::FORMAT");
    }
}
