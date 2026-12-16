//! `extra:` (format freeze spec, step 3b): what it may hold (E038) and a key spelled like a real
//! one (W155). Filled by build step 5d; wired by step 7.
//!
//! `extra:` is the one place on a definition for values that only describe: an icon, the table a
//! thing is called in another system. No check reads it. So it holds plain values only (text, a
//! number, true or false, or a list of those), a few of them, and short: it is not a place for
//! rows, documents or secrets. The danger is a person writing a rule into it and believing it holds,
//! which is what W155 is for.

use crate::ontology::Ontology;
use crate::preview::words;
use crate::schema::*;
use indexmap::IndexMap;
use serde_yaml::Value as Yaml;

/// The most keys one definition's `extra:` holds.
pub const MAX_KEYS: usize = 20;

/// The most characters one definition's `extra:` holds, keys and values together.
pub const MAX_CHARS: usize = 2000;

/// What E038 says `extra:` takes.
const TAKES: &str = "It takes text, numbers, true or false, or a list of them.";

/// A value `extra:` can't hold, in words ("a map"), or `None` for a plain one. Nothing (`icon:` with
/// no value) is plain: it is how an empty value is written.
fn not_plain(v: &Yaml) -> Option<&'static str> {
    match v {
        Yaml::Null | Yaml::Bool(_) | Yaml::Number(_) | Yaml::String(_) => None,
        Yaml::Mapping(_) => Some("a map"),
        Yaml::Tagged(_) => Some("a tagged value"),
        Yaml::Sequence(items) => items.iter().find_map(|i| match i {
            Yaml::Mapping(_) => Some("a list with a map in it"),
            Yaml::Sequence(_) => Some("a list inside a list"),
            Yaml::Tagged(_) => Some("a list with a tagged value in it"),
            _ => None,
        }),
    }
}

/// The characters a value counts for: its text as written (a number's digits, `true`), each item of
/// a list, nothing for nothing.
fn chars(v: &Yaml) -> usize {
    match v {
        Yaml::Null => 0,
        Yaml::Bool(b) => b.to_string().len(),
        Yaml::Number(n) => n.to_string().chars().count(),
        Yaml::String(s) => s.chars().count(),
        Yaml::Sequence(items) => items.iter().map(chars).sum(),
        Yaml::Mapping(m) => m.iter().map(|(k, v)| chars(k) + chars(v)).sum(),
        Yaml::Tagged(t) => chars(&t.value),
    }
}

/// `2,345`.
fn thousands(n: usize) -> String {
    let digits: Vec<char> = n.to_string().chars().collect();
    digits.rchunks(3).rev().map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join(",")
}

/// E038: what one definition's `extra:` holds that it can't, one sentence each: a map under a key,
/// a list holding a map or a list, more than 20 keys, more than 2,000 characters (keys and values
/// counted together). `owner` is the definition in words ("entity Order", `Owned::words`).
pub fn e038(owner: &str, extra: &IndexMap<String, Yaml>) -> Vec<String> {
    let mut out: Vec<String> = extra.iter().filter_map(|(k, v)| not_plain(v).map(|what| format!("`extra:` on {owner} holds {what} under `{k}`. {TAKES}"))).collect();
    if extra.len() > MAX_KEYS {
        out.push(format!("`extra:` on {} holds {} keys. It takes up to {}.", owner, extra.len(), MAX_KEYS));
    }
    let total: usize = extra.iter().map(|(k, v)| k.chars().count() + chars(v)).sum();
    if total > MAX_CHARS {
        out.push(format!("`extra:` on {} holds {} characters. It takes up to {}.", owner, thousands(total), thousands(MAX_CHARS)));
    }
    out
}

/// Where W155 says a real key goes, for each kind of definition: beside the key that names it (for
/// a guardrail, beside its rule), or beside the second when the real key is the first.
const BESIDE: [(&str, &str, &str); 16] = [
    ("space", "name", "description"),
    ("area", "name", "description"),
    ("sub-area", "name", "description"),
    ("entity", "entity", "description"),
    ("field", "type", "description"),
    ("link", "to", "description"),
    ("field set", "field_set", "description"),
    ("guardrail", "rule", "id"),
    ("action", "action", "description"),
    ("metric", "metric", "description"),
    ("variant", "when", "description"),
    ("function", "function", "description"),
    ("source", "connection", "kind"),
    ("word", "term", "means"),
    ("decision", "statement", "by"),
    // a known question (preview `known-questions@1`)
    ("question", "question", "asks"),
];

/// A key as W155 compares it: lower case, without `_` and `-` (`Applies-To` is `applies_to`).
fn folded(key: &str) -> String {
    key.chars().filter(|c| *c != '_' && *c != '-').flat_map(char::to_lowercase).collect()
}

/// W155: each key under one definition's `extra:` spelled like one of its real keys, compared
/// without case, `_` or `-`. `kind` is from `preview::KINDS` ("guardrail"), `name` the definition's
/// ("OR-004"), `real_keys` the keys its struct takes (`keys_of`). Lorefile never reads the value, so
/// a rule written there holds nothing.
pub fn w155<S: AsRef<str>>(kind: &str, name: &str, extra: &IndexMap<String, Yaml>, real_keys: &[S]) -> Vec<String> {
    let owner = words(kind, name);
    let whose = if kind == "space" { "the space's".to_string() } else { format!("the {kind}'s") };
    let mut out = Vec::new();
    for k in extra.keys() {
        let f = folded(k);
        if f.is_empty() {
            continue;
        }
        let Some(real) = real_keys.iter().map(AsRef::as_ref).find(|r| *r != "extra" && folded(r) == f) else { continue };
        let place = match BESIDE.iter().find(|(kd, _, _)| *kd == kind) {
            Some((_, first, _)) if *first != real => format!("beside `{first}:`"),
            Some((_, _, second)) => format!("beside `{second}:`"),
            None => "outside `extra:`".to_string(),
        };
        out.push(format!("`extra.{k}` on {owner} is not read by any check. If you meant {whose} {real}, write `{real}:` {place}."));
    }
    out
}

/// serde's own list of the keys a strict struct takes: the "expected one of" it answers for a key
/// it doesn't know. Empty for a struct that keeps unknown keys (a source: see `SOURCE_KEYS`).
pub fn real_keys<T: serde::de::DeserializeOwned>() -> Vec<String> {
    let Err(e) = serde_yaml::from_str::<T>("__not_a_key__: 1") else { return Vec::new() };
    let said = e.to_string();
    let Some((_, tail)) = said.split_once("expected") else { return Vec::new() };
    tail.split('`').skip(1).step_by(2).map(str::to_string).collect()
}

/// A source's own keys. A source keeps any other key as a setting (`account`, `host`), so serde
/// can't list them; a test holds this list to the struct.
pub const SOURCE_KEYS: [&str; 15] = ["connection", "kind", "description", "server", "path", "owner", "authority", "sensitivity", "retention", "status", "decided", "iri", "private", "retired", "extra"];

/// The real keys of each kind of definition (from `preview::KINDS`), what W155 compares with. An
/// inline link's: a link in its own file also takes `relationship` and `from`.
pub fn keys_of(kind: &str) -> Vec<String> {
    match kind {
        "space" => real_keys::<Manifest>(),
        "area" => real_keys::<Domain>(),
        "sub-area" => real_keys::<SubArea>(),
        "entity" => real_keys::<TypeDef>(),
        "field" => real_keys::<Property>(),
        "link" => real_keys::<RelationshipInline>(),
        "field set" => real_keys::<FieldSet>(),
        "guardrail" => real_keys::<Constraint>(),
        "action" => real_keys::<ActionDef>(),
        "metric" => real_keys::<MetricDef>(),
        "variant" => real_keys::<MetricVariant>(),
        "function" => real_keys::<FunctionDef>(),
        "source" => SOURCE_KEYS.iter().map(|k| k.to_string()).collect(),
        "word" => real_keys::<GlossaryTerm>(),
        "decision" => real_keys::<Decision>(),
        "question" => crate::questions::KEYS.iter().map(|k| k.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// One definition in a compiled space, with whose it is: its `extra:` and its review date.
#[derive(Debug, Clone)]
pub struct Owned<'a> {
    /// The kind of definition, from `preview::KINDS`.
    pub kind: &'static str,
    /// `Order`, `Order.total`, `Orders / Returns`, `revenue[collected]`, `1 of action refund_order`.
    pub name: String,
    pub file: String,
    /// What `validate` attaches the line to: (`entity`, `Order`), as `Diag::subject`.
    pub subject: Option<(&'static str, String)>,
    pub extra: &'a IndexMap<String, Yaml>,
    /// `review_by:` as written (preview `review-by@1`, #77).
    pub review_by: Option<&'a str>,
    /// For a decision, the definition it is on: (`action`, `refund_order`).
    pub owner: Option<(&'static str, String)>,
    /// The definition whose line `summary` gives it: (`entity`, `Order`) for a field or link of
    /// Order, the definition itself otherwise.
    pub top: (&'static str, String),
}

impl Owned<'_> {
    /// "entity Order": what E038 and W155 name.
    pub fn words(&self) -> String {
        words(self.kind, &self.name)
    }
}

/// Every non-empty `extra:` in a compiled space, by owner: the space, its areas and sub-areas,
/// entities with their own fields and inline links, field sets and their fields, guardrails,
/// actions, metrics and their variants, functions, sources, words, and every decision on them.
///
pub fn every_extra(ont: &Ontology) -> Vec<Owned<'_>> {
    every_definition(ont).into_iter().filter(|o| !o.extra.is_empty()).collect()
}

/// Every definition in a compiled space that has an `extra:` or a review date, in the order
/// `every_extra` lists them.
pub fn every_definition(ont: &Ontology) -> Vec<Owned<'_>> {
    struct Out<'a>(Vec<Owned<'a>>);
    impl<'a> Out<'a> {
        #[allow(clippy::too_many_arguments)] // one call per kind of definition; a struct would only rename them
        fn add(&mut self, kind: &'static str, name: String, file: &str, subject: &Option<(&'static str, String)>, extra: &'a IndexMap<String, Yaml>, review_by: Option<&'a str>, owner: Option<(&'static str, String)>, top: &(&'static str, String)) {
            if !extra.is_empty() || review_by.is_some_and(|r| !r.trim().is_empty()) {
                self.0.push(Owned { kind, name, file: file.to_string(), subject: subject.clone(), extra, review_by, owner, top: top.clone() });
            }
        }
        fn decided(&mut self, kind: &'static str, owner: &str, list: &'a [Decision], file: &str, subject: &Option<(&'static str, String)>, top: &(&'static str, String)) {
            for (i, d) in list.iter().enumerate() {
                let which = d.id.clone().filter(|id| !id.trim().is_empty()).unwrap_or_else(|| (i + 1).to_string());
                self.add("decision", format!("{which} of {}", words(kind, owner)), file, subject, &d.extra, d.review_by.as_deref(), Some((kind, owner.to_string())), top);
            }
        }
        fn field(&mut self, name: String, p: &'a Property, file: &str, subject: &Option<(&'static str, String)>, top: &(&'static str, String)) {
            self.add("field", name.clone(), file, subject, &p.extra, p.review_by.as_deref(), None, top);
            self.decided("field", &name, &p.decided, file, subject, top);
        }
    }
    let mut out = Out(Vec::new());
    const MANIFEST: &str = "ontology.yaml";

    let space = ("space", ont.manifest.name.clone());
    out.add("space", ont.manifest.name.clone(), MANIFEST, &None, &ont.manifest.extra, None, None, &space);
    for d in &ont.manifest.domains {
        let top = ("area", d.name.clone());
        out.add("area", d.name.clone(), MANIFEST, &Some(("area", d.name.clone())), &d.extra, d.review_by.as_deref(), None, &top);
        for s in &d.areas {
            let path = format!("{}{}{}", d.name, AREA_SEP, s.name);
            let top = ("sub-area", path.clone());
            out.add("sub-area", path.clone(), MANIFEST, &Some(("area", path)), &s.extra, s.review_by.as_deref(), None, &top);
        }
    }
    for t in ont.types.values() {
        let on = Some(("entity", t.name.clone()));
        let top = ("entity", t.name.clone());
        out.add("entity", t.name.clone(), &t.file, &on, &t.extra, t.review_by.as_deref(), None, &top);
        for (n, p) in t.own_properties() {
            if let PropertySpec::Full(p) = p {
                out.field(format!("{}.{}", t.name, n), p, &t.file, &on, &top);
            }
        }
        for (n, l) in &t.relationships {
            let link = format!("{}.{}", t.name, n);
            out.add("link", link.clone(), &t.file, &on, &l.extra, l.review_by.as_deref(), None, &top);
            for (f, p) in &l.properties {
                if let PropertySpec::Full(p) = p {
                    out.field(format!("{link}.{f}"), p, &t.file, &on, &top);
                }
            }
            out.decided("link", &link, &l.decided, &t.file, &on, &top);
        }
        out.decided("entity", &t.name, &t.decided, &t.file, &on, &top);
        for (which, b) in [("source", t.source.as_ref()), ("sample", t.sample.as_ref())].into_iter().filter_map(|(w, b)| b.map(|b| (w, b))) {
            for (i, d) in b.decided.iter().enumerate() {
                let n = d.id.clone().filter(|id| !id.trim().is_empty()).unwrap_or_else(|| (i + 1).to_string());
                out.add("decision", format!("{n} of {}'s {which}", words("entity", &t.name)), &t.file, &on, &d.extra, d.review_by.as_deref(), Some(("entity", t.name.clone())), &top);
            }
        }
    }
    // a link in its own file: its own `extra:`, its fields' and its decisions'
    for r in ont.relationships.iter().filter(|r| ont.types.get(&r.from).is_none_or(|t| !t.relationships.contains_key(&r.name))) {
        let link = r.qualified();
        let on = Some(("entity", r.from.clone()));
        let top = ("entity", r.from.clone());
        out.add("link", link.clone(), &r.file, &on, &r.extra, r.review_by.as_deref(), None, &top);
        for (f, p) in &r.properties {
            out.field(format!("{link}.{f}"), p, &r.file, &on, &top);
        }
        out.decided("link", &link, &r.decided, &r.file, &on, &top);
    }
    for s in ont.field_sets.values() {
        let top = ("field set", s.name.clone());
        out.add("field set", s.name.clone(), &s.file, &None, &s.extra, s.review_by.as_deref(), None, &top);
        for (n, p) in &s.properties {
            if let PropertySpec::Full(p) = p {
                out.field(format!("{}.{}", s.name, n), p, &s.file, &None, &top);
            }
        }
    }
    for c in ont.constraints.values() {
        let on = Some(("guardrail", c.id.clone()));
        let top = ("guardrail", c.id.clone());
        out.add("guardrail", c.id.clone(), &c.file, &on, &c.extra, c.review_by.as_deref(), None, &top);
        out.decided("guardrail", &c.id, &c.decided, &c.file, &on, &top);
    }
    for a in ont.actions.values() {
        let on = Some(("action", a.name.clone()));
        let top = ("action", a.name.clone());
        out.add("action", a.name.clone(), &a.file, &on, &a.extra, a.review_by.as_deref(), None, &top);
        out.decided("action", &a.name, &a.decided, &a.file, &on, &top);
    }
    for m in ont.metrics.values() {
        let on = Some(("metric", m.name.clone()));
        let top = ("metric", m.name.clone());
        out.add("metric", m.name.clone(), &m.file, &on, &m.extra, m.review_by.as_deref(), None, &top);
        for (i, v) in m.variants.iter().enumerate() {
            let which = match v.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                Some(n) => format!("{}[{}]", m.name, n),
                None => format!("{} variant {}", m.name, i + 1),
            };
            out.add("variant", which.clone(), &m.file, &on, &v.extra, v.review_by.as_deref(), None, &top);
            out.decided("variant", &which, &v.decided, &m.file, &on, &top);
        }
        out.decided("metric", &m.name, &m.decided, &m.file, &on, &top);
    }
    for f in ont.functions.values() {
        let on = Some(("function", f.name.clone()));
        let top = ("function", f.name.clone());
        out.add("function", f.name.clone(), &f.file, &on, &f.extra, f.review_by.as_deref(), None, &top);
        out.decided("function", &f.name, &f.decided, &f.file, &on, &top);
    }
    for s in ont.sources.values() {
        let on = Some(("source", s.connection.clone()));
        let top = ("source", s.connection.clone());
        out.add("source", s.connection.clone(), &s.file, &on, &s.extra, None, None, &top);
        out.decided("source", &s.connection, &s.decided, &s.file, &on, &top);
    }
    for g in &ont.glossary {
        let on = Some(("term", g.term.clone()));
        let top = ("word", g.term.clone());
        out.add("word", g.term.clone(), g.file_or_default(), &on, &g.extra, g.review_by.as_deref(), None, &top);
        out.decided("word", &g.term, &g.decided, g.file_or_default(), &on, &top);
    }
    // known questions (preview `known-questions@1`): a question's review date is its re-check date
    for q in ont.questions.values() {
        let on = Some(("question", q.name.clone()));
        let top = ("question", q.name.clone());
        out.add("question", q.name.clone(), &q.file, &on, &q.extra, q.review_by.as_deref(), None, &top);
        out.decided("question", &q.name, &q.decided, &q.file, &on, &top);
    }
    out.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(text: &str) -> IndexMap<String, Yaml> {
        serde_yaml::from_str(text).unwrap()
    }

    const ORDER: &str = "entity Order";

    #[test]
    fn a_nested_map_is_e038() {
        assert_eq!(e038(ORDER, &extra("icon: cart\nlayout: { width: 3 }\n")), vec!["`extra:` on entity Order holds a map under `layout`. It takes text, numbers, true or false, or a list of them."]);
    }

    #[test]
    fn a_list_holding_a_map_or_a_list_is_e038() {
        assert_eq!(e038(ORDER, &extra("tabs: [a, { b: 1 }]\n")), vec!["`extra:` on entity Order holds a list with a map in it under `tabs`. It takes text, numbers, true or false, or a list of them."]);
        assert_eq!(e038(ORDER, &extra("grid: [[1, 2], [3, 4]]\n")), vec!["`extra:` on entity Order holds a list inside a list under `grid`. It takes text, numbers, true or false, or a list of them."]);
    }

    #[test]
    fn a_21st_key_is_e038() {
        let twenty: String = (1..=20).map(|i| format!("k{i}: v\n")).collect();
        assert!(e038(ORDER, &extra(&twenty)).is_empty());
        assert_eq!(e038(ORDER, &extra(&format!("{twenty}k21: v\n"))), vec!["`extra:` on entity Order holds 21 keys. It takes up to 20."]);
    }

    #[test]
    fn a_long_value_is_e038() {
        // `note` (4) and 1,996 characters is 2,000: the most it holds
        let at_most = format!("note: {}\n", "x".repeat(1996));
        assert!(e038(ORDER, &extra(&at_most)).is_empty());
        let over = format!("note: {}\n", "é".repeat(2340));
        assert_eq!(e038(ORDER, &extra(&over)), vec!["`extra:` on entity Order holds 2,344 characters. It takes up to 2,000."]);
        // a list's items count together
        let list = format!("tags: [{}]\n", (0..5).map(|_| "y".repeat(500)).collect::<Vec<_>>().join(", "));
        assert_eq!(e038(ORDER, &extra(&list)).len(), 1);
        assert_eq!((thousands(7), thousands(999), thousands(1000), thousands(1234567)), ("7".into(), "999".into(), "1,000".into(), "1,234,567".into()));
    }

    #[test]
    fn plain_values_and_lists_of_them_pass() {
        let ok = "icon: cart\nerp_table: VBAK\nwidth: 3\nratio: 0.5\nnegative: -2\npinned: true\nhidden: false\ncolours: [red, 2, true, 1.5]\nnothing:\nempty: []\nwhen: 2026-12-03\n";
        assert!(e038(ORDER, &extra(ok)).is_empty());
        assert!(e038(ORDER, &IndexMap::new()).is_empty());
    }

    #[test]
    fn extra_severity_on_a_guardrail_is_w155() {
        let keys = keys_of("guardrail");
        assert_eq!(w155("guardrail", "OR-004", &extra("severity: block\n"), &keys), vec!["`extra.severity` on guardrail OR-004 is not read by any check. If you meant the guardrail's severity, write `severity:` beside `rule:`."]);
        // case, `_` and `-` aside
        assert_eq!(w155("guardrail", "OR-004", &extra("Applies-To: Order\n"), &keys), vec!["`extra.Applies-To` on guardrail OR-004 is not read by any check. If you meant the guardrail's applies_to, write `applies_to:` beside `rule:`."]);
        // the rule itself goes beside the guardrail's id
        assert_eq!(w155("guardrail", "OR-004", &extra("rule: amount < 500\n"), &keys), vec!["`extra.rule` on guardrail OR-004 is not read by any check. If you meant the guardrail's rule, write `rule:` beside `id:`."]);
        // the space, and a source, whose keys serde can't list
        assert_eq!(w155("space", "shop", &extra("time-zone: UTC\n"), &keys_of("space")), vec!["`extra.time-zone` on the space is not read by any check. If you meant the space's time_zone, write `time_zone:` beside `name:`."]);
        assert_eq!(w155("source", "shop", &extra("owner: Sam\n"), &keys_of("source")).len(), 1);
    }

    #[test]
    fn extra_icon_on_an_entity_is_nothing() {
        assert!(w155("entity", "Order", &extra("icon: cart\nerp_table: VBAK\n"), &keys_of("entity")).is_empty());
        // `extra` inside `extra:` is not a real key worth naming
        assert!(w155("entity", "Order", &extra("extra: x\n"), &keys_of("entity")).is_empty());
    }

    #[test]
    fn every_kind_has_its_real_keys_and_a_place_beside() {
        for (kind, _) in crate::preview::KINDS {
            let keys = keys_of(kind);
            assert!(keys.iter().any(|k| k == "extra"), "{kind}: {keys:?}");
            let (_, first, second) = BESIDE.iter().find(|(k, _, _)| *k == kind).unwrap_or_else(|| panic!("{kind} has no place beside"));
            assert!(keys.iter().any(|k| k == first) && keys.iter().any(|k| k == second), "{kind}: `{first}` and `{second}` should be real keys: {keys:?}");
        }
        assert_eq!(BESIDE.len(), crate::preview::KINDS.len());
        assert!(keys_of("guardrail").iter().any(|k| k == "severity"));
        assert!(real_keys::<SourceDef>().is_empty(), "a source keeps unknown keys as settings");
    }

    /// `SOURCE_KEYS` is a source's keys, no more and no fewer. Written with every field and no
    /// `..Default::default()`, so a new field stops this test from compiling until it is listed.
    #[test]
    fn source_keys_are_the_structs() {
        let s = SourceDef {
            connection: "shop".into(),
            kind: "csv".into(),
            description: "d".into(),
            server: Some("s".into()),
            path: Some("p".into()),
            owner: Some("o".into()),
            authority: Some("copy".into()),
            sensitivity: Some("public".into()),
            retention: Some("1 day".into()),
            status: Some("live".into()),
            decided: vec![Decision::default()],
            iri: Some("x:y".into()),
            private: true,
            retired: Some(Retired::default()),
            extra: extra("icon: db\n"),
            config: IndexMap::new(),
            file: String::new(),
        };
        let written = serde_yaml::to_value(&s).unwrap();
        let mut keys: Vec<&str> = written.as_mapping().unwrap().keys().filter_map(Yaml::as_str).filter(|k| *k != "file").collect();
        keys.sort_unstable();
        let mut listed = SOURCE_KEYS.to_vec();
        listed.sort_unstable();
        assert_eq!(keys, listed);
    }

    #[test]
    fn every_extra_lists_each_owner_once() {
        let mut ont = Ontology::default();
        ont.manifest.name = "shop".into();
        ont.manifest.extra = extra("logo: shop.png\n");
        ont.manifest.domains = vec![Domain { name: "Orders".into(), extra: extra("icon: box\n"), areas: vec![SubArea { name: "Returns".into(), extra: extra("icon: undo\n"), ..Default::default() }], ..Default::default() }];
        let order: TypeDef = serde_yaml::from_str("entity: Order\nextra: { icon: cart }\nproperties:\n  id: string\n  total: { type: number, extra: { unit_label: GBP }, decided: [{ by: Sam, extra: { ticket: 4 } }] }\nrelationships:\n  refunds: { to: Refund, extra: { colour: red } }\n").unwrap();
        ont.types.insert("Order".into(), TypeDef { file: "types/order.yaml".into(), ..order });
        let rule: Constraint = serde_yaml::from_str("{ id: OR-004, name: n, applies_to: Order, rule: 'true', extra: { severity: block } }").unwrap();
        ont.constraints.insert("OR-004".into(), Constraint { file: "constraints/orders.yaml".into(), ..rule });
        let revenue: MetricDef = serde_yaml::from_str("metric: revenue\nvariants: [{ when: a, name: collected, extra: { chart: bar } }]\n").unwrap();
        ont.metrics.insert("revenue".into(), revenue);
        ont.actions.insert("cancel_order".into(), ActionDef { name: "cancel_order".into(), ..Default::default() });
        // (owner in words, file, subject)
        type Line = (String, String, Option<(&'static str, String)>);
        let listed: Vec<Line> = every_extra(&ont).iter().map(|o| (o.words(), o.file.clone(), o.subject.clone())).collect();
        let entity = Some(("entity", "Order".to_string()));
        assert_eq!(
            listed,
            vec![
                ("the space".to_string(), "ontology.yaml".to_string(), None),
                ("area Orders".into(), "ontology.yaml".into(), Some(("area", "Orders".to_string()))),
                ("sub-area Orders / Returns".into(), "ontology.yaml".into(), Some(("area", "Orders / Returns".to_string()))),
                ("entity Order".into(), "types/order.yaml".into(), entity.clone()),
                ("field Order.total".into(), "types/order.yaml".into(), entity.clone()),
                ("decision 1 of field Order.total".into(), "types/order.yaml".into(), entity.clone()),
                ("link Order.refunds".into(), "types/order.yaml".into(), entity),
                ("guardrail OR-004".into(), "constraints/orders.yaml".into(), Some(("guardrail", "OR-004".to_string()))),
                ("variant revenue[collected]".into(), String::new(), Some(("metric", "revenue".to_string()))),
            ]
        );
        // and what the wiring does with each: W155 on the guardrail only
        let w: Vec<String> = every_extra(&ont).iter().flat_map(|o| w155(o.kind, &o.name, o.extra, &keys_of(o.kind))).collect();
        assert_eq!(w, vec!["`extra.severity` on guardrail OR-004 is not read by any check. If you meant the guardrail's severity, write `severity:` beside `rule:`."]);
    }
}
