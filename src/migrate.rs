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
//! - to the parsed YAML, here (`up`): a 0.4.x copy reads a format 4 space through it in memory,
//!   warns W157 and refuses to save until a person runs `lorefile migrate`;
//! - to the text, by `lorefile migrate`, so comments and layout stay (`text`).
//!
//! A test holds them together: for every fixture, the text result, parsed, equals the in-memory
//! result. In a format 5 file the renames never apply silently: a format 4 spelling is E039, in one
//! sentence that names the new word (`spellings`).
//!
//! Two more steps run on disk only (`tidy`), because neither changes what the space means and a
//! format 4 space read in memory keeps what 0.3.x said of it: a key format 4 kept and never read
//! (W165) is taken out, and an approver written `Nobody` in other capitals is written as the kept
//! word `nobody`.

use serde_yaml::{Mapping, Value as Yaml};

/// The format these steps move a space to.
pub const TO: u32 = crate::schema::FORMAT;

/// Each key format 4 spelled one way and format 5 another: where it is, format 4's word, format 5's.
/// The walk below applies them; a test holds the walk to this table.
#[cfg_attr(not(test), allow(dead_code))]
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
    // matched but never made: the move refuses a file with an anchor instead (as a library the
    // crate's dead-code pass sees it; as a program it did not)
    #[allow(dead_code)]
    Anchor,
    /// A key format 4 kept and never read (W165), beside a conversion's `divide_by` or in a param
    /// declaration, taken out: format 5 refuses it. On disk only (`tidy`). Wants a person.
    Unread,
}

impl Row {
    /// Whether a person should look at the line after the move (spec E5).
    pub fn wants_you(&self) -> bool {
        matches!(self, Row::CardinalityKept | Row::SensitivityUnread | Row::SourceSetting | Row::Anchor | Row::Unread)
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
            Row::Approvals if self.to.trim().is_empty() => format!("requires_approval_from: {} -> taken out (it named no one)", if flat(&self.from).is_empty() { "''".to_string() } else { flat(&self.from) }),
            Row::Approvals => format!("requires_approval_from: {} -> approvals: [{{ by: {} }}]", flat(&self.from), flat(&self.to)),
            Row::Cardinality => format!("{}: cardinality {} -> {}", self.at, self.from, self.to),
            Row::CardinalityKept => format!("{}: cardinality `{}` is not one of {}; kept as extra.cardinality, read by no check", self.at, self.from, CARDINALITY.join(", ")),
            Row::Sensitivity => format!("{}: sensitivity {} -> {}", self.at, self.from, self.to),
            Row::SensitivityUnread => format!("{}: sensitivity `{}` is not one of {}; written as `restricted`, which masks its values", self.at, self.from, SENSITIVITY.join(", ")),
            Row::SourceSetting => format!("source {}: setting `{}` renamed `{}` (format 5 gives `{}:` a meaning)", self.at, self.from, self.to, self.from),
            Row::Anchor => format!("{}: anchor `{}` written out where it was used", self.at, self.from),
            Row::Unread => format!("{}: `{}:` taken out; Lorefile never read it (W165), and format 5 refuses it", self.at, self.from),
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

/// Text on one line, for the dry run's layout: a value written over several lines (a block
/// scalar) has its line breaks and runs of spaces said as one space.
fn flat(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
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

/// The 4 → 5 step on one definition of a known kind, as parsed YAML: `entity`, `field` (one field's
/// long form), `link`, `action`, `source`, `field_set` or `manifest`. What an import reads from an
/// older export, where a definition comes without its file (spec E7: "Importing it into 0.4 runs the
/// same steps on the way in").
pub fn up_one(kind: &str, v: &mut Yaml) -> Vec<Change> {
    let mut w = Walk { file: kind, values: true, out: Vec::new(), path: Vec::new() };
    match kind {
        "entity" => w.entity(v),
        "field" => {
            let mut m = Mapping::new();
            m.insert(key("f"), std::mem::take(v));
            let mut props = Yaml::Mapping(m);
            w.fields("field", Some(&mut props));
            if let Some(back) = props.get_mut("f") {
                *v = std::mem::take(back);
            }
        }
        "link" => w.link("link", v),
        "action" => w.action(v),
        "source" => w.source(v),
        "field_set" => {
            let props = v.get_mut("properties");
            w.fields("field set", props);
        }
        "manifest" => w.manifest(v),
        _ => {}
    }
    w.out
}

/// `up_one` on a JSON value (an export's definitions are JSON): unchanged when it can't be read.
pub fn up_json(kind: &str, j: &mut serde_json::Value) {
    if let Ok(mut y) = serde_yaml::to_value(&*j) {
        if !up_one(kind, &mut y).is_empty() {
            if let Ok(back) = serde_json::to_value(&y) {
                *j = back;
            }
        }
    }
}

/// The format 4 spellings a file of a format 5 space still uses, each with E039's sentence. The
/// value is renamed in place as well, so the file still loads and E039 is the only thing said
/// about it (no "unknown field" beside it).
pub fn spellings(rel: &str, v: &mut Yaml) -> Vec<Change> {
    let mut w = Walk { file: rel, values: false, out: Vec::new(), path: Vec::new() };
    w.file(rel, v);
    w.out
}

/// The value at `path` in a parsed file.
fn node_mut<'a>(v: &'a mut Yaml, path: &[Seg]) -> Option<&'a mut Yaml> {
    let mut cur = v;
    for s in path {
        cur = match s {
            Seg::Key(k) => cur.get_mut(k.as_str())?,
            Seg::Index(i) => cur.get_mut(*i)?,
        };
    }
    Some(cur)
}

/// The steps `lorefile migrate` takes on disk only, after the table (`up`), on one file already
/// moved in `v`. Neither changes what the space means, so a format 4 space read in memory keeps
/// what 0.3.x said about it (W165, and an approver's text as written):
///
/// - a key format 4 kept and never read (W165), beside a conversion's `divide_by` or in a param
///   declaration in the manifest, is taken out: format 5 refuses it, and W165 already said it did
///   nothing (0.4.0 review, O3). Each is listed for a person;
/// - an approver written as the word nobody in other capitals (`Nobody`, `NOBODY`) is written as the
///   kept word, `nobody`: in format 5 it means no one approves, and the check names no approver
///   (0.4.0 review, E7). Its `Approvals` change in `changes` says `nobody` as its new text. With
///   `--nobody-words` (#35), so is one written `none`, `n/a` or `no one` (W160's words).
fn tidy(manifest: bool, v: &mut Yaml, changes: &mut [Change], opts: &Options) -> Vec<Change> {
    for c in changes.iter_mut().filter(|c| c.row == Row::Approvals) {
        let said = c.from.trim();
        if (said.eq_ignore_ascii_case(crate::schema::NOBODY) && c.from != crate::schema::NOBODY) || (opts.nobody_words && crate::approvals::no_one_word(said)) {
            if let Some(Yaml::Mapping(entry)) = node_mut(v, &c.path).and_then(|a| a.get_mut("approvals")).and_then(|l| l.get_mut(0)) {
                entry.insert(key("by"), key(crate::schema::NOBODY));
                c.to = crate::schema::NOBODY.to_string();
            }
        }
    }
    let mut out = Vec::new();
    let mut unread = |path: Vec<Seg>, m: &mut Mapping, keep: &dyn Fn(&str) -> bool, at: String| {
        let extra: Vec<String> = m.keys().filter_map(|k| k.as_str()).filter(|k| !keep(k)).map(str::to_string).collect();
        for k in extra {
            m.shift_remove(k.as_str());
            out.push(Change { file: String::new(), row: Row::Unread, path: path.clone(), key: k.clone(), at: at.clone(), from: k, to: String::new() });
        }
    };
    // a conversion's keys beside `divide_by`, on every binding of every entity in the file
    let entities: Vec<Vec<Seg>> = if v.get("entity").is_some() {
        vec![vec![]]
    } else {
        let n = v.get("entities").and_then(|l| l.as_sequence()).map(|l| l.len()).unwrap_or(0);
        (0..n).map(|i| vec![Seg::Key("entities".into()), Seg::Index(i)]).collect()
    };
    for at in entities {
        let Some(e) = node_mut(v, &at) else { continue };
        let name = e.get("entity").and_then(text_of).unwrap_or_else(|| "?".into());
        let mut bindings: Vec<(Vec<Seg>, String)> = Vec::new();
        for (k, which) in [("source", "binding"), ("sample", "sample")] {
            if e.get(k).is_some() {
                bindings.push((vec![Seg::Key(k.into())], which.to_string()));
            }
        }
        for i in 0..e.get("copies").and_then(|l| l.as_sequence()).map(|l| l.len()).unwrap_or(0) {
            bindings.push((vec![Seg::Key("copies".into()), Seg::Index(i)], format!("copy {}", i + 1)));
        }
        for (b, which) in bindings {
            let Some(Yaml::Mapping(conv)) = node_mut(e, &b).and_then(|x| x.get_mut("convert")) else { continue };
            for (field, c) in conv.iter_mut() {
                let Yaml::Mapping(m) = c else { continue };
                if !m.contains_key("divide_by") {
                    continue;
                }
                let field = field.as_str().unwrap_or("?").to_string();
                let path: Vec<Seg> = at.iter().chain(b.iter()).cloned().chain([Seg::Key("convert".into()), Seg::Key(field.clone())]).collect();
                unread(path, m, &|k| k == "divide_by", format!("{}, the conversion of `{}` in its {}", name, field, which));
            }
        }
    }
    // a param declaration's keys a param doesn't take, in the manifest
    if manifest {
        if let Some(Yaml::Mapping(params)) = v.get_mut("params") {
            for (name, decl) in params.iter_mut() {
                let Yaml::Mapping(m) = decl else { continue };
                let name = name.as_str().unwrap_or("?").to_string();
                unread(vec![Seg::Key("params".into()), Seg::Key(name.clone())], m, &|k| crate::compose::PARAM_KEYS.contains(&k), format!("param `{}`", name));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The same table, applied to text (`lorefile migrate`)
// ---------------------------------------------------------------------------

/// One file moved as text: the new text, what changed, and whether it had to be written again in
/// full (its comments and layout not kept: listed for a person).
#[derive(Debug, Clone)]
pub struct Moved {
    pub text: String,
    pub changes: Vec<Change>,
    pub rewritten: bool,
}

/// The 4 → 5 step on one file's text, keeping every other line, comment and blank line as written.
/// `manifest` is the space's `ontology.yaml`, which also gets `format: 5`. The result, parsed, is
/// checked against the same step run on the parsed file (`up`): where a line can't be moved as
/// text, the file is written again in full from the parsed result, and `rewritten` says so.
// the move itself calls `text_with`; the tests (here and in sheets) read the table through this
#[cfg_attr(not(test), allow(dead_code))]
pub fn text(rel: &str, text: &str, manifest: bool) -> Result<Moved, String> {
    text_with(rel, text, manifest, &Options::default())
}

/// What a person asked of the move beyond the table (#35).
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Write an approver given as none, n/a or no one (any capitals) as the kept word `nobody`.
    pub nobody_words: bool,
}

/// `text`, with what the person asked of the move (`--nobody-words`).
pub fn text_with(rel: &str, text: &str, manifest: bool, opts: &Options) -> Result<Moved, String> {
    // plain YAML (D7): an anchor's value is written out (the file is written again in full); a tag,
    // a merge key or a second document stops the move with its line, for a person to take out
    let found = crate::plainyaml::e043(rel, text);
    if let Some(p) = found.iter().find(|p| !matches!(p.construct, crate::plainyaml::Construct::Anchor(_) | crate::plainyaml::Construct::Alias(_))) {
        return Err(format!("{} Take it out by hand, then move the space.", p.sentence()));
    }
    let anchors = !found.is_empty();
    // a file nested past what the parser reads in fair time is refused before it is parsed (S7)
    if let Some(s) = crate::plainyaml::too_deep(rel, text) {
        return Err(s);
    }
    let parsed: Yaml = serde_yaml::from_str(text).map_err(|e| format!("{}: invalid YAML: {}", rel, e))?;
    let mut want = parsed.clone();
    let mut changes = up(rel, &mut want);
    let tidied = tidy(manifest, &mut want, &mut changes, opts);
    changes.extend(tidied.into_iter().map(|mut c| {
        c.file = rel.to_string();
        c
    }));
    if manifest {
        let was = parsed.get("format").and_then(text_of).unwrap_or_else(|| "none".into());
        if let Yaml::Mapping(m) = &mut want {
            m.insert(key("format"), Yaml::Number(TO.into()));
        }
        changes.insert(0, Change { file: rel.to_string(), row: Row::Format, path: vec![], key: "format".into(), at: rel.to_string(), from: was, to: TO.to_string() });
    }
    if changes.is_empty() && !manifest && !anchors {
        return Ok(Moved { text: text.to_string(), changes, rewritten: false });
    }
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut ok = true;
    // last change first: a change never moves the lines of one before it in the file
    let mut order: Vec<&Change> = changes.iter().collect();
    order.sort_by_key(|c| std::cmp::Reverse(locate::line_of(&lines, &c.path, &c.key).unwrap_or(0)));
    for c in order.into_iter().filter(|c| c.row != Row::Format) {
        if locate::apply(&mut lines, c).is_err() {
            ok = false;
            break;
        }
    }
    if ok && manifest && locate::set_format(&mut lines).is_err() {
        ok = false;
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') || !out.ends_with('\n') {
        out.push('\n');
    }
    let same = ok && !anchors && serde_yaml::from_str::<Yaml>(&out).map(|v| v == want).unwrap_or(false);
    if same {
        return Ok(Moved { text: out, changes, rewritten: false });
    }
    // written again in full, in the file's own indent and list style (#63)
    let full = crate::patch::write_yaml(text, &want).map_err(|e| format!("{}: {}", rel, e))?;
    Ok(Moved { text: full, changes, rewritten: true })
}

/// Where a key is written in a file's text, for the layouts Lorefile files use: block mappings and
/// lists, and flow mappings and lists on one line. Anything else is an error, and `text` writes the
/// file again in full.
mod locate {
    use super::{Change, Row, Seg};

    #[derive(Debug, Clone, Copy)]
    enum Node {
        /// A block mapping: keys at `indent`, on lines `start..end`; a list item's first key sits on
        /// its dash line (`dash`).
        Map { indent: usize, start: usize, end: usize, dash: Option<usize> },
        /// A block list: items `- ` at `indent`, on lines `start..end`.
        List { indent: usize, start: usize, end: usize },
        /// `{ … }` on one line: the bytes between the braces.
        FlowMap { line: usize, open: usize, close: usize },
        /// `[ … ]` on one line.
        FlowList { line: usize, open: usize, close: usize },
    }

    fn indent(l: &str) -> usize {
        l.len() - l.trim_start().len()
    }

    fn is_content(l: &str) -> bool {
        let t = l.trim();
        !t.is_empty() && !t.starts_with('#')
    }

    /// The end of a value's text on its line: before a ` #` comment outside quotes.
    fn value_end(l: &str, from: usize) -> usize {
        let b = l.as_bytes();
        let (mut sq, mut dq) = (false, false);
        let mut i = from;
        while i < b.len() {
            match b[i] {
                b'\'' if !dq => sq = !sq,
                b'"' if !sq => dq = !dq,
                b'\\' if dq => i += 1,
                b'#' if !sq && !dq && i > 0 && (b[i - 1] == b' ' || b[i - 1] == b'\t') => return l[..i].trim_end().len(),
                _ => {}
            }
            i += 1;
        }
        l.trim_end().len()
    }

    /// The matching close of the bracket at `open` on one line, outside quotes.
    fn close_of(l: &str, open: usize) -> Option<usize> {
        let b = l.as_bytes();
        let (mut depth, mut sq, mut dq) = (0i32, false, false);
        let mut i = open;
        while i < b.len() {
            match b[i] {
                b'\'' if !dq => sq = !sq,
                b'"' if !sq => dq = !dq,
                b'\\' if dq => i += 1,
                b'{' | b'[' if !sq && !dq => depth += 1,
                b'}' | b']' if !sq && !dq => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// The entries of a flow collection's inside: byte ranges, split at commas outside quotes and
    /// brackets, trimmed.
    fn entries(l: &str, open: usize, close: usize) -> Vec<(usize, usize)> {
        let b = l.as_bytes();
        let (mut depth, mut sq, mut dq) = (0i32, false, false);
        let mut out = Vec::new();
        let mut start = open + 1;
        let mut i = open + 1;
        let push = |s: usize, e: usize, out: &mut Vec<(usize, usize)>| {
            let piece = &l[s..e];
            let lead = piece.len() - piece.trim_start().len();
            let tl = piece.trim().len();
            if tl > 0 {
                out.push((s + lead, s + lead + tl));
            }
        };
        while i < close {
            match b[i] {
                b'\'' if !dq => sq = !sq,
                b'"' if !sq => dq = !dq,
                b'\\' if dq => i += 1,
                b'{' | b'[' if !sq && !dq => depth += 1,
                b'}' | b']' if !sq && !dq => depth -= 1,
                b',' if !sq && !dq && depth == 0 => {
                    push(start, i, &mut out);
                    start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        push(start, close, &mut out);
        out
    }

    /// In a `key: value` piece of text starting at `at`: where the key ends (the colon) when the key
    /// is `k`.
    fn key_at(l: &str, at: usize, k: &str) -> Option<usize> {
        let rest = &l[at..];
        let unq = rest.strip_prefix(k).filter(|r| r.starts_with(':'))?;
        let after = &unq[1..];
        (after.is_empty() || after.starts_with(' ') || after.starts_with('\t')).then_some(at + k.len())
    }

    /// The block node that starts after a key line `i` whose value is empty (indent `ki`), within `end`.
    fn block_child(lines: &[String], i: usize, ki: usize, end: usize) -> Result<Node, String> {
        let j = (i + 1..end).find(|j| is_content(&lines[*j])).ok_or("an empty value")?;
        let ci = indent(&lines[j]);
        let list = lines[j].trim_start().starts_with("- ") || lines[j].trim() == "-";
        if ci < ki || (ci == ki && !list) {
            return Err("an empty value".into());
        }
        let stop = (j + 1..end)
            .find(|x| {
                let l = &lines[*x];
                is_content(l) && (indent(l) < ci || (indent(l) == ci && list && !(l.trim_start().starts_with("- ") || l.trim() == "-")))
            })
            .unwrap_or(end);
        Ok(if list { Node::List { indent: ci, start: j, end: stop } } else { Node::Map { indent: ci, start: j, end: stop, dash: None } })
    }

    /// Where `k` is written in a block mapping: its line and the byte where its key starts.
    fn find_key(lines: &[String], n: Node, k: &str) -> Option<(usize, usize)> {
        let Node::Map { indent: ki, start, end, dash } = n else { return None };
        for (i, l) in lines.iter().enumerate().take(end).skip(start) {
            if !is_content(l) {
                continue;
            }
            if indent(l) == ki && key_at(l, ki, k).is_some() {
                return Some((i, ki));
            }
            if dash == Some(i) {
                let at = ki;
                if l.len() > at && key_at(l, at, k).is_some() {
                    return Some((i, at));
                }
            }
        }
        None
    }

    fn child(lines: &[String], n: Node, seg: &Seg) -> Result<Node, String> {
        match (n, seg) {
            (Node::Map { end, .. }, Seg::Key(k)) => {
                let (i, at) = find_key(lines, n, k).ok_or_else(|| format!("no `{}:` line", k))?;
                let l = &lines[i];
                let v0 = at + k.len() + 1;
                let v = l[v0..].trim_start();
                let vat = l.len() - v.len();
                if v.is_empty() || v.starts_with('#') {
                    block_child(lines, i, at, end)
                } else if v.starts_with('{') {
                    let c = close_of(l, vat).ok_or("a flow mapping over several lines")?;
                    Ok(Node::FlowMap { line: i, open: vat, close: c })
                } else if v.starts_with('[') {
                    let c = close_of(l, vat).ok_or("a flow list over several lines")?;
                    Ok(Node::FlowList { line: i, open: vat, close: c })
                } else {
                    Err(format!("`{}` holds a value, not a mapping", k))
                }
            }
            (Node::List { indent: di, start, end }, Seg::Index(want)) => {
                let items: Vec<usize> = (start..end).filter(|x| indent(&lines[*x]) == di && (lines[*x].trim_start().starts_with("- ") || lines[*x].trim() == "-")).collect();
                let i = *items.get(*want).ok_or("no such item")?;
                let next = items.get(*want + 1).copied().unwrap_or(end);
                let l = &lines[i];
                let after = &l[di + 1..];
                let at = di + 1 + (after.len() - after.trim_start().len());
                if l[at..].starts_with('{') {
                    let c = close_of(l, at).ok_or("a flow mapping over several lines")?;
                    Ok(Node::FlowMap { line: i, open: at, close: c })
                } else if at >= l.len() {
                    // `-` alone, its mapping on the lines below
                    block_child(lines, i, di, next)
                } else {
                    Ok(Node::Map { indent: at, start: i, end: next, dash: Some(i) })
                }
            }
            (Node::FlowMap { line, open, close }, Seg::Key(k)) => {
                let l = &lines[line];
                let (s, e) = entries(l, open, close).into_iter().find(|(s, _)| key_at(l, *s, k).is_some()).ok_or_else(|| format!("no `{}:` in a flow mapping", k))?;
                let v = l[s + k.len() + 1..e].trim_start();
                let vat = e - v.len();
                if v.starts_with('{') {
                    Ok(Node::FlowMap { line, open: vat, close: close_of(l, vat).ok_or("unclosed")? })
                } else if v.starts_with('[') {
                    Ok(Node::FlowList { line, open: vat, close: close_of(l, vat).ok_or("unclosed")? })
                } else {
                    Err(format!("`{}` holds a value", k))
                }
            }
            (Node::FlowList { line, open, close }, Seg::Index(want)) => {
                let l = &lines[line];
                let (s, _) = *entries(l, open, close).get(*want).ok_or("no such item")?;
                if l[s..].starts_with('{') {
                    Ok(Node::FlowMap { line, open: s, close: close_of(l, s).ok_or("unclosed")? })
                } else {
                    Err("a list item that is not a mapping".into())
                }
            }
            _ => Err("the file's layout does not match its keys".into()),
        }
    }

    fn node_at(lines: &[String], path: &[Seg]) -> Result<Node, String> {
        let mut n = Node::Map { indent: 0, start: 0, end: lines.len(), dash: None };
        for seg in path {
            n = child(lines, n, seg)?;
        }
        Ok(n)
    }

    /// The line a change is on, to apply changes from the bottom of the file up.
    pub fn line_of(lines: &[String], path: &[Seg], k: &str) -> Option<usize> {
        match node_at(lines, path).ok()? {
            n @ Node::Map { .. } => find_key(lines, n, k).map(|(i, _)| i),
            Node::FlowMap { line, .. } | Node::FlowList { line, .. } => Some(line),
            Node::List { start, .. } => Some(start),
        }
    }

    /// The value written after `k:` in a flow mapping: its byte range.
    fn flow_value(l: &str, open: usize, close: usize, k: &str) -> Option<(usize, usize, usize)> {
        let (s, e) = entries(l, open, close).into_iter().find(|(s, _)| key_at(l, *s, k).is_some())?;
        let v0 = s + k.len() + 1;
        let lead = l[v0..e].len() - l[v0..e].trim_start().len();
        Some((s, v0 + lead, e))
    }

    /// The lines that continue a block key's value below it (a block scalar, a plain value over
    /// several lines): up to the next line of content not more indented than the key.
    fn continuation(lines: &[String], i: usize, ki: usize, end: usize) -> usize {
        let mut stop = i + 1;
        while stop < end && !(is_content(&lines[stop]) && indent(&lines[stop]) <= ki) {
            stop += 1;
        }
        while stop > i + 1 && lines[stop - 1].trim().is_empty() {
            stop -= 1;
        }
        stop
    }

    /// A value made safe inside a flow collection: as written when it already was in one, or when it
    /// has no flow character; else a JSON string (a valid YAML double-quoted scalar).
    fn flow_safe(v: &str) -> String {
        let t = v.trim();
        if t.starts_with('"') || t.starts_with('\'') || !t.contains([',', '[', ']', '{', '}', '#']) {
            t.to_string()
        } else {
            serde_json::to_string(t).unwrap_or_else(|_| t.to_string())
        }
    }

    /// A change that takes its key out: a key Lorefile never read, or an approver that named no
    /// one (format 5 writes no `approvals:` then).
    fn gone(c: &Change) -> bool {
        c.row == Row::Unread || (c.row == Row::Approvals && c.to.trim().is_empty())
    }

    pub fn apply(lines: &mut Vec<String>, c: &Change) -> Result<(), String> {
        let n = node_at(lines, &c.path)?;
        match n {
            Node::Map { end, dash, .. } => {
                let (i, at) = find_key(lines, n, &c.key).ok_or_else(|| format!("no `{}:` line", c.key))?;
                let l = lines[i].clone();
                let v0 = at + c.key.len() + 1;
                let ve = value_end(&l, v0);
                let value = l[v0..ve].trim().to_string();
                let tail = l[ve..].to_string();
                // a key taken out: its line, and the lines its value goes on over
                if gone(c) {
                    if dash == Some(i) {
                        return Err("a key on a list item's first line".into());
                    }
                    let stop = continuation(lines, i, at, end);
                    lines.drain(i..stop);
                    return Ok(());
                }
                match c.row {
                    Row::Renamed | Row::SourceSetting => {
                        lines[i] = format!("{}{}{}", &l[..at], c.to, &l[at + c.key.len()..]);
                    }
                    Row::Cardinality | Row::Sensitivity | Row::SensitivityUnread => {
                        if value.is_empty() || value.starts_with('|') || value.starts_with('>') {
                            return Err("a value over several lines".into());
                        }
                        lines[i] = format!("{}{}: {}{}", &l[..at], c.key, c.to, tail);
                    }
                    Row::CardinalityKept | Row::Approvals => {
                        let stop = continuation(lines, i, at, end);
                        let mut more: Vec<String> = lines[i + 1..stop].iter().map(|x| if x.trim().is_empty() { x.clone() } else { format!("    {}", x) }).collect();
                        // the word nobody in other capitals is written as the kept word (`tidy`)
                        let value = if c.row == Row::Approvals && c.to != c.from {
                            more.clear();
                            c.to.clone()
                        } else {
                            value
                        };
                        let pad = " ".repeat(at);
                        let (head, inner) = if c.row == Row::Approvals { ("approvals", "  - by:") } else { ("extra", "  cardinality:") };
                        let mut new = vec![format!("{}{}{}:{}", &l[..at], "", head, tail)];
                        new.push(format!("{}{} {}", pad, inner, value));
                        new.extend(more);
                        lines.splice(i..stop, new);
                    }
                    Row::Format | Row::Anchor | Row::Unread => return Err("not a row of the table".into()),
                }
                Ok(())
            }
            Node::FlowMap { line, open, close } => {
                let l = lines[line].clone();
                if gone(c) {
                    // the entry, and the comma that parts it from the one before (or after)
                    let es = entries(&l, open, close);
                    let j = es.iter().position(|(s, _)| key_at(&l, *s, &c.key).is_some()).ok_or_else(|| format!("no `{}:` in a flow mapping", c.key))?;
                    let (from, to) = if j > 0 { (es[j - 1].1, es[j].1) } else if j + 1 < es.len() { (es[j].0, es[j + 1].0) } else { (open + 1, close) };
                    lines[line] = format!("{}{}", &l[..from], &l[to..]);
                    return Ok(());
                }
                let (s, vs, e) = flow_value(&l, open, close, &c.key).ok_or_else(|| format!("no `{}:` in a flow mapping", c.key))?;
                let value = l[vs..e].to_string();
                let new = match c.row {
                    Row::Renamed | Row::SourceSetting => format!("{}{}", c.to, &l[s + c.key.len()..e]),
                    Row::Cardinality | Row::Sensitivity | Row::SensitivityUnread => format!("{}: {}", c.key, c.to),
                    Row::Approvals if c.to != c.from => format!("approvals: [{{ by: {} }}]", c.to),
                    Row::Approvals => format!("approvals: [{{ by: {} }}]", flow_safe(&value)),
                    Row::CardinalityKept => format!("extra: {{ cardinality: {} }}", flow_safe(&value)),
                    Row::Format | Row::Anchor | Row::Unread => return Err("not a row of the table".into()),
                };
                lines[line] = format!("{}{}{}", &l[..s], new, &l[e..]);
                Ok(())
            }
            _ => Err("the change is not in a mapping".into()),
        }
    }

    /// `format: 5` in the manifest: its own line changed, or one added after `name:`.
    pub fn set_format(lines: &mut Vec<String>) -> Result<(), String> {
        let want = format!("format: {}", super::TO);
        if let Some(i) = lines.iter().position(|l| key_at(l, 0, "format").is_some()) {
            let l = lines[i].clone();
            let ve = value_end(&l, 7);
            lines[i] = format!("{}{}", want, &l[ve..]);
            return Ok(());
        }
        let at = lines.iter().position(|l| key_at(l, 0, "name").is_some()).map(|i| i + 1).unwrap_or(0);
        // after the name's own continuation lines, if any
        let at = (at..lines.len()).find(|j| is_content(&lines[*j]) && indent(&lines[*j]) == 0).unwrap_or(lines.len()).max(at);
        let at = if at == 0 { 0 } else { at.min(lines.len()) };
        lines.insert(at, want);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Moving a space on disk (`lorefile migrate`, format 5 spec part E)
// ---------------------------------------------------------------------------

/// What `lorefile migrate` would do to one space: every file that changes, what the result compiles
/// to, and what a person should look at.
#[derive(Debug, Default)]
pub struct Plan {
    pub root: std::path::PathBuf,
    pub name: String,
    /// The person asked for `--nobody-words` (#35).
    pub nobody_words: bool,
    /// The format the space says now (1 when none).
    pub from: u32,
    /// Each file that changes: its path in the space, the text before, and the move.
    pub files: Vec<(String, String, Moved)>,
    /// Errors the moved space has that the space read in memory didn't: the move is refused.
    pub new_errors: Vec<String>,
    pub errors_after: usize,
    pub warnings_after: usize,
    /// `trust.yaml` with every grade that matched before the move given its new fingerprint.
    pub trust: Option<String>,
    /// Grades given a new fingerprint, and grades that already did not match (W113, left alone).
    pub regraded: usize,
    pub unmatched: usize,
    /// Proposals waiting for a person: written in the old spelling.
    pub waiting: Vec<String>,
    /// People's drafts (`drafts/<name>` branches), each as "drafts/vinay (Vinay via page)": written
    /// in the old spelling, a draft can't be published after the move (spec E6).
    pub drafts: Vec<String>,
    /// Checks that may answer differently after the move (spec E4), in words.
    pub may_change: Vec<String>,
    /// The space has no history: the files it changes are copied to a backup folder first.
    pub no_history: bool,
    /// Files the move changes that hold edits never committed: the move's one commit would carry
    /// them, and History's Undo would take them back with the move (0.4.0 review, N3).
    pub uncommitted: Vec<String>,
}

impl Plan {
    /// Every change, in every file.
    pub fn changes(&self) -> impl Iterator<Item = &Change> {
        self.files.iter().flat_map(|(_, _, m)| m.changes.iter())
    }

    /// The lines a person should look at after the move (spec E5).
    pub fn wants_you(&self) -> Vec<String> {
        let mut out: Vec<String> = self.changes().filter(|c| c.row.wants_you()).map(|c| format!("{}: {}", c.file, c.words())).collect();
        out.extend(self.changes().filter(|c| c.row == Row::Approvals && reads_as_sentence(&c.from)).map(|c| format!("W160  {}: `by` reads as a sentence. Split it into entries with `when:` so the check can name the one that applies.", c.at)));
        out.extend(self.changes().filter(|c| c.row == Row::Approvals && crate::approvals::no_one_word(&c.from) && c.to != crate::schema::NOBODY).map(|c| format!("W160  {}: `by` says `{}`, which reads as someone's name. Write `nobody` if no one approves.", c.at, c.from.trim())));
        out.extend(self.files.iter().filter(|(_, _, m)| m.rewritten).map(|(f, _, _)| format!("{}: written again in full (a line could not be moved as text); its comments and layout were not kept", f)));
        out
    }

    /// Every approver given as a word for no one (none, n/a, no one: W160's words), in file order:
    /// `--nobody-words` writes each as `nobody` (#35).
    pub fn no_one(&self) -> Vec<&Change> {
        self.changes().filter(|c| c.row == Row::Approvals && crate::approvals::no_one_word(&c.from)).collect()
    }

    /// What a person reads after the move as well as before it (0.4.0 review, E4): the lines that
    /// want them, and the checks that may answer differently, as the dry run lists them.
    fn after_words(&self, o: &mut String) {
        self.after_words_with(o, false);
    }

    /// `after_words`; `moved`, as the move's own report says it (#35): the approvers
    /// `--nobody-words` wrote as nobody, every one, or, without it, that it would have.
    fn after_words_with(&self, o: &mut String, moved: bool) {
        let no_one = self.no_one();
        if moved && self.nobody_words && !no_one.is_empty() {
            o.push_str(&format!("{:<64}{}\n", "Approvers written as nobody", count(no_one.len(), "approver", "approvers")));
            for c in &no_one {
                o.push_str(&format!("  {}: by: {} -> by: {}\n", c.at, flat(&c.from), flat(&c.to)));
            }
            o.push('\n');
        }
        let wants = self.wants_you();
        if !wants.is_empty() {
            o.push_str(&format!("{:<64}{}\n", "Wants you afterwards", count(wants.len(), "line", "lines")));
            for w in &wants {
                o.push_str(&format!("  {}\n", w));
            }
            if moved && !self.nobody_words && wants.iter().any(|w| w.ends_with("which reads as someone's name. Write `nobody` if no one approves.")) {
                o.push_str("  (lorefile migrate --nobody-words would have written these as nobody. Now, change each by hand.)\n");
            }
            o.push('\n');
        }
        if !self.may_change.is_empty() {
            o.push_str(&format!("{:<64}{}\n", "Checks that may answer differently", self.may_change.len()));
            for w in &self.may_change {
                o.push_str(&format!("  {}\n", w));
            }
            o.push('\n');
        }
    }

    /// The space's name as the words say it.
    fn label(&self) -> String {
        if self.name.is_empty() {
            self.root.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
        } else {
            self.name.clone()
        }
    }
}

/// "1 file", "3 files".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last),
    }
}

/// An approver that reads as a sentence rather than a name (W160's test, as `migrate` lists it).
pub fn reads_as_sentence(by: &str) -> bool {
    let t = by.trim();
    t.contains(';') || t.contains('$') || t.split_whitespace().count() > 5 || t.contains(" under ") || t.contains(" above ") || t.contains(" up to ")
}

/// The files of a space a move reads: every YAML file the loader reads, path inside the space.
fn space_files(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(root).sort_by_file_name().into_iter().filter_entry(|e| {
        let n = e.file_name().to_string_lossy();
        e.depth() == 0 || !(n == "data" || n.starts_with('.') || n == "target")
    }) {
        let Ok(e) = e else { continue };
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        if e.file_type().is_file() && (ext == "yaml" || ext == "yml") {
            if let Ok(r) = p.strip_prefix(root) {
                out.push(r.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out
}

/// The refusal for a space that says format 5 while some of its files still spell format 4 (E039):
/// what a move stopped half way by 0.4.0 left, before it wrote `ontology.yaml` last (0.4.0 review,
/// E3). Running the move again from format 4 finishes it.
fn half_moved(label: &str, files: &[String]) -> String {
    let shown: Vec<String> = files.iter().take(3).cloned().collect();
    let more = if files.len() > 3 { format!(" and {} more", files.len() - 3) } else { String::new() };
    format!(
        "{} says format {}, but {} still {} format 4's spelling (E039: {}{}). A move that stopped half way leaves a space like this: write `format: 4` back in ontology.yaml and run `lorefile migrate` again, or take the move back with History's Undo (or the copies in .lorefile/migrate-backup/).",
        label,
        TO,
        count(files.len(), "file", "files"),
        if files.len() == 1 { "uses" } else { "use" },
        shown.join(", "),
        more
    )
}

/// The drafts people keep on the space's own history (`drafts/<name>`), each as "drafts/vinay
/// (Vinay via page)". None when the space has no repository, or git did not answer.
fn drafts(root: &std::path::Path) -> Vec<String> {
    let Ok(Some(top)) = crate::edit::git_root(root) else { return Vec::new() };
    let Ok(Some(repo)) = crate::branch::Repo::of(root, &top) else { return Vec::new() };
    repo.list()
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.kind == crate::branch::Kind::Draft)
        .map(|b| if b.author.is_empty() { b.name } else { format!("{} ({})", b.name, b.author) })
        .collect()
}

/// The files the move changes that hold edits never committed, when the space's history is its own
/// (its repository is the space, or the folder of spaces it sits in): the move would commit them.
fn uncommitted(root: &std::path::Path, plan: &Plan) -> Vec<String> {
    let own = match crate::edit::git_root(root) {
        Ok(Some(top)) => top == *root || root.parent().map(|p| crate::edit::canon(p) == top).unwrap_or(false),
        _ => false,
    };
    if !own {
        return Vec::new();
    }
    let Some(st) = crate::edit::git_status(root) else { return Vec::new() };
    let dirty: Vec<String> = st["uncommitted"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.replace('\\', "/")).collect()).unwrap_or_default();
    let mut out: Vec<String> = plan.files.iter().map(|(r, _, _)| r.clone()).filter(|r| dirty.contains(r)).collect();
    if plan.trust.is_some() && dirty.iter().any(|d| d == crate::trust::FILE) {
        out.push(crate::trust::FILE.to_string());
    }
    out
}

/// Work out the move of one space to format 5, writing nothing.
pub fn plan(root: &std::path::Path) -> Result<Plan, String> {
    plan_with(root, &Options::default())
}

/// `plan`, with what the person asked of the move (`--nobody-words`).
pub fn plan_with(root: &std::path::Path, opts: &Options) -> Result<Plan, String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {}", root.display(), e))?;
    let raw = crate::loader::load(&root).map_err(|e| format!("{:#}", e))?;
    let name = raw.manifest.as_ref().map(|m| m.name.clone()).unwrap_or_default();
    let older = raw.older_format;
    let mut spelled_4: Vec<String> = raw.coded.iter().filter(|(c, _, _)| *c == "E039").map(|(_, f, _)| f.clone()).collect();
    spelled_4.dedup();
    let before = crate::ontology::Ontology::from_raw(raw);
    if let Some(sentence) = before.newer_refusal() {
        return Err(sentence);
    }
    let Some(from) = older else {
        let plan = Plan { root, name, from: TO, nobody_words: opts.nobody_words, ..Default::default() };
        if !spelled_4.is_empty() {
            return Err(half_moved(&plan.label(), &spelled_4));
        }
        return Ok(plan);
    };
    let report_before = crate::validate::validate(&before);
    let manifest = crate::loader::manifest_rel(&root, &Default::default());
    let mut plan = Plan { root: root.clone(), name, from, nobody_words: opts.nobody_words, ..Default::default() };
    let mut ov: crate::loader::Overrides = Default::default();
    for rel in space_files(&root) {
        let text = std::fs::read_to_string(root.join(&rel)).map_err(|e| format!("reading {}: {}", rel, e))?;
        if text.trim().is_empty() {
            continue;
        }
        // trust.yaml and people.yaml have no format 4 spelling; trust.yaml is stamped below
        if rel == crate::trust::FILE || rel == crate::people::FILE {
            continue;
        }
        let m = text_of_file(&rel, &text, rel == manifest, opts)?;
        if m.text != text {
            ov.insert(rel.clone(), Some(m.text.clone()));
            plan.files.push((rel, text, m));
        }
    }
    // a space with no manifest gets one, so it says its format
    if !root.join(manifest).exists() {
        let text = format!("name: {}\nformat: {}\n", root.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "space".into()), TO);
        ov.insert(manifest.to_string(), Some(text.clone()));
        plan.files.push((manifest.to_string(), String::new(), Moved { text, changes: vec![Change { file: manifest.into(), row: Row::Format, path: vec![], key: "format".into(), at: manifest.into(), from: "none".into(), to: TO.to_string() }], rewritten: false }));
    }
    // the person moving the space has read what this version announces (F4): `checked_with:`
    if let Some((_, _, m)) = plan.files.iter_mut().find(|(rel, _, _)| rel == manifest) {
        m.text = crate::changes::seen_text(&m.text, env!("CARGO_PKG_VERSION"));
        ov.insert(manifest.to_string(), Some(m.text.clone()));
    }
    let after = crate::edit::compile_many(&root, &ov).map_err(|e| format!("{:#}", e))?;
    let report_after = crate::validate::validate(&after);
    let had: std::collections::HashSet<(String, String)> = report_before.errors().iter().map(|d| (d.code.to_string(), d.message.clone())).collect();
    plan.new_errors = report_after.errors().iter().filter(|d| !had.contains(&(d.code.to_string(), d.message.clone()))).map(|d| format!("{} {}{}", d.code, if d.file.is_empty() { String::new() } else { format!("{}: ", d.file) }, d.message)).collect();
    plan.errors_after = report_after.errors().len();
    plan.warnings_after = report_after.warnings().len();
    // grades: each one that matched before keeps its record with the fingerprint of the moved
    // definition; one that already did not match is left alone, so W113 still says so (spec E3).
    // A format 4 space's definitions are fingerprinted as format 4 named them (`trust::things`),
    // so a source setting renamed `x_<name>` keeps the grades of what reads it (0.4.0 review, E5)
    if let Some(book) = before.trust.clone() {
        let mut book = book;
        let mut n = 0;
        for k in crate::trust::Kind::ALL {
            let was = crate::trust::things(&before, k);
            let now = crate::trust::things(&after, k);
            let names: Vec<String> = crate::trust::entries(&book, k).keys().cloned().collect();
            for name in names {
                let st = before.graded.get(k, &name);
                if st.changed || st.grade.is_none() {
                    plan.unmatched += 1;
                    continue;
                }
                if let (Some(old), Some(new)) = (was.get(&name), now.get(&name)) {
                    let of = crate::trust::fingerprint(new);
                    if crate::trust::fingerprint(old) != of {
                        if let Some(r) = crate::trust::entries_mut(&mut book, k).get_mut(&name) {
                            r.of = of;
                            n += 1;
                        }
                    }
                }
            }
        }
        plan.regraded = n;
        if n > 0 {
            plan.trust = Some(crate::trust::render(&book));
        }
    }
    plan.waiting = crate::proposals::list(&root).into_iter().filter(|p| p.status == "pending").map(|p| p.id).collect();
    plan.drafts = drafts(&root);
    plan.may_change = crate::changes::dry_run_lines(&after);
    plan.no_history = !matches!(crate::edit::git_root(&root), Ok(Some(_)));
    plan.uncommitted = if plan.no_history { Vec::new() } else { uncommitted(&root, &plan) };
    Ok(plan)
}

/// `text`, with the file's own path in the error.
fn text_of_file(rel: &str, t: &str, manifest: bool, opts: &Options) -> Result<Moved, String> {
    text_with(rel, t, manifest, opts)
}

/// The dry run in words (spec E9): the first few files of each kind of change, or every one with
/// `all`.
pub fn dry_run_words(plan: &Plan, all: bool) -> String {
    let mut o = String::new();
    let label = plan.label();
    if plan.from >= TO {
        return format!("Space {}: already format {}. Nothing to do.\n", label, TO);
    }
    o.push_str(&format!("Space {}: format {} -> {}  (dry run, nothing written)\n\n", label, plan.from, TO));
    let shown = if all { usize::MAX } else { 3 };
    let group = |o: &mut String, title: &str, rows: &[Row]| {
        let files: Vec<&(String, String, Moved)> = plan.files.iter().filter(|(_, _, m)| m.changes.iter().any(|c| rows.contains(&c.row))).collect();
        if files.is_empty() {
            return;
        }
        o.push_str(&format!("{:<64}{}\n", title, count(files.len(), "file", "files")));
        for (f, _, m) in files.iter().take(shown) {
            let picked: Vec<&Change> = m.changes.iter().filter(|c| rows.contains(&c.row)).collect();
            if rows == [Row::Approvals] {
                // the old line and the new entry, as the person will read them, each on one line
                o.push_str(&format!("  {}\n", f));
                for c in picked {
                    let from = flat(&c.from);
                    let cut = if from.chars().count() > 60 { format!("{}…", from.chars().take(60).collect::<String>()) } else { from };
                    if c.to.trim().is_empty() {
                        o.push_str(&format!("      requires_approval_from: {}\n   -> taken out: it named no one, and format 5 writes no `approvals:` then\n", if cut.is_empty() { "''".to_string() } else { cut }));
                    } else {
                        o.push_str(&format!("      requires_approval_from: {}\n   -> approvals:\n        - by: {}\n", cut, flat(&c.to)));
                    }
                }
                continue;
            }
            // the same rename said once per file, with how many times
            let mut lines: Vec<(String, usize)> = Vec::new();
            for c in picked {
                let w = c.words();
                match lines.iter_mut().find(|(x, _)| *x == w) {
                    Some(e) => e.1 += 1,
                    None => lines.push((w, 1)),
                }
            }
            let said: Vec<String> = lines.into_iter().map(|(w, n)| if n > 1 { format!("{}  ({} times)", w, n) } else { w }).collect();
            let joined = said.join("   ·   ");
            if f.len() < 24 {
                o.push_str(&format!("  {:<24}{}\n", f, joined));
            } else {
                o.push_str(&format!("  {}\n  {:<24}{}\n", f, "", joined));
            }
        }
        if files.len() > shown {
            o.push_str(&format!("  … {} more (use --all)\n", files.len() - shown));
        }
        o.push('\n');
    };
    group(&mut o, "Renamed", &[Row::Format, Row::Renamed]);
    group(&mut o, "Approvals", &[Row::Approvals]);
    // the approvers given as a word for no one, with or without --nobody-words (#35)
    let no_one = plan.no_one();
    if !no_one.is_empty() {
        let by = |c: &Change| if plan.nobody_words { format!("by: {} -> by: {}", flat(&c.from), flat(&c.to)) } else { format!("by: {}", flat(&c.from)) };
        let (at_w, by_w) = no_one.iter().fold((0, 0), |(a, b), c| (a.max(c.at.chars().count()), b.max(by(c).chars().count())));
        // named by the words themselves, as the W160 lines under it are (the review of 0.4.2, ont S8)
        let title = if plan.nobody_words { "Approvers written as none, n/a or no one, now written as nobody" } else { "Approvers written as none, n/a or no one" };
        o.push_str(&format!("{:<64}{}\n", title, count(no_one.len(), "approver", "approvers")));
        for c in no_one.iter().take(shown) {
            o.push_str(&format!("  {:<aw$}{:<bw$}{}\n", c.at, by(c), c.file, aw = at_w + 4, bw = by_w + 4));
        }
        if no_one.len() > shown {
            o.push_str(&format!("  … {} more (use --all)\n", no_one.len() - shown));
        }
        if plan.nobody_words {
            o.push_str("  Each check names that word as the approver today, and no approver after the move.\n");
        } else {
            o.push_str("  Not changed: each stays as written, its check names it as the approver, and validate warns (W160).\n");
            o.push_str("  Run with --nobody-words to write each as `by: nobody`: its check then names no approver.\n");
        }
        o.push('\n');
    }
    group(&mut o, "Closed words", &[Row::Cardinality, Row::CardinalityKept, Row::Sensitivity, Row::SensitivityUnread]);
    group(&mut o, "Source settings", &[Row::SourceSetting]);
    group(&mut o, "Keys Lorefile never read, taken out (W165)", &[Row::Unread]);
    if plan.regraded > 0 || plan.unmatched > 0 {
        o.push_str(&format!("{:<64}trust.yaml\n  {} written again, same grades.{}\n\n", "Grades", count(plan.regraded, "fingerprint", "fingerprints"), if plan.unmatched > 0 { format!(" {} already did not match (W113).", plan.unmatched) } else { String::new() }));
    }
    plan.after_words(&mut o);
    let waits = !plan.waiting.is_empty() || !plan.drafts.is_empty();
    if waits {
        let mut what: Vec<String> = Vec::new();
        if !plan.waiting.is_empty() {
            what.push(count(plan.waiting.len(), "proposal", "proposals"));
        }
        if !plan.drafts.is_empty() {
            what.push(count(plan.drafts.len(), "draft", "drafts"));
        }
        o.push_str(&format!("{:<64}{}\n", "Waiting", what.join(", ")));
        if !plan.waiting.is_empty() {
            o.push_str(&format!("  {} first, or pass --leave-waiting.\n", if plan.drafts.is_empty() { "Accept them or set them aside" } else { "Accept the proposals or set them aside" }));
        }
        for d in &plan.drafts {
            o.push_str(&format!("  {}\n", d));
        }
        if !plan.drafts.is_empty() {
            let one = plan.drafts.len() == 1;
            o.push_str(&format!(
                "  Publish or discard {} first: written in format {}'s spelling, a draft can't be published after the move. --leave-waiting moves anyway and leaves {} as {}.\n",
                if one { "it" } else { "each" },
                plan.from,
                if one { "it" } else { "them" },
                if one { "it is" } else { "they are" }
            ));
        }
        o.push('\n');
    }
    if !plan.uncommitted.is_empty() {
        o.push_str(&format!("{:<64}{}\n", "Edits never committed", count(plan.uncommitted.len(), "file", "files")));
        for f in &plan.uncommitted {
            o.push_str(&format!("  {}\n", f));
        }
        o.push_str("  Commit them or take them back first: the move is one commit, which would carry them, and History's Undo would take them back with the move.\n\n");
    }
    let n = plan.files.len() + usize::from(plan.trust.is_some());
    let files = if n == 1 { "file" } else { "files" };
    if plan.new_errors.is_empty() {
        o.push_str(&format!("{} {} would change. The result compiles: {}, {}.\n", n, files, count(plan.errors_after, "error", "errors"), count(plan.warnings_after, "warning", "warnings")));
    } else {
        o.push_str(&format!("{} {} would change, and the result would not compile. Nothing will be written:\n", n, files));
        for e in &plan.new_errors {
            o.push_str(&format!("  {}\n", e));
        }
    }
    if plan.no_history {
        o.push_str("This space has no history: the files it changes are copied to .lorefile/migrate-backup/ first.\n");
    }
    if !plan.new_errors.is_empty() {
        // the move would be refused: no "Run without --dry-run" (0.4.0 review, O3)
        o.push_str("Put each of these right by hand, then run the dry run again.\n");
        return o;
    }
    if waits || !plan.uncommitted.is_empty() {
        o.push_str(&format!("Run without --dry-run once the lines above are dealt with, to write it as one commit, \"Migrate to format {}\".\n", TO));
    } else {
        o.push_str(&format!("Run without --dry-run to write it as one commit, \"Migrate to format {}\".\n", TO));
    }
    o.push_str("Lorefile 0.3.x will not read this space afterwards (E019).\n");
    o
}

/// Write a planned move: refused when the result would not compile, when proposals or drafts wait
/// (unless `leave_waiting`), or when a file it changes holds edits never committed and the move
/// would commit. One commit when the space's history is its own (the repository is the space, or
/// `spaces_root`, the folder of spaces: the rule every save follows); written and left for the
/// repository's owner to commit when it lies inside another; a backup folder first when it has no
/// history at all. `ontology.yaml` is written last, and a file that can't be written puts back
/// every one written before it. Returns what was done, in words, followed by what the dry run
/// says a person should look at afterwards.
pub fn write(plan: &Plan, leave_waiting: bool, via: &str, spaces_root: &std::path::Path) -> Result<String, String> {
    if plan.from >= TO {
        return Ok(format!("Already format {}. Nothing to do.", TO));
    }
    if !plan.new_errors.is_empty() {
        return Err(format!("The moved space would not compile, so nothing was written:\n  {}", plan.new_errors.join("\n  ")));
    }
    let (p, d) = (plan.waiting.len(), plan.drafts.len());
    if p + d > 0 && !leave_waiting {
        let mut what: Vec<String> = Vec::new();
        if p > 0 {
            what.push(count(p, "proposal", "proposals"));
        }
        if d > 0 {
            what.push(format!("{} ({})", count(d, "draft", "drafts"), plan.drafts.join(", ")));
        }
        let todo = match (p, d) {
            (1, 0) => "accept it or set it aside first",
            (_, 0) => "accept them or set them aside first",
            (0, 1) => "publish or discard it first",
            (0, _) => "publish or discard them first",
            _ => "accept or set aside the proposals, and publish or discard the drafts, first",
        };
        return Err(format!("{} {} for a person, written in format {}'s spelling: {}, or pass --leave-waiting.", what.join(" and "), if p + d == 1 { "waits" } else { "wait" }, plan.from, todo));
    }
    let root = &plan.root;
    let commits = !plan.no_history && crate::edit::owns_history(root, spaces_root) == Some(true);
    if commits && !plan.uncommitted.is_empty() {
        let n = plan.uncommitted.len();
        return Err(format!(
            "{} {} edits that were never committed, and the move is one commit that would carry them (History's Undo would then take them back with the move): commit them or take them back first, then move the space.",
            and_list(&plan.uncommitted),
            if n == 1 { "has" } else { "have" }
        ));
    }
    // a move that will be committed asks the history first, so a file it can't commit (a filtered
    // one, with the built-in) stops the move before anything is written (0.4.6 lane F)
    if commits {
        let files: Vec<std::path::PathBuf> = plan.files.iter().map(|(rel, _, _)| root.join(rel)).chain(plan.trust.as_ref().map(|_| root.join(crate::trust::FILE))).collect();
        if let Some(e) = crate::edit::commit_refused(root, &files, false) {
            return Err(format!("{} Nothing was moved.", e));
        }
    }
    // the backup folder is named by the day where the person is (0.4.0 review, N4)
    let backup = format!(".lorefile/migrate-backup/format-{}-{}", plan.from, chrono::Local::now().format("%Y-%m-%d"));
    if plan.no_history {
        // no link on the way (0.4.8): `backup` is under `.lorefile/`
        let to = |rel: &str| crate::spaces::own_path(root, &format!("{}/{}", backup.trim_start_matches(".lorefile/"), rel));
        for (rel, before, _) in &plan.files {
            if before.is_empty() {
                continue;
            }
            let p = to(rel).map_err(|e| format!("{} Nothing was moved.", e))?;
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&p, before).map_err(|e| format!("backing up {}: {}", rel, e))?;
        }
        if plan.trust.is_some() {
            if let Ok(b) = std::fs::read_to_string(root.join(crate::trust::FILE)) {
                let _ = to(crate::trust::FILE).and_then(|p| std::fs::write(p, b));
            }
        }
    }
    // what is written, in order: every other file, then trust.yaml, then the manifest last. Until
    // the manifest says format 5 the space reads as it did, so a move stopped half way can be run
    // again (0.4.0 review, E3)
    let is_manifest = |m: &Moved| m.changes.iter().any(|c| c.row == Row::Format);
    let mut order: Vec<(String, String)> = Vec::new();
    for (rel, before, m) in plan.files.iter().filter(|(_, _, m)| !is_manifest(m)) {
        // a file keeps its line ends (CRLF stays CRLF), as every save does since 0.3.6
        order.push((rel.clone(), crate::edit::keep_line_ends(Some(before.as_str()), &m.text)));
    }
    if let Some(t) = &plan.trust {
        let was = std::fs::read_to_string(root.join(crate::trust::FILE)).ok();
        order.push((crate::trust::FILE.to_string(), crate::edit::keep_line_ends(was.as_deref(), t)));
    }
    for (rel, before, m) in plan.files.iter().filter(|(_, _, m)| is_manifest(m)) {
        order.push((rel.clone(), crate::edit::keep_line_ends(Some(before.as_str()), &m.text)));
    }
    let mut done: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    for (rel, text) in &order {
        let p = root.join(rel);
        let was = std::fs::read(&p).ok();
        let wrote = p.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&p, text));
        if let Err(e) = wrote {
            // what this write may have left, and every file written before it, as they were
            done.push((rel.clone(), was));
            let stuck = put_back(root, &done);
            let back = done.len() - 1;
            let mut words = format!("writing {}: {}. Nothing was moved", rel, e);
            if !stuck.is_empty() {
                words.push_str(&format!(
                    ", but {} could not be put back as {}. ontology.yaml still says format {}, so the space reads as before: run `lorefile migrate` again once {} can be written.",
                    and_list(&stuck),
                    if stuck.len() == 1 { "it was" } else { "they were" },
                    plan.from,
                    rel
                ));
            } else if back > 0 {
                words.push_str(&format!(": the {} already written {} put back as {}.", count(back, "file", "files"), if back == 1 { "was" } else { "were" }, if back == 1 { "it was" } else { "they were" }));
            } else {
                words.push('.');
            }
            return Err(words);
        }
        done.push((rel.clone(), was));
    }
    let written: Vec<String> = order.iter().map(|(r, _)| r.clone()).collect();
    for id in &plan.waiting {
        let _ = crate::proposals::set_aside(root, id, via, &format!("written for format {}; propose it again", plan.from));
    }
    let mut words = format!("Moved {} to format {}: {} written.", if plan.name.is_empty() { "the space".to_string() } else { plan.name.clone() }, TO, count(written.len(), "file", "files"));
    if plan.no_history {
        words.push_str(&format!(" The files as they were are in {}/.", backup));
    } else if crate::edit::owns_history(root, spaces_root) != Some(true) {
        words.push_str(" Not committed: the space lies inside a repository that isn't its own, so its owner commits it.");
    } else {
        match crate::edit::commit_files(root, &written, &format!("Migrate to format {}", TO), via) {
            Ok(Some(h)) => words.push_str(&format!(" Committed as {} (\"Migrate to format {}\"); History's Undo takes it back.", h, TO)),
            Ok(None) => {}
            Err(e) => words.push_str(&format!(" Not committed: {}", e)),
        }
    }
    if p > 0 {
        words.push_str(&format!(" {} waiting {} set aside: written for format {}; propose {} again.", p, if p == 1 { "proposal" } else { "proposals" }, plan.from, if p == 1 { "it" } else { "them" }));
    }
    if d > 0 {
        words.push_str(&format!(
            " {} left as {} ({}): written in format {}'s spelling, {} can't be published now; discard {} and make the change again.",
            count(d, "draft", "drafts"),
            if d == 1 { "it was" } else { "they were" },
            plan.drafts.join(", "),
            plan.from,
            if d == 1 { "it" } else { "they" },
            if d == 1 { "it" } else { "them" }
        ));
    }
    // what the dry run would have said a person should look at, said again (0.4.0 review, E4)
    let mut after = String::new();
    plan.after_words_with(&mut after, true);
    if !after.is_empty() {
        words.push_str("\n\n");
        words.push_str(after.trim_end());
    }
    Ok(words)
}

/// Put files back as they were before a move that stopped: each (path in the space, its bytes, or
/// `None` when it was not there). The ones that could not be put back come back.
fn put_back(root: &std::path::Path, done: &[(String, Option<Vec<u8>>)]) -> Vec<String> {
    let mut stuck = Vec::new();
    for (rel, was) in done.iter().rev() {
        let p = root.join(rel);
        let ok = match was {
            Some(b) => std::fs::read(&p).map(|now| now == *b).unwrap_or(false) || std::fs::write(&p, b).is_ok(),
            None => !p.exists() || std::fs::remove_file(&p).is_ok(),
        };
        if !ok {
            stuck.push(rel.clone());
        }
    }
    stuck
}

/// `lorefile migrate --to <older>`: never a write, only what the older format can't hold. Every key
/// format 5 added that the space's own files use is listed (0.4.0 review, E8): approvals that pick
/// by their inputs and `may_be_called_by` on an action, `private`, `retired:` and `extra:` wherever
/// they are written, `preview:`, `iri:` on the six kinds that took it in format 5, grades for the
/// five kinds format 5 grades, the `basis` words `planned` and `calculated`, `filled()` and
/// `round()` in a rule, and the `private/` folder. What a base or a pack brings is its own.
pub fn down_words(root: &std::path::Path, to: u32) -> Result<String, String> {
    let raw = crate::loader::load(root).map_err(|e| format!("{:#}", e))?;
    let cant = format_5_keys(&raw);
    let ont = crate::ontology::Ontology::from_raw(raw);
    if let Some(s) = ont.newer_refusal() {
        return Err(s);
    }
    let mut o = String::new();
    if cant.is_empty() {
        o.push_str(&format!("Format {} could hold what this space says, written in its own spelling.\n", to));
    } else {
        o.push_str(&format!("Format {} can't hold what this space uses:\n", to));
        for (what, file) in cant {
            o.push_str(&format!("  {:<34}{}\n", what, file));
        }
    }
    o.push_str("Lorefile never writes an older format. Use History to go back to before the move.\n");
    Ok(o)
}

/// What a space's own files write that format 5 added: (the key, as the report names it; where).
/// Each said once per file.
fn format_5_keys(raw: &crate::loader::Raw) -> Vec<(String, String)> {
    use crate::schema::{Basis, PropertySpec};
    let mut out: Vec<(String, String)> = Vec::new();
    let own_uses = crate::ontology::own_uses(&raw.files);
    let mut say = |what: String, file: &str| {
        if file.starts_with("uses/") && !own_uses.contains(file) {
            return;
        }
        let row = (what, file.to_string());
        if !out.contains(&row) {
            out.push(row);
        }
    };
    // `private`, `retired:` and `extra:`, on any definition that holds them
    let marks = |private: bool, retired: bool, extra: bool| -> Vec<String> {
        let mut v = Vec::new();
        if private {
            v.push("private: true".to_string());
        }
        if retired {
            v.push("retired:".to_string());
        }
        if extra {
            v.push("extra:".to_string());
        }
        v
    };
    let decided_private = |d: &[crate::schema::Decision]| d.iter().any(|x| x.private);
    for t in &raw.types {
        for w in marks(t.private || decided_private(&t.decided), t.retired.is_some(), !t.extra.is_empty()) {
            say(w, &t.file);
        }
        for p in t.properties.values() {
            if let PropertySpec::Full(p) = p {
                for w in marks(p.private, p.retired.is_some(), !p.extra.is_empty()) {
                    say(w, &t.file);
                }
            }
        }
        for r in t.relationships.values() {
            for w in marks(r.private, r.retired.is_some(), !r.extra.is_empty()) {
                say(w, &t.file);
            }
        }
    }
    for r in &raw.relationships {
        for w in marks(r.private, r.retired.is_some(), !r.extra.is_empty()) {
            say(w, &r.file);
        }
    }
    for c in &raw.constraints {
        for w in marks(c.private || decided_private(&c.decided), false, !c.extra.is_empty()) {
            say(w, &c.file);
        }
        if rule_uses_new_function(&c.rule) {
            say("filled() or round() in a rule".into(), &c.file);
        }
    }
    for a in &raw.actions {
        let conditional = a.approvals.len() > 1 || a.approvals.iter().any(|e| e.when.as_deref().is_some_and(|w| !w.trim().is_empty()) || matches!(e.by, crate::schema::OneOrMany::Many(_)));
        if conditional {
            say(format!("approvals with `when` ({})", count(a.approvals.len(), "entry", "entries")), &a.file);
        }
        if !a.may_be_called_by.is_empty() {
            say("may_be_called_by".into(), &a.file);
        }
        for w in marks(a.private || decided_private(&a.decided), a.retired.is_some(), !a.extra.is_empty()) {
            say(w, &a.file);
        }
        if a.approvals.iter().filter_map(|e| e.when.as_deref()).any(rule_uses_new_function) {
            say("filled() or round() in a rule".into(), &a.file);
        }
    }
    for s in &raw.sources {
        for w in marks(s.private || decided_private(&s.decided), s.retired.is_some(), !s.extra.is_empty()) {
            say(w, &s.file);
        }
        if s.iri.is_some() {
            say("iri: on a source".into(), &s.file);
        }
    }
    for g in &raw.glossary {
        for w in marks(g.private, g.retired.is_some(), !g.extra.is_empty()) {
            say(w, &g.file);
        }
    }
    for m in &raw.metrics {
        let new_basis = |b: &Option<Basis>| matches!(b, Some(Basis::Planned | Basis::Calculated));
        for w in marks(m.private || decided_private(&m.decided), m.retired.is_some(), !m.extra.is_empty() || m.variants.iter().any(|v| !v.extra.is_empty())) {
            say(w, &m.file);
        }
        if m.iri.is_some() {
            say("iri: on a metric".into(), &m.file);
        }
        if new_basis(&m.basis) || m.variants.iter().any(|v| new_basis(&v.basis)) {
            say("basis: planned or calculated".into(), &m.file);
        }
    }
    for f in &raw.functions {
        for w in marks(f.private, f.retired.is_some(), !f.extra.is_empty()) {
            say(w, &f.file);
        }
        if f.iri.is_some() {
            say("iri: on a function".into(), &f.file);
        }
    }
    for s in &raw.field_sets {
        for w in marks(s.private, false, !s.extra.is_empty()) {
            say(w, &s.file);
        }
        if s.iri.is_some() {
            say("iri: on a field set".into(), &s.file);
        }
        for p in s.properties.values() {
            if let PropertySpec::Full(p) = p {
                for w in marks(p.private, p.retired.is_some(), !p.extra.is_empty()) {
                    say(w, &s.file);
                }
            }
        }
    }
    let manifest = crate::loader::manifest_rel(&raw.root, &Default::default());
    if let Some(m) = &raw.manifest {
        if !m.preview.is_empty() {
            say(format!("preview: [{}]", m.preview.join(", ")), manifest);
        }
        if !m.extra.is_empty() {
            say("extra:".into(), manifest);
        }
        if m.uses.iter().any(|u| u.private) {
            say("private: true on a `uses:` line".into(), manifest);
        }
        for a in &m.domains {
            for w in marks(a.private, false, !a.extra.is_empty()) {
                say(w, manifest);
            }
            if a.iri.is_some() {
                say("iri: on an area".into(), manifest);
            }
            for s in &a.areas {
                for w in marks(s.private, false, !s.extra.is_empty()) {
                    say(w, manifest);
                }
                if s.iri.is_some() {
                    say("iri: on a sub-area".into(), manifest);
                }
            }
        }
    }
    if let Some(book) = &raw.trust {
        for k in [crate::trust::Kind::Entity, crate::trust::Kind::Link, crate::trust::Kind::Action, crate::trust::Kind::Function, crate::trust::Kind::Source] {
            if !crate::trust::entries(book, k).is_empty() {
                say(format!("grades for {}", k.key()), crate::trust::FILE);
            }
        }
    }
    if raw.files.iter().any(|f| f.starts_with(crate::private::FOLDER)) {
        say("the private/ folder".into(), crate::private::FOLDER.trim_end_matches('/'));
    }
    out
}

/// A rule that calls `filled(…)` or `round(…)`, the two functions format 5 added (D2).
fn rule_uses_new_function(rule: &str) -> bool {
    static RE: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\b(filled|round)\s*\(").ok()).as_ref().is_some_and(|re| re.is_match(rule))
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
    fn the_table_names_every_rename_the_walk_makes() {
        let mut v = y("name: shop\ndomains:\n  - name: Orders\n    types: [Order]\n");
        let mut ch = up("ontology.yaml", &mut v);
        for (rel, t) in [("types/order.yaml", "type: Order\ndomain: Orders\n"), ("types/all.yaml", "types:\n  - type: A\n"), ("actions/a.yaml", "action: a\nrequires_approval_from: Owner\n")] {
            let mut v = y(t);
            ch.extend(up(rel, &mut v));
        }
        for c in ch.iter().filter(|c| matches!(c.row, Row::Renamed | Row::Approvals)) {
            let new = if c.row == Row::Approvals { "approvals" } else { c.to.as_str() };
            assert!(RENAMES.iter().any(|(_, old, to)| *old == c.key && *to == new), "{:?} is not in RENAMES", c);
        }
        assert_eq!(ch.iter().filter(|c| matches!(c.row, Row::Renamed | Row::Approvals)).count(), 7);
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

    fn moved(rel: &str, t: &str) -> Moved {
        text(rel, t, rel == "ontology.yaml").unwrap()
    }

    #[test]
    fn text_keeps_comments_and_blank_lines() {
        let before = "# Orders, as the shop keeps them.\ntype: Order   # the entity\ndescription: One order.\n\ndomain: Orders / Returns\nproperties:\n  order_id: { type: string, key: true }  # never reused\n";
        let m = moved("types/order.yaml", before);
        assert!(!m.rewritten);
        assert_eq!(m.text, "# Orders, as the shop keeps them.\nentity: Order   # the entity\ndescription: One order.\n\narea: Orders / Returns\nproperties:\n  order_id: { type: string, key: true }  # never reused\n");
    }

    #[test]
    fn text_moves_a_list_of_entities() {
        let before = "types:\n  - type: A\n    domain: Core\n    properties: { x: { type: string, sensitivity: Personal } }\n  # B is next\n  - type: B\n    relationships:\n      to_a: { to: A, cardinality: 1:N }\n      odd: { to: A, cardinality: \"usually one\" }\n";
        let m = moved("types/all.yaml", before);
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "entities:\n  - entity: A\n    area: Core\n    properties: { x: { type: string, sensitivity: personal } }\n  # B is next\n  - entity: B\n    relationships:\n      to_a: { to: A, cardinality: one-to-many }\n      odd: { to: A, extra: { cardinality: \"usually one\" } }\n");
    }

    #[test]
    fn text_moves_the_manifest() {
        let before = "name: shop\ndescription: >\n  A shop.\ndomains:\n  - name: Orders\n    types: [Order, Refund]\n  - { name: People, types: [Customer] }\n";
        let m = moved("ontology.yaml", before);
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "name: shop\nformat: 5\ndescription: >\n  A shop.\nareas:\n  - name: Orders\n    entities: [Order, Refund]\n  - { name: People, entities: [Customer] }\n");
        let m = moved("ontology.yaml", "name: shop\nformat: 4  # since the airport\n");
        assert_eq!(m.text, "name: shop\nformat: 5  # since the airport\n");
    }

    #[test]
    fn text_moves_an_approver_block_or_flow() {
        let before = "action: refund_order\ninputs: { order: Order }\nrequires_approval_from: >\n  Nobody under $50; Store manager\n  up to $500; Owner above\nside_effects: money back\n";
        let m = moved("actions/refund.yaml", before);
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "action: refund_order\ninputs: { order: Order }\napprovals:\n  - by: >\n      Nobody under $50; Store manager\n      up to $500; Owner above\nside_effects: money back\n");
        let m = moved("actions/all.yaml", "actions:\n  - { action: a, requires_approval_from: Owner }\n  - action: b\n    requires_approval_from: \"Store manager\"  # since May\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "actions:\n  - { action: a, approvals: [{ by: Owner }] }\n  - action: b\n    approvals:  # since May\n      - by: \"Store manager\"\n");
    }

    #[test]
    fn text_falls_back_to_writing_the_file_again() {
        // a flow mapping over two lines can't be moved as text
        let m = moved("types/odd.yaml", "type: Odd\nrelationships: { r: { to: X,\n  cardinality: 1:1 } }\n");
        assert!(m.rewritten);
        let v: Yaml = serde_yaml::from_str(&m.text).unwrap();
        assert_eq!(v["entity"], y("Odd"));
        assert_eq!(v["relationships"]["r"]["cardinality"], y("one-to-one"));
    }

    // --- the PR #27 reviews ------------------------------------------------------------------

    #[test]
    fn o3_a_key_format_4_never_read_is_taken_out_as_text() {
        // beside `divide_by`, in a flow map (first or last) and a block map, and on a copy
        let before = "type: Order\nproperties:\n  a: { type: number }\nsource:\n  connection: shop\n  table: orders\n  convert:\n    a: { roundd: 2, divide_by: 100 }\n    b: { divide_by: 100, roundd: 2 }  # cents\n    c:\n      divide_by: 1000\n      unit: >\n        milli\n        units\n      places: 3\ncopies:\n  - { connection: lake, table: orders, convert: { a: { divide_by: 100, x: 1 } } }\n";
        let m = moved("types/order.yaml", before);
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "entity: Order\nproperties:\n  a: { type: number }\nsource:\n  connection: shop\n  table: orders\n  convert:\n    a: { divide_by: 100 }\n    b: { divide_by: 100 }  # cents\n    c:\n      divide_by: 1000\ncopies:\n  - { connection: lake, table: orders, convert: { a: { divide_by: 100 } } }\n");
        let unread: Vec<String> = m.changes.iter().filter(|c| c.row == Row::Unread).map(|c| format!("{} {}", c.at, c.from)).collect();
        assert_eq!(unread, ["Order, the conversion of `a` in its binding roundd", "Order, the conversion of `b` in its binding roundd", "Order, the conversion of `c` in its binding unit", "Order, the conversion of `c` in its binding places", "Order, the conversion of `a` in its copy 1 x"]);
        assert!(m.changes.iter().filter(|c| c.row == Row::Unread).all(|c| c.row.wants_you()));
        // a param declaration's key a param doesn't take, in the manifest only
        let m = moved("ontology.yaml", "name: shop\nformat: 4\nparams:\n  region:\n    description: Which.\n    unit: a code   # kept\n    default: eu\n  tier: { value: gold, colour: red }\n  plain: eu\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "name: shop\nformat: 5\nparams:\n  region:\n    description: Which.\n    default: eu\n  tier: { value: gold }\n  plain: eu\n");
        // the in-memory read keeps them, so a format 4 space still says W165
        let mut v = y("name: shop\nparams:\n  region: { description: Which., unit: a code }\n");
        up("ontology.yaml", &mut v);
        assert_eq!(v["params"]["region"]["unit"], y("a code"));
    }

    #[test]
    fn e7_nobody_in_other_capitals_is_written_as_the_kept_word() {
        let m = moved("actions/tag.yaml", "action: tag_order\nrequires_approval_from: Nobody   # no one\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "action: tag_order\napprovals:   # no one\n  - by: nobody\n");
        assert_eq!(m.changes[0].words(), "requires_approval_from: Nobody -> approvals: [{ by: nobody }]");
        let m = moved("actions/all.yaml", "actions:\n  - { action: a, requires_approval_from: \"NOBODY\" }\n  - action: b\n    requires_approval_from: >\n      nobody\n  - action: c\n    requires_approval_from: nobody\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "actions:\n  - { action: a, approvals: [{ by: nobody }] }\n  - action: b\n    approvals:\n      - by: nobody\n  - action: c\n    approvals:\n      - by: nobody\n");
        // a format 4 space read in memory keeps the text as written, for its answer
        let mut v = y("action: tag_order\nrequires_approval_from: Nobody\n");
        up("actions/tag.yaml", &mut v);
        assert_eq!(v["approvals"][0]["by"], y("Nobody"));
    }

    // --- --nobody-words (#35) ---

    const WORDS: [&str; 7] = ["none", "None", "N/A", "n/a", "no one", "No-One", "noone"];

    fn with_flag(rel: &str, t: &str) -> Moved {
        text_with(rel, t, false, &Options { nobody_words: true }).unwrap()
    }

    #[test]
    fn nobody_words_writes_each_no_one_word_as_nobody() {
        for w in WORDS {
            let m = with_flag("actions/a.yaml", &format!("action: a\nrequires_approval_from: {}\n", w));
            assert!(!m.rewritten, "{}", m.text);
            assert_eq!(m.text, "action: a\napprovals:\n  - by: nobody\n", "{}", w);
            assert_eq!(m.changes[0].to, crate::schema::NOBODY, "{}", w);
            assert_eq!(m.changes[0].from, w);
        }
    }

    #[test]
    fn without_the_flag_a_no_one_word_stays_as_written() {
        for w in WORDS {
            let m = moved("actions/a.yaml", &format!("action: a\nrequires_approval_from: {}\n", w));
            assert_eq!(m.text, format!("action: a\napprovals:\n  - by: {}\n", w), "{}", w);
            assert_eq!(m.changes[0].to, w);
        }
    }

    #[test]
    fn nobody_words_leaves_names_and_sentences_alone() {
        for w in ["Store manager", "Nona", "None of the above", "no one but Sam", "Nobody under $50; Store manager above"] {
            let m = with_flag("actions/a.yaml", &format!("action: a\nrequires_approval_from: {}\n", w));
            assert_eq!(m.text, format!("action: a\napprovals:\n  - by: {}\n", w), "{}", w);
            assert_eq!(m.changes[0].to, w);
        }
    }

    #[test]
    fn nobody_words_keeps_comments_and_layout() {
        let m = with_flag("actions/a.yaml", "action: a\nrequires_approval_from: none   # read-only\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "action: a\napprovals:   # read-only\n  - by: nobody\n");
        let m = with_flag("actions/all.yaml", "actions:\n  - { action: a, requires_approval_from: \"N/A\" }\n  - action: b\n    requires_approval_from: >\n      none\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "actions:\n  - { action: a, approvals: [{ by: nobody }] }\n  - action: b\n    approvals:\n      - by: nobody\n");
    }

    /// A planned move of ten actions, as the spec's shop: seven words for no one, `Nobody`, a
    /// name and a sentence.
    fn shop_plan(nobody_words: bool) -> Plan {
        let said = ["none", "None", "N/A", "n/a", "no one", "No-One", "noone", "Nobody", "Store manager", "Owner above $500; Clerk otherwise"];
        let files = said
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let rel = format!("actions/act_{}.yaml", i + 1);
                let m = text_with(&rel, &format!("action: act_{}\nrequires_approval_from: {}\n", i + 1, w), false, &Options { nobody_words }).unwrap();
                let changes = m.changes.into_iter().map(|mut c| {
                    c.file = rel.clone();
                    c.at = format!("act_{}", i + 1);
                    c
                });
                (rel.clone(), String::new(), Moved { text: m.text, changes: changes.collect(), rewritten: false })
            })
            .collect();
        Plan { name: "shop".into(), from: 4, nobody_words, files, ..Default::default() }
    }

    #[test]
    fn the_dry_run_lists_no_one_words_and_names_the_flag() {
        let plan = shop_plan(false);
        assert_eq!(plan.no_one().len(), 7);
        let words = dry_run_words(&plan, false);
        assert!(words.contains(&format!("{:<64}7 approvers\n", "Approvers written as none, n/a or no one")), "{}", words);
        assert!(words.contains("\n  act_1    by: none      actions/act_1.yaml\n  act_2    by: None      actions/act_2.yaml\n  act_3    by: N/A       actions/act_3.yaml\n  … 4 more (use --all)\n"), "{}", words);
        assert!(words.contains("  Not changed: each stays as written, its check names it as the approver, and validate warns (W160).\n  Run with --nobody-words to write each as `by: nobody`: its check then names no approver.\n"), "{}", words);
        assert!(words.contains("W160  act_1: `by` says `none`, which reads as someone's name."), "{}", words);
        assert!(!words.contains("would have written these"), "only the move's own report says that: {}", words);
        let all = dry_run_words(&plan, true);
        for i in 1..=7 {
            assert!(all.contains(&format!("\n  act_{}    by: ", i)), "{}", all);
        }
        assert!(!all.contains("act_8    by:"), "Nobody is not a word for no one here: {}", all);
        // the move's report: every line, and what the flag would have done
        let mut after = String::new();
        plan.after_words_with(&mut after, true);
        assert!(after.contains("  (lorefile migrate --nobody-words would have written these as nobody. Now, change each by hand.)\n") && !after.contains("Approvers written as nobody"), "{}", after);
    }

    #[test]
    fn with_the_flag_the_dry_run_says_what_it_will_write() {
        let plan = shop_plan(true);
        let words = dry_run_words(&plan, false);
        assert!(words.contains(&format!("{:<64}7 approvers\n", "Approvers written as none, n/a or no one, now written as nobody")), "{}", words);
        assert!(words.contains("\n  act_1    by: none -> by: nobody      actions/act_1.yaml\n"), "{}", words);
        assert!(words.contains("  Each check names that word as the approver today, and no approver after the move.\n"), "{}", words);
        assert!(!words.contains("reads as someone's name"), "{}", words);
        assert!(words.contains("W160  act_10: `by` reads as a sentence."), "{}", words);
        assert!(words.contains("        - by: nobody\n"), "the Approvals group shows the new entry: {}", words);
        let mut after = String::new();
        plan.after_words_with(&mut after, true);
        assert!(after.starts_with(&format!("{:<64}7 approvers\n  act_1: by: none -> by: nobody\n", "Approvers written as nobody")), "{}", after);
        assert!(after.contains("  act_7: by: noone -> by: nobody\n") && !after.contains("would have written"), "{}", after);
        // the dry run's own after-words carry neither
        let mut dry_after = String::new();
        plan.after_words(&mut dry_after);
        assert!(!dry_after.contains("Approvers written as nobody"), "{}", dry_after);
    }

    #[test]
    fn n4_an_approver_that_named_no_one_is_taken_out_as_text_and_said_so() {
        let m = moved("actions/all.yaml", "actions:\n  - action: a\n    requires_approval_from: ''\n    side_effects: none\n  - { action: b, requires_approval_from: '', side_effects: none }\n  - { action: c, side_effects: none, requires_approval_from: }\n");
        assert!(!m.rewritten, "{}", m.text);
        assert_eq!(m.text, "actions:\n  - action: a\n    side_effects: none\n  - { action: b, side_effects: none }\n  - { action: c, side_effects: none }\n");
        assert_eq!(m.changes[0].words(), "requires_approval_from: '' -> taken out (it named no one)");
    }

    #[test]
    fn o3_a_dry_run_that_would_not_compile_never_says_run_without_it() {
        let plan = Plan { name: "shop".into(), from: 4, new_errors: vec!["E001 types/x.yaml: unknown field `y`".into()], ..Default::default() };
        let words = dry_run_words(&plan, false);
        assert!(words.contains("would not compile. Nothing will be written:\n  E001 types/x.yaml: unknown field `y`\n"), "{}", words);
        assert!(!words.contains("Run without --dry-run") && !words.contains("E019"), "{}", words);
        assert!(words.ends_with("Put each of these right by hand, then run the dry run again.\n"), "{}", words);
        // one that compiles says so in words, and offers the move
        let plan = Plan { name: "shop".into(), from: 4, warnings_after: 1, ..Default::default() };
        let words = dry_run_words(&plan, false);
        assert!(words.contains("The result compiles: 0 errors, 1 warning.\n") && words.contains("Run without --dry-run to write it as one commit"), "{}", words);
    }

    #[test]
    fn e4_the_move_repeats_what_wants_you_after_it() {
        let changes = vec![Change { file: "actions/a.yaml".into(), row: Row::Approvals, path: vec![], key: "requires_approval_from".into(), at: "a".into(), from: "Owner above $500; Clerk otherwise".into(), to: "Owner above $500; Clerk otherwise".into() }];
        let plan = Plan { name: "shop".into(), from: 4, files: vec![("actions/a.yaml".into(), String::new(), Moved { text: String::new(), changes, rewritten: false })], may_change: vec!["stricter  send_report does send_email, which is limited to [reporting-agent].".into()], ..Default::default() };
        let mut after = String::new();
        plan.after_words(&mut after);
        let dry = dry_run_words(&plan, false);
        assert!(after.contains("Wants you afterwards") && after.contains("W160  a: `by` reads as a sentence") && after.contains("Checks that may answer differently") && after.contains("stricter  send_report"), "{}", after);
        assert!(dry.contains(&after), "the dry run says the same:\n{}\n---\n{}", dry, after);
    }

    #[test]
    fn s7_a_file_nested_too_deep_is_refused_before_it_is_parsed() {
        let t = format!("type: Odd\nextra: {}\n", "[".repeat(100_000));
        let started = std::time::Instant::now();
        let e = text("types/odd.yaml", &t, false).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(e.starts_with("types/odd.yaml nests lists or maps in brackets"), "{}", e);
    }
}
