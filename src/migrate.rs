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
pub fn text(rel: &str, text: &str, manifest: bool) -> Result<Moved, String> {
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
    let full = serde_yaml::to_string(&want).map_err(|e| format!("{}: {}", rel, e))?;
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

    pub fn apply(lines: &mut Vec<String>, c: &Change) -> Result<(), String> {
        let n = node_at(lines, &c.path)?;
        match n {
            Node::Map { end, .. } => {
                let (i, at) = find_key(lines, n, &c.key).ok_or_else(|| format!("no `{}:` line", c.key))?;
                let l = lines[i].clone();
                let v0 = at + c.key.len() + 1;
                let ve = value_end(&l, v0);
                let value = l[v0..ve].trim().to_string();
                let tail = l[ve..].to_string();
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
                        let more: Vec<String> = lines[i + 1..stop].iter().map(|x| if x.trim().is_empty() { x.clone() } else { format!("    {}", x) }).collect();
                        let pad = " ".repeat(at);
                        let (head, inner) = if c.row == Row::Approvals { ("approvals", "  - by:") } else { ("extra", "  cardinality:") };
                        let mut new = vec![format!("{}{}{}:{}", &l[..at], "", head, tail)];
                        new.push(format!("{}{} {}", pad, inner, value));
                        new.extend(more);
                        lines.splice(i..stop, new);
                    }
                    Row::Format | Row::Anchor => return Err("not a row of the table".into()),
                }
                Ok(())
            }
            Node::FlowMap { line, open, close } => {
                let l = lines[line].clone();
                let (s, vs, e) = flow_value(&l, open, close, &c.key).ok_or_else(|| format!("no `{}:` in a flow mapping", c.key))?;
                let value = l[vs..e].to_string();
                let new = match c.row {
                    Row::Renamed | Row::SourceSetting => format!("{}{}", c.to, &l[s + c.key.len()..e]),
                    Row::Cardinality | Row::Sensitivity | Row::SensitivityUnread => format!("{}: {}", c.key, c.to),
                    Row::Approvals => format!("approvals: [{{ by: {} }}]", flow_safe(&value)),
                    Row::CardinalityKept => format!("extra: {{ cardinality: {} }}", flow_safe(&value)),
                    Row::Format | Row::Anchor => return Err("not a row of the table".into()),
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
    /// Checks that may answer differently after the move (spec E4), in words.
    pub may_change: Vec<String>,
    /// The space has no history: the files it changes are copied to a backup folder first.
    pub no_history: bool,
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
        out.extend(self.files.iter().filter(|(_, _, m)| m.rewritten).map(|(f, _, _)| format!("{}: written again in full (a line could not be moved as text); its comments and layout were not kept", f)));
        out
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

/// Work out the move of one space to format 5, writing nothing.
pub fn plan(root: &std::path::Path) -> Result<Plan, String> {
    let root = root.canonicalize().map_err(|e| format!("{}: {}", root.display(), e))?;
    let raw = crate::loader::load(&root).map_err(|e| format!("{:#}", e))?;
    let name = raw.manifest.as_ref().map(|m| m.name.clone()).unwrap_or_default();
    let older = raw.older_format;
    let before = crate::ontology::Ontology::from_raw(raw);
    if let Some(sentence) = before.newer_refusal() {
        return Err(sentence);
    }
    let Some(from) = older else {
        return Ok(Plan { root, name, from: TO, ..Default::default() });
    };
    let report_before = crate::validate::validate(&before);
    let manifest = crate::loader::manifest_rel(&root, &Default::default());
    let mut plan = Plan { root: root.clone(), name, from, ..Default::default() };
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
        let m = text_of_file(&rel, &text, rel == manifest)?;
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
    // definition; one that already did not match is left alone, so W113 still says so (spec E3)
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
    plan.may_change = crate::changes::dry_run_lines(&after);
    plan.no_history = !matches!(crate::edit::git_root(&root), Ok(Some(_)));
    Ok(plan)
}

/// `text`, with the file's own path in the error.
fn text_of_file(rel: &str, t: &str, manifest: bool) -> Result<Moved, String> {
    text(rel, t, manifest)
}

/// The dry run in words (spec E9): the first few files of each kind of change, or every one with
/// `all`.
pub fn dry_run_words(plan: &Plan, all: bool) -> String {
    let mut o = String::new();
    let label = if plan.name.is_empty() { plan.root.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default() } else { plan.name.clone() };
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
        o.push_str(&format!("{:<64}{} {}\n", title, files.len(), if files.len() == 1 { "file" } else { "files" }));
        for (f, _, m) in files.iter().take(shown) {
            let picked: Vec<&Change> = m.changes.iter().filter(|c| rows.contains(&c.row)).collect();
            if rows == [Row::Approvals] {
                // the old line and the new entry, as the person will read them
                o.push_str(&format!("  {}\n", f));
                for c in picked {
                    let cut = |t: &str| if t.chars().count() > 60 { format!("{}…", t.chars().take(60).collect::<String>()) } else { t.to_string() };
                    o.push_str(&format!("      requires_approval_from: {}\n   -> approvals:\n        - by: {}\n", cut(&c.from), c.to));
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
    group(&mut o, "Closed words", &[Row::Cardinality, Row::CardinalityKept, Row::Sensitivity, Row::SensitivityUnread]);
    group(&mut o, "Source settings", &[Row::SourceSetting]);
    if plan.regraded > 0 || plan.unmatched > 0 {
        o.push_str(&format!("{:<64}trust.yaml\n  {} fingerprints written again, same grades.{}\n\n", "Grades", plan.regraded, if plan.unmatched > 0 { format!(" {} already did not match (W113).", plan.unmatched) } else { String::new() }));
    }
    let wants = plan.wants_you();
    if !wants.is_empty() {
        o.push_str(&format!("{:<64}{} {}\n", "Wants you afterwards", wants.len(), if wants.len() == 1 { "line" } else { "lines" }));
        for w in &wants {
            o.push_str(&format!("  {}\n", w));
        }
        o.push('\n');
    }
    if !plan.may_change.is_empty() {
        o.push_str(&format!("{:<64}{}\n", "Checks that may answer differently", plan.may_change.len()));
        for w in &plan.may_change {
            o.push_str(&format!("  {}\n", w));
        }
        o.push('\n');
    }
    if !plan.waiting.is_empty() {
        o.push_str(&format!("{:<64}{} {}\n  Accept them or set them aside first, or pass --leave-waiting.\n\n", "Waiting", plan.waiting.len(), if plan.waiting.len() == 1 { "proposal" } else { "proposals" }));
    }
    let n = plan.files.len() + usize::from(plan.trust.is_some());
    if plan.new_errors.is_empty() {
        o.push_str(&format!("{} {} would change. The result compiles: {} errors, {} warnings.\n", n, if n == 1 { "file" } else { "files" }, plan.errors_after, plan.warnings_after));
    } else {
        o.push_str(&format!("{} {} would change, and the result would not compile. Nothing will be written:\n", n, if n == 1 { "file" } else { "files" }));
        for e in &plan.new_errors {
            o.push_str(&format!("  {}\n", e));
        }
    }
    if plan.no_history {
        o.push_str("This space has no history: the files it changes are copied to .lorefile/migrate-backup/ first.\n");
    }
    o.push_str(&format!("Run without --dry-run to write it as one commit, \"Migrate to format {}\".\n", TO));
    o.push_str("Lorefile 0.3.x will not read this space afterwards (E019).\n");
    o
}

/// Write a planned move: refused when the result would not compile, or proposals wait (unless
/// `leave_waiting`). One commit when the space's history is its own (the repository is the space,
/// or `spaces_root`, the folder of spaces: the rule every save follows); written and left for the
/// repository's owner to commit when it lies inside another; a backup folder first when it has no
/// history at all. Returns what was done, in words.
pub fn write(plan: &Plan, leave_waiting: bool, via: &str, spaces_root: &std::path::Path) -> Result<String, String> {
    if plan.from >= TO {
        return Ok(format!("Already format {}. Nothing to do.", TO));
    }
    if !plan.new_errors.is_empty() {
        return Err(format!("The moved space would not compile, so nothing was written:\n  {}", plan.new_errors.join("\n  ")));
    }
    if !plan.waiting.is_empty() && !leave_waiting {
        return Err(format!("{} {} for a person, written in format {}'s spelling: accept {} or set {} aside first, or pass --leave-waiting.", plan.waiting.len(), if plan.waiting.len() == 1 { "proposal waits" } else { "proposals wait" }, plan.from, if plan.waiting.len() == 1 { "it" } else { "them" }, if plan.waiting.len() == 1 { "it" } else { "them" }));
    }
    let root = &plan.root;
    let mut written: Vec<String> = Vec::new();
    if plan.no_history {
        let day = chrono::Utc::now().format("%Y-%m-%d");
        let dir = root.join(".lorefile").join("migrate-backup").join(format!("format-{}-{}", plan.from, day));
        for (rel, before, _) in &plan.files {
            if before.is_empty() {
                continue;
            }
            let p = dir.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&p, before).map_err(|e| format!("backing up {}: {}", rel, e))?;
        }
        if let Some(t) = &plan.trust {
            let _ = t;
            if let Ok(b) = std::fs::read_to_string(root.join(crate::trust::FILE)) {
                let _ = std::fs::write(dir.join(crate::trust::FILE), b);
            }
        }
    }
    for (rel, before, m) in &plan.files {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // a file keeps its line ends (CRLF stays CRLF), as every save does since 0.3.6
        let text = crate::edit::keep_line_ends(Some(before.as_str()), &m.text);
        std::fs::write(&p, text).map_err(|e| format!("writing {}: {}", rel, e))?;
        written.push(rel.clone());
    }
    if let Some(t) = &plan.trust {
        let was = std::fs::read_to_string(root.join(crate::trust::FILE)).ok();
        std::fs::write(root.join(crate::trust::FILE), crate::edit::keep_line_ends(was.as_deref(), t)).map_err(|e| format!("writing trust.yaml: {}", e))?;
        written.push(crate::trust::FILE.to_string());
    }
    for id in &plan.waiting {
        let _ = crate::proposals::set_aside(root, id, via, &format!("written for format {}; propose it again", plan.from));
    }
    let mut words = format!("Moved {} to format {}: {} {} written.", if plan.name.is_empty() { "the space".to_string() } else { plan.name.clone() }, TO, written.len(), if written.len() == 1 { "file" } else { "files" });
    if plan.no_history {
        words.push_str(&format!(" The files as they were are in .lorefile/migrate-backup/format-{}-{}/.", plan.from, chrono::Utc::now().format("%Y-%m-%d")));
    } else if crate::edit::owns_history(root, spaces_root) != Some(true) {
        words.push_str(" Not committed: the space lies inside a repository that isn't its own, so its owner commits it.");
    } else {
        match crate::edit::commit_files(root, &written, &format!("Migrate to format {}", TO), via) {
            Ok(Some(h)) => words.push_str(&format!(" Committed as {} (\"Migrate to format {}\"); History's Undo takes it back.", h, TO)),
            Ok(None) => {}
            Err(e) => words.push_str(&format!(" Not committed: {}", e)),
        }
    }
    if !plan.waiting.is_empty() {
        words.push_str(&format!(" {} waiting {} set aside: written for format {}; propose {} again.", plan.waiting.len(), if plan.waiting.len() == 1 { "proposal" } else { "proposals" }, plan.from, if plan.waiting.len() == 1 { "it" } else { "them" }));
    }
    Ok(words)
}

/// `lorefile migrate --to <older>`: never a write, only what the older format can't hold.
pub fn down_words(root: &std::path::Path, to: u32) -> Result<String, String> {
    let raw = crate::loader::load(root).map_err(|e| format!("{:#}", e))?;
    let ont = crate::ontology::Ontology::from_raw(raw);
    if let Some(s) = ont.newer_refusal() {
        return Err(s);
    }
    let mut cant: Vec<String> = Vec::new();
    for a in ont.actions.values() {
        let conditional = a.approvals.len() > 1 || a.approvals.iter().any(|e| e.when.is_some() || matches!(e.by, crate::schema::OneOrMany::Many(_)));
        if conditional {
            cant.push(format!("  {:<26}{}   ({} {})", "approvals with `when`", a.file, a.approvals.len(), if a.approvals.len() == 1 { "entry" } else { "entries" }));
        }
        if !a.may_be_called_by.is_empty() {
            cant.push(format!("  {:<26}{}", "may_be_called_by", a.file));
        }
    }
    for l in &ont.relationships {
        let _ = l;
    }
    let mut o = String::new();
    if cant.is_empty() {
        o.push_str(&format!("Format {} could hold what this space says, written in its own spelling.\n", to));
    } else {
        o.push_str(&format!("Format {} can't hold what this space uses:\n", to));
        for c in cant {
            o.push_str(&c);
            o.push('\n');
        }
    }
    o.push_str("Lorefile never writes an older format. Use History to go back to before the move.\n");
    Ok(o)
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

    #[test]
    fn s7_a_file_nested_too_deep_is_refused_before_it_is_parsed() {
        let t = format!("type: Odd\nextra: {}\n", "[".repeat(100_000));
        let started = std::time::Instant::now();
        let e = text("types/odd.yaml", &t, false).unwrap_err();
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(e.starts_with("types/odd.yaml nests lists or maps in brackets"), "{}", e);
    }
}
