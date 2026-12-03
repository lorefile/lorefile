//! The steps that move a space from one file format to the next (format 5 spec, part E).
//!
//! Format 5 renames two keys that misled (`type:` → `entity:`, `domains:` → `areas:`), reshapes an
//! action's approver (`requires_approval_from:` → `approvals:`), closes two lists of words (a
//! link's `cardinality`, a field's `sensitivity`) and gives four names to keys a source's open
//! settings could already hold. Formats 1 to 4 only added things, so every older space is a valid
//! format 4 space, and the steps 1 → 2, 2 → 3 and 3 → 4 change nothing but the number.
//!
//! The 4 → 5 step is one table (`ROWS` and `RENAMES`), applied in two ways:
//!
//! - to the parsed YAML, here (`up`): a 1.x copy reads a format 4 space through it in memory,
//!   warns W157 and refuses to save until a person runs `lorefile migrate`;
//! - to the text, by `lorefile migrate`, so comments and layout stay (`text`).
//!
//! A test holds them together: for every fixture, the text result, parsed, equals the in-memory
//! result. In a format 5 file the renames never apply silently: a format 4 spelling is E039, in one
//! sentence that names the new word (`spellings`).

use serde_yaml::{Mapping, Value as Yaml};

/// The format these steps move a space to.
pub const TO: u32 = crate::schema::FORMAT;

/// Each key format 4 spelled one way and format 5 another: where it is, format 4's word, format 5's.
pub const RENAMES: [(&str, &str, &str); 6] = [
    ("an entity's file", "type", "entity"),
    ("an entity", "domain", "area"),
    ("a file of entities", "types", "entities"),
    ("ontology.yaml", "domains", "areas"),
    ("an area in ontology.yaml", "types", "entities"),
    ("an action", "requires_approval_from", "approvals"),
];

/// A link's `cardinality` in format 5: one of these, or nothing.
pub const CARDINALITY: [&str; 4] = ["one-to-one", "one-to-many", "many-to-one", "many-to-many"];

/// A field's `sensitivity` in format 5: one of these, or nothing.
pub const SENSITIVITY: [&str; 4] = ["public", "internal", "restricted", "personal"];

/// What `migrate` writes for a field's `sensitivity` it can't read: masks more, never less.
pub const SENSITIVITY_UNREAD: &str = "restricted";

/// The settings a format 4 source may hold that format 5 makes known keys: each is renamed
/// `x_<name>`, so its value is kept and no new key reads it.
pub const SOURCE_KEYS: [&str; 4] = ["private", "retired", "iri", "extra"];

/// The kinds of change the 4 → 5 step makes, as the dry run groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Row {
    /// `format: 4` (or less, or none) becomes `format: 5`. Text only.
    Format,
    /// A key renamed (`RENAMES`).
    Renamed,
    /// `requires_approval_from: <text>` becomes `approvals: [{ by: <text> }]`.
    Approvals,
    /// A `cardinality` read into one of the four words.
    Cardinality,
    /// A `cardinality` that could not be read, moved to `extra.cardinality`. Wants a person.
    CardinalityKept,
    /// A field's `sensitivity` written in another case, made lower case.
    Sensitivity,
    /// A field's `sensitivity` that could not be read, written as `restricted`. Wants a person.
    SensitivityUnread,
    /// A source setting named like a format 5 key, renamed `x_<name>`. Wants a person.
    SourceSetting,
    /// An anchor's value written out where an alias used it. Text only. Wants a person.
    Anchor,
}

impl Row {
    /// Whether a person should look at the line after the move (spec E5).
    pub fn wants_you(&self) -> bool {
        matches!(self, Row::CardinalityKept | Row::SensitivityUnread | Row::SourceSetting | Row::Anchor)
    }
}

/// One step of a path into a parsed file: a key of a mapping, or an item of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Key(String),
    Index(usize),
}

/// One change the step makes in one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub file: String,
    pub row: Row,
    /// The mapping the change is in, from the top of the file, and the key it changes there: what
    /// the text side (`text`) finds the line by.
    pub path: Vec<Seg>,
    pub key: String,
    /// Where, in words: `Order`, `Order.refunds`, `refund_order`, `areas[2]`.
    pub at: String,
    /// The key or value before, and after.
    pub from: String,
    pub to: String,
}

impl Change {
    /// E039's sentence for a rename found in a format 5 file.
    pub fn e039(&self) -> String {
        let new = if self.row == Row::Approvals { "approvals" } else { self.to.as_str() };
        format!("{}: `{}:` is format 4's spelling. Format 5 writes `{}:`.", self.file, self.key, new)
    }

    /// The change in words, for the dry run and the notes.
    pub fn words(&self) -> String {
        match self.row {
            Row::Format => format!("format: {} -> format: {}", self.from, self.to),
            Row::Renamed => format!("{}: -> {}:", self.from, self.to),
            Row::Approvals => format!("requires_approval_from: {} -> approvals: [{{ by: {} }}]", self.from, self.to),
            Row::Cardinality => format!("{}: cardinality {} -> {}", self.at, self.from, self.to),
            Row::CardinalityKept => format!("{}: cardinality `{}` is not one of {}; kept as extra.cardinality, read by no check", self.at, self.from, CARDINALITY.join(", ")),
            Row::Sensitivity => format!("{}: sensitivity {} -> {}", self.at, self.from, self.to),
            Row::SensitivityUnread => format!("{}: sensitivity `{}` is not one of {}; written as `restricted`, which masks its values", self.at, self.from, SENSITIVITY.join(", ")),
            Row::SourceSetting => format!("source {}: setting `{}` renamed `{}` (format 5 gives `{}:` a meaning)", self.at, self.from, self.to, self.from),
            Row::Anchor => format!("{}: anchor `{}` written out where it was used", self.at, self.from),
        }
    }
}

/// The kind of file a parsed value is, by its top keys, in either format's spelling (the loader's
/// own order: a file is known by its top key, never its folder).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Entity,
    Entities,
    Link,
    Links,
    Action,
    Actions,
    Source,
    Sources,
    FieldSet,
    FieldSets,
    Manifest,
    Other,
}

fn kind_of(rel: &str, v: &Yaml) -> Kind {
    let has = |k: &str| v.get(k).is_some();
    let file = std::path::Path::new(rel).file_name().and_then(|f| f.to_str()).unwrap_or("");
    if has("entity") || has("type") {
        Kind::Entity
    } else if has("entities") || has("types") {
        Kind::Entities
    } else if has("relationship") {
        Kind::Link
    } else if has("relationships") {
        Kind::Links
    } else if has("constraints") {
        Kind::Other
    } else if has("action") {
        Kind::Action
    } else if has("actions") {
        Kind::Actions
    } else if has("connection") {
        Kind::Source
    } else if has("sources") {
        Kind::Sources
    } else if has("metrics") || has("functions") {
        Kind::Other
    } else if has("field_set") {
        Kind::FieldSet
    } else if has("field_sets") {
        Kind::FieldSets
    } else if has("metric") || has("function") || has("trust") || has("people") || has("terms") {
        Kind::Other
    } else if file == "ontology.yaml" || file == "ontology.yml" || has("domains") || has("areas") {
        Kind::Manifest
    } else {
        Kind::Other
    }
}

fn key(k: &str) -> Yaml {
    Yaml::String(k.to_string())
}

fn text_of(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `m` with `from` renamed `to`, in place (the order of keys kept), and the value changed by `f`
/// (`None` drops the key). False when `from` isn't there, or `to` already is (nothing changes).
fn rename(m: &mut Mapping, from: &str, to: &str, f: impl FnOnce(Yaml) -> Option<Yaml>) -> bool {
    if !m.contains_key(key(from)) || (from != to && m.contains_key(key(to))) {
        return false;
    }
    let old = std::mem::take(m);
    let mut f = Some(f);
    for (k, v) in old {
        if k.as_str() == Some(from) {
            if let Some(nv) = (f.take().expect("once"))(v) {
                m.insert(key(to), nv);
            }
        } else {
            m.insert(k, v);
        }
    }
    true
}

/// What a `cardinality` reads as in format 5: one of the four words, or `None` when it can't be
/// read. Case, `_` and spaces are spelling (`Many_To_One`); `1:N`, `N:1`, `1:1`, `N:M` too.
pub fn cardinality_word(s: &str) -> Option<&'static str> {
    let t = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
    if let Some(w) = CARDINALITY.iter().find(|w| **w == t) {
        return Some(w);
    }
    let side = |x: &str| match x.trim() {
        "1" | "one" => Some("one"),
        "n" | "m" | "*" | "many" => Some("many"),
        _ => None,
    };
    let (a, b) = t.split_once(':')?;
    let w = format!("{}-to-{}", side(a)?, side(b)?);
    CARDINALITY.iter().find(|x| **x == w).copied()
}

/// What a field's `sensitivity` reads as in format 5: one of the four words, any case.
pub fn sensitivity_word(s: &str) -> Option<&'static str> {
    let t = s.trim().to_ascii_lowercase();
    SENSITIVITY.iter().find(|w| **w == t).copied()
}

struct Walk<'a> {
    file: &'a str,
    /// Apply the rows that read a value (closed words, source settings): a format 4 space. In a
    /// format 5 file only the renames are looked for, and each is E039.
    values: bool,
    out: Vec<Change>,
    /// Where the walk is: the path to the mapping being read.
    path: Vec<Seg>,
}

impl Walk<'_> {
    fn push(&mut self, row: Row, at: &str, key: &str, from: impl Into<String>, to: impl Into<String>) {
        self.out.push(Change { file: self.file.to_string(), row, path: self.path.clone(), key: key.to_string(), at: at.to_string(), from: from.into(), to: to.into() });
    }

    fn renamed(&mut self, m: &mut Mapping, at: &str, from: &str, to: &str) {
        if rename(m, from, to, Some) {
            self.push(Row::Renamed, at, from, from, to);
        }
    }

    /// Run `f` one step further down the path.
    fn into<T>(&mut self, seg: Seg, f: impl FnOnce(&mut Self) -> T) -> T {
        self.path.push(seg);
        let out = f(self);
        self.path.pop();
        out
    }

    fn fields(&mut self, owner: &str, props: Option<&mut Yaml>) {
        if !self.values {
            return;
        }
        let Some(Yaml::Mapping(props)) = props else { return };
        self.path.push(Seg::Key("properties".into()));
        for (name, p) in props.iter_mut() {
            let Yaml::Mapping(p) = p else { continue };
            let fname = name.as_str().unwrap_or("?").to_string();
            let at = format!("{}.{}", owner, fname);
            self.path.push(Seg::Key(fname));
            let Some(v) = p.get(key("sensitivity")).cloned() else {
                self.path.pop();
                continue;
            };
            match v {
                // nothing said: no mask, in either format
                Yaml::Null => {}
                Yaml::String(s) if s.trim().is_empty() => {}
                other => {
                    let said = text_of(&other).unwrap_or_else(|| serde_yaml::to_string(&other).unwrap_or_default().trim().to_string());
                    match sensitivity_word(&said) {
                        Some(w) if w == said => {}
                        Some(w) => {
                            p.insert(key("sensitivity"), Yaml::String(w.into()));
                            self.push(Row::Sensitivity, &at, "sensitivity", said, w);
                        }
                        None => {
                            p.insert(key("sensitivity"), Yaml::String(SENSITIVITY_UNREAD.into()));
                            self.push(Row::SensitivityUnread, &at, "sensitivity", said, SENSITIVITY_UNREAD);
                        }
                    }
                }
            }
            self.path.pop();
        }
        self.path.pop();
    }

    fn link(&mut self, at: &str, l: &mut Yaml) {
        let Yaml::Mapping(m) = l else { return };
        if self.values {
            if let Some(v) = m.get(key("cardinality")).cloned() {
                match text_of(&v) {
                    None if v.is_null() => {}
                    Some(s) if s.trim().is_empty() => {}
                    Some(s) => match cardinality_word(&s) {
                        Some(w) if w == s => {}
                        Some(w) => {
                            m.insert(key("cardinality"), Yaml::String(w.into()));
                            self.push(Row::Cardinality, at, "cardinality", s, w);
                        }
                        None => {
                            m.remove(key("cardinality"));
                            let extra = m.entry(key("extra")).or_insert_with(|| Yaml::Mapping(Mapping::new()));
                            if let Yaml::Mapping(e) = extra {
                                e.insert(key("cardinality"), Yaml::String(s.clone()));
                            }
                            self.push(Row::CardinalityKept, at, "cardinality", s, "extra.cardinality");
                        }
                    },
                    None => {}
                }
            }
        }
        self.fields(at, m.get_mut(key("properties")));
    }

    fn entity(&mut self, e: &mut Yaml) {
        let Yaml::Mapping(m) = e else { return };
        let name = m.get(key("entity")).or_else(|| m.get(key("type"))).and_then(text_of).unwrap_or_else(|| "?".into());
        self.renamed(m, &name, "type", "entity");
        self.renamed(m, &name, "domain", "area");
        self.fields(&name, m.get_mut(key("properties")));
        if let Some(Yaml::Mapping(links)) = m.get_mut(key("relationships")) {
            self.path.push(Seg::Key("relationships".into()));
            for (k, l) in links.iter_mut() {
                let lname = k.as_str().unwrap_or("?").to_string();
                let at = format!("{}.{}", name, lname);
                self.into(Seg::Key(lname), |w| w.link(&at, l));
            }
            self.path.pop();
        }
    }

    fn action(&mut self, a: &mut Yaml) {
        let Yaml::Mapping(m) = a else { return };
        let name = m.get(key("action")).and_then(text_of).unwrap_or_else(|| "?".into());
        let Some(old) = m.get(key("requires_approval_from")).cloned() else { return };
        let said = text_of(&old);
        let changed = rename(m, "requires_approval_from", "approvals", |v| {
            let t = text_of(&v)?;
            if t.trim().is_empty() {
                return None;
            }
            let mut entry = Mapping::new();
            entry.insert(key("by"), Yaml::String(t));
            Some(Yaml::Sequence(vec![Yaml::Mapping(entry)]))
        });
        if changed {
            let t = said.unwrap_or_default();
            self.push(Row::Approvals, &name, "requires_approval_from", t.clone(), t);
        }
    }

    fn source(&mut self, s: &mut Yaml) {
        if !self.values {
            return;
        }
        let Yaml::Mapping(m) = s else { return };
        let name = m.get(key("connection")).and_then(text_of).unwrap_or_else(|| "?".into());
        for k in SOURCE_KEYS {
            let mut to = format!("x_{}", k);
            while m.contains_key(key(&to)) {
                to = format!("x_{}", to);
            }
            if rename(m, k, &to, Some) {
                self.push(Row::SourceSetting, &name, k, k, to);
            }
        }
    }

    fn manifest(&mut self, v: &mut Yaml) {
        let Yaml::Mapping(m) = v else { return };
        self.renamed(m, "ontology.yaml", "domains", "areas");
        if let Some(Yaml::Sequence(areas)) = m.get_mut(key("areas")) {
            self.path.push(Seg::Key("areas".into()));
            for (i, a) in areas.iter_mut().enumerate() {
                if let Yaml::Mapping(am) = a {
                    let at = am.get(key("name")).and_then(text_of).unwrap_or_else(|| format!("areas[{}]", i + 1));
                    self.into(Seg::Index(i), |w| w.renamed(am, &at, "types", "entities"));
                }
            }
            self.path.pop();
        }
    }

    fn each(&mut self, v: &mut Yaml, list: &str, f: fn(&mut Self, &mut Yaml)) {
        if let Some(Yaml::Sequence(items)) = v.get_mut(list) {
            self.path.push(Seg::Key(list.into()));
            for (n, i) in items.iter_mut().enumerate() {
                self.into(Seg::Index(n), |w| f(w, i));
            }
            self.path.pop();
        }
    }

    fn file(&mut self, rel: &str, v: &mut Yaml) {
        match kind_of(rel, v) {
            Kind::Entity => self.entity(v),
            Kind::Entities => {
                if let Yaml::Mapping(m) = v {
                    self.renamed(m, "file", "types", "entities");
                }
                self.each(v, "entities", Self::entity);
            }
            Kind::Link => {
                let at = v.get("relationship").and_then(text_of).unwrap_or_else(|| "?".into());
                self.link(&at, v);
            }
            Kind::Links => {
                if let Some(Yaml::Sequence(items)) = v.get_mut("relationships") {
                    self.path.push(Seg::Key("relationships".into()));
                    for (n, l) in items.iter_mut().enumerate() {
                        let at = l.get("relationship").and_then(text_of).unwrap_or_else(|| "?".into());
                        self.into(Seg::Index(n), |w| w.link(&at, l));
                    }
                    self.path.pop();
                }
            }
            Kind::Action => self.action(v),
            Kind::Actions => self.each(v, "actions", Self::action),
            Kind::Source => self.source(v),
            Kind::Sources => self.each(v, "sources", Self::source),
            Kind::FieldSet => {
                let at = v.get("field_set").and_then(text_of).unwrap_or_else(|| "?".into());
                let props = v.get_mut("properties");
                self.fields(&at, props);
            }
            Kind::FieldSets => {
                if let Some(Yaml::Sequence(items)) = v.get_mut("field_sets") {
                    self.path.push(Seg::Key("field_sets".into()));
                    for (n, s) in items.iter_mut().enumerate() {
                        let at = s.get("field_set").and_then(text_of).unwrap_or_else(|| "?".into());
                        self.into(Seg::Index(n), |w| {
                            let props = s.get_mut("properties");
                            w.fields(&at, props)
                        });
                    }
                    self.path.pop();
                }
            }
            Kind::Manifest => self.manifest(v),
            Kind::Other => {}
        }
    }
}

/// The 4 → 5 step on one parsed file of a format 4 (or older) space, in place: every row of the
/// table. What changed comes back, for the dry run and the notes. A file that has nothing to move
/// comes back unchanged with no changes.
pub fn up(rel: &str, v: &mut Yaml) -> Vec<Change> {
    let mut w = Walk { file: rel, values: true, out: Vec::new(), path: Vec::new() };
    w.file(rel, v);
    w.out
}

/// The format 4 spellings a file of a format 5 space still uses, each with E039's sentence. The
/// value is renamed in place as well, so the file still loads and E039 is the only thing said
/// about it (no "unknown field" beside it).
pub fn spellings(rel: &str, v: &mut Yaml) -> Vec<Change> {
    let mut w = Walk { file: rel, values: false, out: Vec::new(), path: Vec::new() };
    w.file(rel, v);
    w.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Yaml {
        serde_yaml::from_str(s).unwrap()
    }

    #[test]
    fn an_entity_file_is_renamed_in_place() {
        let mut v = y("type: Order\ndescription: One order.\ndomain: Orders / Returns\nproperties:\n  order_id: { type: string, key: true }\n");
        let ch = up("types/order.yaml", &mut v);
        assert_eq!(v, y("entity: Order\ndescription: One order.\narea: Orders / Returns\nproperties:\n  order_id: { type: string, key: true }\n"));
        let keys: Vec<&str> = v.as_mapping().unwrap().keys().filter_map(|k| k.as_str()).collect();
        assert_eq!(keys, ["entity", "description", "area", "properties"], "the order of keys is kept");
        assert_eq!(ch.iter().map(|c| (c.from.as_str(), c.to.as_str())).collect::<Vec<_>>(), [("type", "entity"), ("domain", "area")]);
    }

    #[test]
    fn a_field_type_never_moves() {
        let mut v = y("types:\n  - type: A\n    properties: { x: { type: string } }\n  - type: B\n");
        up("types/all.yaml", &mut v);
        assert_eq!(v, y("entities:\n  - entity: A\n    properties: { x: { type: string } }\n  - entity: B\n"));
    }

    #[test]
    fn the_manifest_and_its_areas() {
        let mut v = y("name: shop\nformat: 4\ndomains:\n  - name: Orders\n    types: [Order, Refund]\n    areas:\n      - name: Returns\n");
        up("ontology.yaml", &mut v);
        assert_eq!(v, y("name: shop\nformat: 4\nareas:\n  - name: Orders\n    entities: [Order, Refund]\n    areas:\n      - name: Returns\n"));
    }

    #[test]
    fn an_approver_becomes_one_entry_and_an_empty_one_goes() {
        let mut v = y("action: refund_order\nrequires_approval_from: Nobody under $50; Store manager up to $500; Owner above\nside_effects: money\n");
        let ch = up("actions/refund_order.yaml", &mut v);
        assert_eq!(v, y("action: refund_order\napprovals:\n  - by: Nobody under $50; Store manager up to $500; Owner above\nside_effects: money\n"));
        assert_eq!(ch[0].row, Row::Approvals);
        let mut v = y("actions:\n  - action: a\n    requires_approval_from: ''\n  - action: b\n    requires_approval_from: Owner\n");
        up("actions/all.yaml", &mut v);
        assert_eq!(v, y("actions:\n  - action: a\n  - action: b\n    approvals: [{ by: Owner }]\n"));
    }

    #[test]
    fn cardinality_read_or_kept_in_extra() {
        assert_eq!(cardinality_word("1:N"), Some("one-to-many"));
        assert_eq!(cardinality_word("one_to_many"), Some("one-to-many"));
        assert_eq!(cardinality_word("Many-To-One"), Some("many-to-one"));
        assert_eq!(cardinality_word("n:m"), Some("many-to-many"));
        assert_eq!(cardinality_word("one-many"), None, "the spec's own example of a word it can't read");
        let mut v = y("type: Order\nrelationships:\n  refunds: { to: Refund, cardinality: 1:N }\n  notes: { to: Note, cardinality: \"usually one, sometimes two\" }\n  lines: { to: Line, cardinality: one-to-many }\n");
        let ch = up("types/order.yaml", &mut v);
        assert_eq!(v["relationships"]["refunds"]["cardinality"], y("one-to-many"));
        assert_eq!(v["relationships"]["notes"].get("cardinality"), None);
        assert_eq!(v["relationships"]["notes"]["extra"]["cardinality"], y("usually one, sometimes two"));
        assert!(ch.iter().any(|c| c.row == Row::CardinalityKept && c.at == "Order.notes" && c.row.wants_you()));
        assert!(!ch.iter().any(|c| c.at == "Order.lines"), "a word already right is not a change");
    }

    #[test]
    fn sensitivity_lowered_or_restricted() {
        let mut v = y("type: Client\nproperties:\n  email: { type: string, sensitivity: Personal }\n  note: { type: string, sensitivity: persnal }\n  name: { type: string, sensitivity: internal }\n");
        let ch = up("types/client.yaml", &mut v);
        assert_eq!(v["properties"]["email"]["sensitivity"], y("personal"));
        assert_eq!(v["properties"]["note"]["sensitivity"], y("restricted"), "masks more, never less");
        assert_eq!(ch.len(), 3, "{:?}", ch);
        let mut v = y("field_set: contact\nproperties:\n  phone: { type: string, sensitivity: secret }\n");
        up("fields/contact.yaml", &mut v);
        assert_eq!(v["properties"]["phone"]["sensitivity"], y("restricted"));
    }

    #[test]
    fn a_source_setting_named_like_a_new_key() {
        let mut v = y("connection: shop\nkind: postgres\nextra: yes\niri: x\nx_iri: taken\n");
        let ch = up("sources/shop.yaml", &mut v);
        assert_eq!(v, y("connection: shop\nkind: postgres\nx_extra: yes\nx_x_iri: x\nx_iri: taken\n"));
        assert_eq!(ch.len(), 2);
    }

    #[test]
    fn a_format_5_file_gets_e039_and_still_loads() {
        let mut v = y("type: Order\ndomain: Orders\nproperties:\n  a: { type: string, sensitivity: persnal }\nrelationships:\n  r: { to: R, cardinality: one-many }\n");
        let ch = spellings("types/order.yaml", &mut v);
        assert_eq!(ch.iter().map(|c| c.e039()).collect::<Vec<_>>(), ["types/order.yaml: `type:` is format 4's spelling. Format 5 writes `entity:`.", "types/order.yaml: `domain:` is format 4's spelling. Format 5 writes `area:`."]);
        assert_eq!(v["entity"], y("Order"));
        assert_eq!(v["properties"]["a"]["sensitivity"], y("persnal"), "closed words are not rewritten in format 5: E042 says so");
        assert_eq!(v["relationships"]["r"]["cardinality"], y("one-many"));
        let mut v = y("entity: Order\narea: Orders\n");
        assert!(spellings("types/order.yaml", &mut v).is_empty());
    }

    #[test]
    fn nothing_else_moves() {
        for t in ["metric: m\nsource: { connection: c, table: t }\n", "constraints:\n  - { id: A-1, name: n, applies_to: Order, rule: 'true' }\n", "terms:\n  - { term: x, means: Order }\n", "trust: {}\n"] {
            let mut v = y(t);
            let before = v.clone();
            assert!(up("x.yaml", &mut v).is_empty());
            assert_eq!(v, before);
        }
    }

}
