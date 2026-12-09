//! IRIs: a standard identity for every entity, field, link, glossary term,
//! guardrail, action, metric, function, source, area, sub-area and field set, so
//! the same thing can be named in Lorefile, in Apache Ossie and in OWL, SKOS and
//! SHACL.
//!
//! A space's `ontology.yaml` may set `namespace:` (default
//! `https://lorefile.dev/ns/<space>#`) and `prefixes:`. Each object may set
//! `iri:`, absolute or `prefix:local` (`:local` is the space's own namespace):
//! metrics, functions, sources, areas, sub-areas and field sets from format 5 on
//! (D4), where the key means what it means on the rest. Without one, the IRI is
//! derived from the namespace and the name, so it follows a rename:
//!
//! | thing     | derived IRI                     |
//! |-----------|---------------------------------|
//! | entity    | `<ns>Order`                     |
//! | field     | `<ns>Order.total_usd`           |
//! | link      | `<ns>Order.placed_by`           |
//! | guardrail | `<ns>EC-001`                    |
//! | action    | `<ns>cancel_order`              |
//! | term      | `<ns>term.basket`               |
//! | metric, function | `<ns>success`            |
//! | source    | `<ns>source.shop_files`         |
//! | area      | `<ns>domain.orders`             |
//! | sub-area  | `<ns>domain.orders.returns`     |
//! | field set | `<ns>fieldset.audit`            |
//!
//! The compiler resolves them all (`Ontology::iris`; the six format 5 kinds'
//! own `iri:` through `Iris::put_the_rest`), and the validator turns the
//! problems found here into E016 (one IRI, two things) and E017 (an IRI that
//! does not resolve). A sub-area is keyed by its path, as an entity's `area:`
//! names it: `Key::Domain("Orders / Returns")`.

use crate::ontology::Ontology;
use crate::schema::{Manifest, AREA_SEP};
use indexmap::IndexMap;
use std::borrow::Cow;
use std::collections::HashMap;

/// Prefixes every space knows without declaring them (`prefixes:` may override).
pub const BUILT_IN: &[(&str, &str)] = &[
    ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("owl", "http://www.w3.org/2002/07/owl#"),
    ("xsd", "http://www.w3.org/2001/XMLSchema#"),
    ("skos", "http://www.w3.org/2004/02/skos/core#"),
    ("sh", "http://www.w3.org/ns/shacl#"),
    ("dcterms", "http://purl.org/dc/terms/"),
    ("schema", "https://schema.org/"),
    ("foaf", "http://xmlns.com/foaf/0.1/"),
    ("prov", "http://www.w3.org/ns/prov#"),
    ("lorefile", VOCAB),
];

/// Lorefile's own words for what the standards have no home for.
pub const VOCAB: &str = "https://lorefile.dev/vocab#";

/// What a resolved IRI names.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Space,
    Entity(String),
    Field(String, String),
    Link(String, String),
    /// Index into the glossary.
    Term(usize),
    Guardrail(String),
    Action(String),
    Metric(String),
    Function(String),
    Source(String),
    /// An area by its name, or a sub-area by its path (`Orders / Returns`).
    Domain(String),
}

impl Key {
    /// `entity Order`, `field Order.status` … for messages.
    pub fn describe(&self, terms: &[String]) -> String {
        match self {
            Key::Space => "the space itself".into(),
            Key::Entity(n) => format!("entity `{}`", n),
            Key::Field(t, f) => format!("field `{}.{}`", t, f),
            Key::Link(t, l) => format!("link `{}.{}`", t, l),
            Key::Term(i) => format!("glossary term `{}`", terms.get(*i).cloned().unwrap_or_default()),
            Key::Guardrail(id) => format!("guardrail `{}`", id),
            Key::Action(n) => format!("action `{}`", n),
            Key::Metric(n) => format!("metric `{}`", n),
            Key::Function(n) => format!("function `{}`", n),
            Key::Source(n) => format!("source `{}`", n),
            Key::Domain(n) if n.contains(AREA_SEP) => format!("sub-area `{}`", n),
            Key::Domain(n) => format!("area `{}`", n),
        }
    }
}

/// Every IRI in a space, resolved.
#[derive(Debug, Default, Clone)]
pub struct Iris {
    /// The namespace in force (declared, or the default).
    pub namespace: String,
    /// Whether `ontology.yaml` declared it.
    pub declared_namespace: bool,
    /// Built-in prefixes, then the manifest's (which win).
    pub prefixes: IndexMap<String, String>,
    pub map: HashMap<Key, String>,
    /// Which keys were written with `iri:` (not derived).
    pub declared: HashMap<Key, String>,
    /// (file, message) for values that do not resolve: E017.
    pub problems: Vec<(String, String)>,
    /// Each field set's IRI by name, declared or derived (format 5). A field set has no `Key`
    /// yet, so it is not in `map`, and `clashes` doesn't see it.
    pub field_sets: HashMap<String, String>,
    /// Whether `put_the_rest` has run on these.
    pub the_rest: bool,
}

impl Iris {
    /// The IRI of `key`, derived on the spot when the compiler has none (a
    /// link to an entity that does not exist, say).
    pub fn get(&self, key: &Key) -> String {
        self.map.get(key).cloned().unwrap_or_else(|| derive(&self.namespace, key, &[]))
    }

    /// `https://schema.org/Order` → `schema:Order` when a prefix fits and the
    /// rest is a plain local name; else the full IRI.
    pub fn compact(&self, iri: &str) -> String {
        compact_with(&self.prefixes, &self.namespace, iri)
    }

    /// The IRI a name would get without `iri:`.
    #[cfg_attr(not(feature = "rdf"), allow(dead_code))] // read by the Turtle export only
    pub fn derived(&self, key: &Key, terms: &[String]) -> String {
        derive(&self.namespace, key, terms)
    }

    /// The `owl:Ontology` IRI: the namespace without its trailing `#` or `/`.
    #[cfg_attr(not(feature = "rdf"), allow(dead_code))] // read by the Turtle export only
    pub fn ontology_iri(&self) -> String {
        self.get(&Key::Space)
    }

    /// A field set's IRI: its own `iri:`, else derived.
    #[cfg_attr(not(feature = "rdf"), allow(dead_code))] // read by the Turtle export only
    pub fn field_set(&self, name: &str) -> String {
        self.field_sets.get(name).cloned().unwrap_or_else(|| derive_field_set(&self.namespace, name))
    }
}

/// `lumen-ecommerce` → `lumen-ecommerce`; `My Shop!` → `my-shop`. The same slug
/// Ossie export uses for file names, so a space keeps one identity everywhere.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if (c == '-' || c == '_' || c == ' ' || c == '.') && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "space".into() } else { out }
}

/// The namespace a space gets when `ontology.yaml` names none.
pub fn default_namespace(space_name: &str) -> String {
    format!("https://lorefile.dev/ns/{}#", slug(space_name))
}

/// A name made safe for the end of an IRI: spaces become `_`, anything an IRI
/// cannot hold is percent-encoded.
pub fn local(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_whitespace() {
            out.push('_');
        } else if c.is_alphanumeric() || "-._~".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

pub fn derive(ns: &str, key: &Key, terms: &[String]) -> String {
    match key {
        Key::Space => ns.trim_end_matches(['#', '/']).to_string(),
        Key::Entity(n) | Key::Guardrail(n) | Key::Action(n) | Key::Metric(n) | Key::Function(n) => format!("{}{}", ns, local(n)),
        Key::Field(t, f) | Key::Link(t, f) => format!("{}{}.{}", ns, local(t), local(f)),
        Key::Term(i) => format!("{}term.{}", ns, local(terms.get(*i).map(String::as_str).unwrap_or("term"))),
        Key::Source(n) => format!("{}source.{}", ns, local(n)),
        // a slug never holds a `.`, so a sub-area's never meets an area's
        Key::Domain(n) => match n.split_once(AREA_SEP) {
            Some((area, sub)) => format!("{}domain.{}.{}", ns, slug(area), slug(sub)),
            None => format!("{}domain.{}", ns, slug(n)),
        },
    }
}

/// The IRI a field set gets without `iri:`.
pub fn derive_field_set(ns: &str, name: &str) -> String {
    format!("{}fieldset.{}", ns, local(name))
}

/// A sub-area's key: its path, as an entity's `area:` writes it.
pub fn sub_area_key(area: &str, sub: &str) -> Key {
    Key::Domain(crate::ontology::area_path(area, sub))
}

/// A scheme, then nothing an IRI may not contain. Strict enough that every
/// value it accepts is one an RDF library accepts too.
pub fn is_absolute(iri: &str) -> bool {
    let Some((scheme, rest)) = iri.split_once(':') else { return false };
    let mut chars = scheme.chars();
    let scheme_ok = chars.next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    scheme_ok
        && !rest.is_empty()
        && !iri.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"{}|\\^`".contains(c))
        && iri.matches('#').count() <= 1
        && percent_ok(iri)
}

fn percent_ok(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() || !b[i + 1].is_ascii_hexdigit() || !b[i + 2].is_ascii_hexdigit() {
                return false;
            }
            i += 2;
        }
        i += 1;
    }
    true
}

/// A prefix name Turtle accepts: a letter, then letters, digits, `_`, `-`, `.`, not ending in `.`.
pub fn is_prefix_name(p: &str) -> bool {
    let mut chars = p.chars();
    chars.next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && p.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) && !p.ends_with('.')
}

/// A local name a Turtle prefixed name can carry without escapes.
pub fn is_plain_local(l: &str) -> bool {
    if l.is_empty() {
        return true;
    }
    let first = l.chars().next().unwrap();
    (first.is_ascii_alphanumeric() || first == '_')
        && l.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        && !l.ends_with('.')
}

pub fn compact_with(prefixes: &IndexMap<String, String>, ns: &str, iri: &str) -> String {
    if let Some(rest) = iri.strip_prefix(ns) {
        if is_plain_local(rest) && !rest.is_empty() {
            return format!(":{}", rest);
        }
    }
    let mut best: Option<(&str, &str)> = None;
    for (p, base) in prefixes {
        if let Some(rest) = iri.strip_prefix(base.as_str()) {
            if is_plain_local(rest) && !rest.is_empty() && best.map(|(_, b)| base.len() > b.len()).unwrap_or(true) {
                best = Some((p, base));
            }
        }
    }
    match best {
        Some((p, base)) => format!("{}:{}", p, &iri[base.len()..]),
        None => iri.to_string(),
    }
}

/// `schema:Order` → `https://schema.org/Order`; `:Order` → the namespace plus
/// `Order`; an absolute IRI stays as it is.
pub fn expand(value: &str, ns: &str, prefixes: &IndexMap<String, String>) -> Result<String, String> {
    let v = value.trim();
    if v.is_empty() {
        return Err("`iri:` is empty".into());
    }
    if let Some((p, rest)) = v.split_once(':') {
        if !rest.starts_with("//") {
            let base = if p.is_empty() { Some(ns) } else { prefixes.get(p).map(String::as_str) };
            if let Some(base) = base {
                let full = format!("{}{}", base, rest);
                return if is_absolute(&full) { Ok(full) } else { Err(format!("`{}` expands to `{}`, which is not a valid IRI", v, full)) };
            }
        }
        if is_absolute(v) {
            // `foo:bar` with an undeclared `foo` reads as an absolute IRI only
            // for schemes people use bare; anything else is a missing prefix
            let scheme = p.to_ascii_lowercase();
            if rest.starts_with("//") || matches!(scheme.as_str(), "urn" | "tag" | "mailto" | "did" | "doi" | "isbn" | "uuid" | "data") {
                return Ok(v.to_string());
            }
        }
        return Err(format!("`{}` uses the prefix `{}`, which is not declared; add it under `prefixes:` in ontology.yaml, or write the full IRI", v, p));
    }
    Err(format!("`{}` is not an IRI: write an absolute IRI (`https://…`), `prefix:local`, or `:local` for this space's namespace", v))
}

/// Resolves the namespace and prefixes of a manifest. Problems go to `problems`.
pub fn base(manifest: &Manifest) -> Iris {
    let mut iris = Iris::default();
    for (p, b) in BUILT_IN {
        iris.prefixes.insert(p.to_string(), b.to_string());
    }
    for (p, b) in &manifest.prefixes {
        if !is_prefix_name(p) {
            iris.problems.push(("ontology.yaml".into(), format!("prefix `{}` is not a valid prefix name (a letter, then letters, digits, `_`, `-` or `.`)", p)));
            continue;
        }
        if !is_absolute(b.trim()) {
            iris.problems.push(("ontology.yaml".into(), format!("prefix `{}` maps to `{}`, which is not an absolute IRI", p, b)));
            continue;
        }
        iris.prefixes.insert(p.clone(), b.trim().to_string());
    }
    iris.namespace = default_namespace(&manifest.name);
    if let Some(ns) = manifest.namespace.as_deref().map(str::trim) {
        if !is_absolute(ns) {
            iris.problems.push(("ontology.yaml".into(), format!("namespace `{}` is not an absolute IRI", ns)));
        } else if !(ns.ends_with('#') || ns.ends_with('/') || ns.ends_with(':')) {
            iris.problems.push(("ontology.yaml".into(), format!("namespace `{}` must end in `#` or `/`, so names can follow it (`{}#Order`)", ns, ns)));
        } else {
            iris.namespace = ns.to_string();
            iris.declared_namespace = true;
        }
    }
    iris
}

impl Iris {
    /// Records the IRI of `key`: the declared `iri:` when there is one and it
    /// resolves, else the derived one.
    pub fn put(&mut self, key: Key, declared: Option<&str>, file: &str, terms: &[String]) {
        let derived = derive(&self.namespace, &key, terms);
        let iri = match declared {
            None => derived,
            Some(v) => match expand(v, &self.namespace, &self.prefixes) {
                Ok(full) => {
                    self.declared.insert(key.clone(), v.trim().to_string());
                    full
                }
                Err(e) => {
                    self.problems.push((file.to_string(), format!("{}: {}", key.describe(terms), e)));
                    derived
                }
            },
        };
        self.map.insert(key, iri);
    }

    /// Format 5 (D4): metrics, functions, sources, areas, sub-areas and field sets may say `iri:`,
    /// which wins over the derived IRI with the same checks as on the rest (one that does not
    /// resolve is E017; one shared with another thing is E016). The compiler's `resolve_iris` is
    /// to call this last; until it does, `of` adds them to a copy. A second run changes nothing.
    pub fn put_the_rest(&mut self, ont: &Ontology) {
        if self.the_rest {
            return;
        }
        self.the_rest = true;
        let man = "ontology.yaml";
        for d in &ont.manifest.domains {
            self.put(Key::Domain(d.name.clone()), d.iri.as_deref(), man, &[]);
            for s in &d.areas {
                self.put(sub_area_key(&d.name, &s.name), s.iri.as_deref(), man, &[]);
            }
        }
        for m in ont.metrics.values() {
            self.put(Key::Metric(m.name.clone()), m.iri.as_deref(), &m.file, &[]);
        }
        for f in ont.functions.values() {
            self.put(Key::Function(f.name.clone()), f.iri.as_deref(), &f.file, &[]);
        }
        for s in ont.sources.values() {
            self.put(Key::Source(s.connection.clone()), s.iri.as_deref(), &s.file, &[]);
        }
        for fs in ont.field_sets.values() {
            let derived = derive_field_set(&self.namespace, &fs.name);
            let iri = match fs.iri.as_deref().map(|v| expand(v, &self.namespace, &self.prefixes)) {
                None => derived,
                Some(Ok(full)) => full,
                Some(Err(e)) => {
                    self.problems.push((fs.file.clone(), format!("field set `{}`: {}", fs.name, e)));
                    derived
                }
            };
            self.field_sets.insert(fs.name.clone(), iri);
        }
    }
}

/// Every IRI of a compiled space with the six format 5 kinds' own `iri:` in (D4): `ont.iris` once
/// the compiler has put them there, else a copy with them added. Both exports read this.
#[cfg_attr(not(feature = "rdf"), allow(dead_code))] // the Turtle export reads it; a build without `rdf` has none
pub fn of(ont: &Ontology) -> Cow<'_, Iris> {
    if ont.iris.the_rest {
        Cow::Borrowed(&ont.iris)
    } else {
        let mut iris = ont.iris.clone();
        iris.put_the_rest(ont);
        Cow::Owned(iris)
    }
}

/// One IRI used by two things: E016 when either was written with `iri:`, a
/// warning (W112) when both were derived. Fields of different entities may
/// share an IRI (that is how `schema:name` is reused), and so may links.
pub struct Clash {
    pub iri: String,
    pub keys: Vec<Key>,
    pub declared: bool,
}

pub fn clashes(iris: &Iris) -> Vec<Clash> {
    let mut by_iri: HashMap<&str, Vec<&Key>> = HashMap::new();
    for (k, v) in &iris.map {
        by_iri.entry(v.as_str()).or_default().push(k);
    }
    let mut out = Vec::new();
    for (iri, mut keys) in by_iri {
        if keys.len() < 2 {
            continue;
        }
        keys.sort();
        let all_fields = keys.iter().all(|k| matches!(k, Key::Field(..)));
        let all_links = keys.iter().all(|k| matches!(k, Key::Link(..)));
        if all_fields || all_links {
            // shared across entities is fine; twice on one entity is not
            let mut owners: Vec<&str> = keys.iter().map(|k| match k { Key::Field(t, _) | Key::Link(t, _) => t.as_str(), _ => "" }).collect();
            owners.sort();
            let n = owners.len();
            owners.dedup();
            if owners.len() == n {
                continue;
            }
        }
        let declared = keys.iter().any(|k| iris.declared.contains_key(*k));
        out.push(Clash { iri: iri.to_string(), keys: keys.into_iter().cloned().collect(), declared });
    }
    out.sort_by(|a, b| a.iri.cmp(&b.iri));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_expand_and_compact() {
        let mut m = Manifest { name: "Lumen Shop".into(), ..Default::default() };
        m.prefixes.insert("acme".into(), "https://acme.example/ont/".into());
        let iris = base(&m);
        assert!(iris.problems.is_empty(), "{:?}", iris.problems);
        assert_eq!(iris.namespace, "https://lorefile.dev/ns/lumen-shop#");
        assert_eq!(expand("schema:Order", &iris.namespace, &iris.prefixes).unwrap(), "https://schema.org/Order");
        assert_eq!(expand("acme:Part", &iris.namespace, &iris.prefixes).unwrap(), "https://acme.example/ont/Part");
        assert_eq!(expand(":Order", &iris.namespace, &iris.prefixes).unwrap(), "https://lorefile.dev/ns/lumen-shop#Order");
        assert_eq!(expand("https://example.com/x#Y", &iris.namespace, &iris.prefixes).unwrap(), "https://example.com/x#Y");
        assert_eq!(expand("urn:isbn:0451450523", &iris.namespace, &iris.prefixes).unwrap(), "urn:isbn:0451450523");
        assert!(expand("nope:Order", &iris.namespace, &iris.prefixes).unwrap_err().contains("not declared"));
        assert!(expand("Order", &iris.namespace, &iris.prefixes).is_err());
        assert!(expand("https://exa mple.com/", &iris.namespace, &iris.prefixes).is_err());
        assert_eq!(iris.compact("https://schema.org/Order"), "schema:Order");
        assert_eq!(iris.compact("https://lorefile.dev/ns/lumen-shop#Order.total_usd"), ":Order.total_usd");
        assert_eq!(derive(&iris.namespace, &Key::Term(0), &["first order".into()]), "https://lorefile.dev/ns/lumen-shop#term.first_order");
        assert_eq!(iris.ontology_iri(), "https://lorefile.dev/ns/lumen-shop");
    }

    #[test]
    fn a_namespace_must_end_in_a_separator() {
        let m = Manifest { name: "x".into(), namespace: Some("https://acme.example/ontology".into()), ..Default::default() };
        let iris = base(&m);
        assert_eq!(iris.problems.len(), 1);
        assert_eq!(iris.namespace, "https://lorefile.dev/ns/x#");
    }

    /// A format 5 space whose six kinds may say `iri:`: `area` and `sub` are the area's and the
    /// sub-area's lines, `metric` … `set` each kind's.
    fn studio(area: &str, sub: &str, metric: &str, function: &str, source: &str, set: &str) -> crate::ontology::Ontology {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("lorefile-iri-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&d);
        let files = [
            ("ontology.yaml", format!("name: studio\nformat: 5\nprefixes:\n  studio: https://studio.example/terms#\nareas:\n  - name: {}\n    description: Projects.\n{}    areas:\n      - name: Delivery\n{}      - name: Back office\n", area.lines().next().unwrap_or("Work"), area.lines().skip(1).map(|l| format!("    {}\n", l)).collect::<String>(), sub.lines().map(|l| format!("        {}\n", l)).collect::<String>())),
            ("types/project.yaml", format!("entity: Project\ndescription: A job.\narea: {} / Delivery\nproperties:\n  project_id: {{ type: string, key: true, description: The id. }}\n", area.lines().next().unwrap_or("Work"))),
            ("metrics/m.yaml", format!("metrics:\n  - metric: budget\n    description: The plan.\n{}    source: {{ connection: finance, table: budgets }}\n  - metric: spend\n    description: The spend.\n    source: {{ connection: finance, table: spend }}\n", metric.lines().map(|l| format!("    {}\n", l)).collect::<String>())),
            ("functions/f.yaml", format!("functions:\n  - function: email_supplier\n    description: Email a supplier.\n{}    runs: {{ kind: manual }}\n", function.lines().map(|l| format!("    {}\n", l)).collect::<String>())),
            ("sources/s.yaml", format!("sources:\n  - connection: finance\n    kind: postgres\n    description: The finance database.\n{}", source.lines().map(|l| format!("    {}\n", l)).collect::<String>())),
            ("fields/audit.yaml", format!("field_set: audit_trail\ndescription: Who touched a row.\n{}properties:\n  touched_by: {{ type: string, description: Who. }}\n", set.lines().map(|l| format!("{}\n", l)).collect::<String>())),
        ];
        for (rel, text) in &files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = crate::ontology::Ontology::from_raw(crate::loader::load(&d).unwrap());
        let _ = std::fs::remove_dir_all(&d);
        ont
    }

    #[test]
    fn metrics_functions_sources_areas_sub_areas_and_field_sets_say_iri_too() {
        let ont = studio("Work\niri: studio:Work", "iri: studio:Delivery", "iri: studio:Budget", "iri: https://other.example/fn#Email", "iri: :FinanceDb", "iri: schema:Audit");
        let iris = of(&ont);
        assert!(iris.problems.is_empty(), "{:?}", iris.problems);
        let ns = "https://lorefile.dev/ns/studio#";
        for (key, want) in [
            (Key::Domain("Work".into()), "https://studio.example/terms#Work"),
            (sub_area_key("Work", "Delivery"), "https://studio.example/terms#Delivery"),
            (Key::Metric("budget".into()), "https://studio.example/terms#Budget"),
            (Key::Function("email_supplier".into()), "https://other.example/fn#Email"),
            (Key::Source("finance".into()), "https://lorefile.dev/ns/studio#FinanceDb"),
        ] {
            assert_eq!(iris.get(&key), want, "{:?}", key);
            assert!(iris.declared.contains_key(&key), "{:?} was written with iri:", key);
        }
        assert_eq!(iris.field_set("audit_trail"), "https://schema.org/Audit");
        // the rest stay derived, and follow the name
        assert_eq!(iris.get(&Key::Metric("spend".into())), format!("{}spend", ns));
        assert_eq!(iris.get(&sub_area_key("Work", "Back office")), format!("{}domain.work.back-office", ns));
        assert!(!iris.declared.contains_key(&Key::Metric("spend".into())));
        assert_eq!(sub_area_key("Work", "Back office").describe(&[]), "sub-area `Work / Back office`");
        assert_eq!(Key::Domain("Work".into()).describe(&[]), "area `Work`");
        // a second run changes nothing
        let mut again = iris.clone().into_owned();
        again.put_the_rest(&ont);
        assert_eq!(again.map, iris.map);
        assert_eq!(again.problems, iris.problems);
        assert!(again.the_rest);

        let plain = studio("Work", "", "", "", "", "");
        let iris = of(&plain);
        assert_eq!(iris.get(&Key::Domain("Work".into())), format!("{}domain.work", ns));
        assert_eq!(iris.get(&sub_area_key("Work", "Delivery")), format!("{}domain.work.delivery", ns));
        assert_eq!(iris.get(&Key::Function("email_supplier".into())), format!("{}email_supplier", ns));
        assert_eq!(iris.get(&Key::Source("finance".into())), format!("{}source.finance", ns));
        assert_eq!(iris.field_set("audit_trail"), format!("{}fieldset.audit_trail", ns));
        assert!(iris.declared.is_empty() && iris.problems.is_empty(), "{:?}", iris.declared);
    }

    #[test]
    fn an_area_renamed_with_its_own_iri_keeps_it_and_one_without_does_not() {
        let before = studio("Work\niri: studio:Work", "", "", "", "", "");
        let after = studio("Studio work\niri: studio:Work", "", "", "", "", "");
        assert_eq!(of(&before).get(&Key::Domain("Work".into())), "https://studio.example/terms#Work");
        assert_eq!(of(&after).get(&Key::Domain("Studio work".into())), "https://studio.example/terms#Work");
        let (b, a) = (studio("Work", "", "", "", "", ""), studio("Studio work", "", "", "", "", ""));
        assert_ne!(of(&b).get(&Key::Domain("Work".into())), of(&a).get(&Key::Domain("Studio work".into())));
    }

    #[test]
    fn an_undeclared_prefix_on_the_rest_is_e017_and_a_shared_iri_e016() {
        // what validate turns into E017: one problem each, in the file that says it
        let ont = studio("Work\niri: nope:Work", "iri: nope:Delivery", "iri: nope:Budget", "iri: nope:Email", "iri: nope:Finance", "iri: nope:Audit");
        let iris = of(&ont);
        let mut got: Vec<(String, String)> = iris.problems.clone();
        got.sort();
        let want = [
            ("fields/audit.yaml", "field set `audit_trail`"),
            ("functions/f.yaml", "function `email_supplier`"),
            ("metrics/m.yaml", "metric `budget`"),
            ("ontology.yaml", "area `Work`"),
            ("ontology.yaml", "sub-area `Work / Delivery`"),
            ("sources/s.yaml", "source `finance`"),
        ];
        assert_eq!(got.len(), want.len(), "{:?}", got);
        for ((file, msg), (wf, what)) in got.iter().zip(want) {
            assert_eq!(file, wf, "{}", msg);
            assert!(msg.starts_with(what) && msg.contains("the prefix `nope`, which is not declared"), "{}", msg);
        }
        // an undeclared prefix keeps the derived IRI, as on the rest
        assert_eq!(iris.get(&Key::Metric("budget".into())), "https://lorefile.dev/ns/studio#budget");
        assert!(!iris.declared.contains_key(&Key::Metric("budget".into())));

        // what validate turns into E016: one IRI written on a metric and on an entity's area
        let ont = studio("Work\niri: studio:Budget", "", "iri: studio:Budget", "", "", "");
        let found = clashes(&of(&ont));
        assert_eq!(found.len(), 1, "{:?}", found.iter().map(|c| &c.iri).collect::<Vec<_>>());
        assert_eq!(found[0].iri, "https://studio.example/terms#Budget");
        assert_eq!(found[0].keys, [Key::Metric("budget".into()), Key::Domain("Work".into())]);
        assert!(found[0].declared);
    }
}
