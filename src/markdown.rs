//! Your space as notes (#41, experimental): `lorefile export --markdown --out <folder>` writes one
//! Markdown note per entity, action, word and website, with front matter and `[[links]]`, for a
//! notes app such as Obsidian; `lorefile import --from-markdown <folder> --into <space>` reads what
//! a person edited back as **one proposal** (specs/issue-41.md in the 0.4.2 build notes).
//!
//! A note is generated when its front matter has a `lorefile:` map (Lorefile's own keys: `kind`,
//! `name`, `space`, `hash` …); any other `.md` file is the person's own, and the notes view never
//! reads it, writes over it or deletes it. One exception reads, and only reads: a `kind: markdown`
//! source (#70) names a folder of notes the space reads as rows, one row a note's front matter, in
//! place (`data::DataLayer`). Lorefile never writes there, and export refuses a folder a source of
//! the space reads. Every other front-matter key is the person's too (`tags:`,
//! `aliases:`): kept as written when a note is written again, and never read. A generated note is
//! found by its front matter, never by its file name, so a person may rename or move it. Export
//! writes over a generated note only when nobody edited it (its body still hashes to its `hash`),
//! or when what was edited is already in the space; it never deletes a file.
//!
//! The note format is pinned by [`NOTES_VERSION`] and is the same for both directions: what import
//! compares is always two notes read by one reader (the person's, and the one export would write
//! now), so anything the reader cannot tell apart is the same on both sides.
//!
//! Private definitions follow the other exports (`private::for_export`): left out and counted, or
//! with `--include-private` written with `private: true`. Without it, each prose text a note shows
//! (a description, a field's or link's, a rule's name, a website's notes) is read as the public
//! view reads it ([`seen`]): a private name it mentions reads `(private)`, as `export --ossie` and
//! MCP write it. A note's names, links and file names are the view's own, and an enum's values, a
//! unit, a rule's place and a page's pattern are values: each stays as the public view has it. Import reads that text back the
//! same way, so an unchanged `(private)` is no edit, and an edit that keeps one is not read
//! ([`keeps_private`]). A website note is built only from what
//! `site::describe_block` gives, so no login, query or secret in a source's settings is ever
//! written. Lorefile keeps and never executes: nothing here opens a site or reads a credential.

use crate::ontology::{snake, Ontology};
use crate::schema::AREA_SEP;
use serde_json::{json, Value as Json};
use serde_yaml::Value as Yaml;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The note format's version, printed in the index note. A change to the front matter, the file
/// names or what import reads raises it.
pub const NOTES_VERSION: u32 = 1;
/// At most this many `.md` files are looked at under a notes folder; a note larger than
/// `MAX_NOTE_BYTES` is the person's own and never read. The same limits as a markdown source's.
pub use crate::data::{MAX_NOTES, MAX_NOTE_BYTES};
/// The headings an entity note is split at, in the order export writes them.
pub const ENTITY_HEADINGS: [&str; 7] = ["## Fields", "## Links", "## Linked from", "## Kind of", "## Also called", "## Rules", "## Actions"];
/// Why import doesn't read an edit that keeps `(private)` (`keeps_private`), after what was edited.
pub const KEEPS_PRIVATE: &str = "names a private definition, which the note shows as (private)";
/// What an empty description reads as.
const NO_DESCRIPTION: &str = "_No description yet._";
/// What an empty "Links" or "Also called" section holds, so a person has a place to type.
const NONE_YET: &str = "_None yet._";
/// Windows device names: a file can't be called one in any case.
const DEVICE_NAMES: [&str; 22] = ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];

// ===========================================================================
// What gets a note
// ===========================================================================

/// The kinds of note, in the order export places them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Index,
    Entity,
    Action,
    Word,
    Site,
}

impl Kind {
    /// The value of the `lorefile:` key.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Index => "index",
            Kind::Entity => "entity",
            Kind::Action => "action",
            Kind::Word => "word",
            Kind::Site => "site",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s.trim() {
            "index" => Kind::Index,
            "entity" => Kind::Entity,
            "action" => Kind::Action,
            "word" => Kind::Word,
            "site" => Kind::Site,
            _ => return None,
        })
    }

    /// The folder a new note of this kind goes in.
    fn folder(self) -> &'static str {
        match self {
            Kind::Index => "",
            Kind::Entity => "entities",
            Kind::Action => "actions",
            Kind::Word => "words",
            Kind::Site => "sites",
        }
    }
}

/// One definition with a note: its kind, its exact name, and a word's `in:` scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub kind: Kind,
    pub name: String,
    pub scope: Option<String>,
}

impl Id {
    fn new(kind: Kind, name: &str) -> Id {
        Id { kind, name: name.to_string(), scope: None }
    }

    /// "entity Project", "word gig in Sales".
    pub fn words(&self) -> String {
        match &self.scope {
            Some(s) => format!("{} {} in {}", self.kind.word(), self.name, s),
            None => format!("{} {}", self.kind.word(), self.name),
        }
    }
}

/// Every definition that gets a note, in placement order: the index, the entities, the actions,
/// the words, the websites; inside a kind by name in byte order.
pub fn ids(view: &Ontology) -> Vec<Id> {
    let mut out = vec![Id::new(Kind::Index, &view.manifest.name)];
    let mut ents: Vec<&String> = view.types.keys().collect();
    ents.sort();
    out.extend(ents.into_iter().map(|n| Id::new(Kind::Entity, n)));
    let mut acts: Vec<&String> = view.actions.keys().collect();
    acts.sort();
    out.extend(acts.into_iter().map(|n| Id::new(Kind::Action, n)));
    let mut words: Vec<Id> = view.glossary.iter().map(|g| Id { kind: Kind::Word, name: g.term.clone(), scope: g.scope.clone().filter(|s| !s.trim().is_empty()) }).collect();
    words.sort();
    words.dedup();
    out.extend(words);
    let mut sites: Vec<String> = crate::site::sites(view).into_iter().map(|s| s.connection).collect();
    sites.sort();
    sites.dedup();
    out.extend(sites.iter().map(|n| Id::new(Kind::Site, n)));
    out
}

// ===========================================================================
// File names
// ===========================================================================

/// A name made safe for a file on every system (rule 2): `\ / : * ? " < > | # ^ [ ]` and control
/// characters become `-`, spaces and dots go from both ends, at most 80 characters, and a Windows
/// device name or nothing at all is `unnamed`.
pub fn clean(name: &str) -> String {
    let swapped: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|#^[]".contains(c) { '-' } else { c }).collect();
    let trim = |s: &str| s.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    let cut: String = trim(&swapped).chars().take(80).collect();
    let out = trim(&cut);
    if out.is_empty() || DEVICE_NAMES.contains(&out.to_lowercase().as_str()) {
        "unnamed".to_string()
    } else {
        out
    }
}

/// The base name of a definition's note, before the number that makes it unique, and the kind's
/// suffix: ("Project", ""), ("close_project", " (action)"), ("gig", " (word, Sales)").
fn stem(id: &Id) -> (String, String) {
    let suffix = match id.kind {
        Kind::Entity => String::new(),
        Kind::Action => " (action)".into(),
        Kind::Word => match &id.scope {
            Some(s) => format!(" (word, {})", clean(s)),
            None => " (word)".into(),
        },
        Kind::Site => " (site)".into(),
        Kind::Index => " (lorefile)".into(),
    };
    (clean(&id.name), suffix)
}

/// The `n`th candidate base name: `Order`, `Order 2`, `gig 2 (word)`.
pub fn file_base(id: &Id, n: usize) -> String {
    let (base, suffix) = stem(id);
    if n <= 1 { format!("{}{}", base, suffix) } else { format!("{} {}{}", base, n, suffix) }
}

// ===========================================================================
// Text: normalising and hashing
// ===========================================================================

/// A body as it is compared and hashed: no BOM, `\n` line ends, no spaces or tabs at a line's end,
/// no blank lines at the start or the end.
pub fn normalise(s: &str) -> String {
    let s = s.strip_prefix('\u{feff}').unwrap_or(s).replace("\r\n", "\n");
    let lines: Vec<&str> = s.split('\n').map(|l| l.trim_end_matches([' ', '\t'])).collect();
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.is_empty()).map(|i| i + 1).unwrap_or(start);
    lines[start..end].join("\n")
}

fn sha_hex(s: &str, n: usize) -> String {
    let d = Sha256::digest(s.as_bytes());
    d.iter().map(|b| format!("{:02x}", b)).collect::<String>()[..n].to_string()
}

/// The `hash:` of a body: 12 hex characters of its SHA-256, normalised.
pub fn body_hash(body: &str) -> String {
    sha_hex(&normalise(body), 12)
}

/// A description's hash in `base:`: 8 hex characters of the SHA-256 of its text as read.
pub fn text_hash(text: &str) -> String {
    sha_hex(text, 8)
}

/// Runs of whitespace as one space, trimmed: a field's or a link's description on one line.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A front-matter value: plain when YAML reads it back as the same text, else double-quoted with
/// every line break, tab and other control character escaped, so no name can close the front
/// matter or start a key of its own.
fn yaml_value(s: &str) -> String {
    let plain = s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || " _.-".contains(c))
        && !s.ends_with(' ')
        && !["true", "false", "null", "yes", "no", "on", "off", "~"].contains(&s.to_lowercase().as_str());
    if plain {
        return s.to_string();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}') => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ===========================================================================
// Rendering
// ===========================================================================

/// A note export would write, before its front matter's hash: what it is about and its body.
#[derive(Debug, Clone)]
pub struct Note {
    pub id: Id,
    /// An entity's area as written.
    pub area: Option<String>,
    /// Private (only in an `--include-private` export).
    pub private: bool,
    /// The body, normalised.
    pub body: String,
    /// An entity note's `base:` lines: `description <h>`, `field <name> <h>`, `link <name> <h>`.
    pub base: Vec<String>,
}

impl Note {
    /// The whole file: front matter (Lorefile's own keys under one `lorefile:` map, then `kept`,
    /// the keys a person or a notes app added, as written), a blank line, the body and one newline.
    pub fn text(&self, space: &str, kept: &str) -> String {
        let mut fm = String::from("---\nlorefile:\n");
        let mut put = |k: &str, v: &str| fm.push_str(&format!("  {}: {}\n", k, yaml_value(v)));
        put("kind", self.id.kind.word());
        put("name", &self.id.name);
        put("space", space);
        put("hash", &body_hash(&self.body));
        if let Some(a) = self.area.as_deref().filter(|a| !a.trim().is_empty()) {
            put("area", a.trim());
        }
        if let Some(s) = &self.id.scope {
            put("in", s);
        }
        if self.private {
            fm.push_str("  private: true\n");
        }
        if self.id.kind == Kind::Entity {
            fm.push_str("  base:\n");
            for b in &self.base {
                fm.push_str(&format!("    - {}\n", yaml_value(b)));
            }
        }
        fm.push_str(kept);
        fm.push_str("---\n\n");
        fm.push_str(&self.body);
        fm.push('\n');
        fm
    }
}

/// The base names of the notes in one export, for links.
#[derive(Debug, Clone, Default)]
pub struct Names(pub HashMap<Id, String>);

impl Names {
    /// `[[Client]]`, `[[gig (word)|gig]]`, or the plain name when it has no note here. A name a
    /// link can't hold (`[`, `]`, `|`, a line break) is left out after the bar.
    fn link(&self, id: &Id, shown: &str) -> String {
        match self.0.get(id) {
            None => shown.to_string(),
            Some(base) if base == shown || shown.contains(['[', ']', '|', '\n', '\r']) => format!("[[{}]]", base),
            Some(base) => format!("[[{}|{}]]", base, shown),
        }
    }
}

/// The entity a name means in the view: by its exact name, else the one that equals it without case.
fn entity_named<'a>(view: &'a Ontology, name: &str) -> Option<&'a String> {
    let n = name.trim();
    if let Some((k, _)) = view.types.get_key_value(n) {
        return Some(k);
    }
    let lower = n.to_lowercase();
    let mut hits = view.types.keys().filter(|k| k.to_lowercase() == lower);
    match (hits.next(), hits.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// A link to an entity by any spelling of its name, or the name as text when it has no note.
fn entity_link(view: &Ontology, names: &Names, name: &str) -> String {
    match entity_named(view, name) {
        Some(e) => names.link(&Id::new(Kind::Entity, e), e),
        None => name.trim().to_string(),
    }
}

/// A shown definition's prose as a note shows it (#51, 0.4.3): on the public view (without
/// `--include-private`), a private name it mentions reads `(private)` (`Ontology::seen`), as
/// `export --ossie` and MCP write it; on the marked view, as written. Only for prose: a name, a
/// link, a file name or a value (an enum's, a unit, a pattern) never goes through it.
fn seen(view: &Ontology, text: &str) -> String {
    let s = view.seen(text);
    if !s.contains("[[") || !s.contains(crate::private::PLACEHOLDER) {
        return s.into_owned();
    }
    // a `[[link]]` in prose whose target is hidden would be a dead link to a note called
    // "(private)": it is plain text, its alias if it has one (the 0.4.3 review, ont notes)
    static HIDDEN_LINK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = HIDDEN_LINK.get_or_init(|| regex::Regex::new(r"\[\[([^\]|]*\(private\)[^\]|]*)(?:\|([^\]]*))?\]\]").expect("a fixed pattern"));
    re.replace_all(&s, |c: &regex::Captures| c.get(2).map(|a| a.as_str()).unwrap_or(&c[1]).to_string()).into_owned()
}

/// An entity note as the reader reads it with its descriptions as written, not as the public view
/// shows them: what a note 0.4.2 wrote carried, and so what its `base:` hashes are of. `None` when
/// the view shows every text as written (nothing private, or `--include-private`).
fn written_entity(view: &Ontology, entity: &str) -> Option<Read> {
    view.masked.as_ref()?;
    Some(read_entity(&normalise(&entity_body(view, entity, &Names::default(), false))))
}

/// What import compares a note's text with (`three_way`): the text as the note would show it now,
/// or, when the note's `base:` hash is of the text as written and that differs (a note 0.4.2 wrote,
/// whose descriptions name a private definition), the text as written, so the person's edit is
/// read as 0.4.2 read it (the 0.4.3 reviews, ont S2 and eng S1). That note carries the real name.
fn compared<'a>(shown: &'a str, written: Option<&'a str>, base: Option<&str>) -> &'a str {
    match (written, base) {
        (Some(w), Some(b)) if w != shown && text_hash(w) == b => w,
        _ => shown,
    }
}

/// Whether an edited text would write `(private)` over a private name: the person's note still
/// shows the placeholder, and the space's own text (`written`) names a private definition there.
/// Import doesn't read such an edit (the note can't say which name stood there).
fn keeps_private(view: &Ontology, written: &str, edited: &str) -> bool {
    edited.contains(crate::private::PLACEHOLDER) && view.seen(written) != written
}

/// A description's lines as a note holds them: a line that starts with `#`, or that is a rule or an
/// underline (`---`, `***`, `===`), gets a `\` so it is never read as a heading or a rule.
fn description_lines(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return NO_DESCRIPTION.to_string();
    }
    t.replace("\r\n", "\n").split('\n').map(|l| if needs_escape(l) { format!("\\{}", l) } else { l.to_string() }).collect::<Vec<_>>().join("\n")
}

/// A description line export writes with a `\` in front, and import reads without it.
fn needs_escape(line: &str) -> bool {
    line.trim_start().starts_with('#') || is_rule(line) || is_underline(line)
}

fn yaml_text(v: &Yaml) -> String {
    match v {
        Yaml::String(s) => s.clone(),
        Yaml::Number(n) => n.to_string(),
        Yaml::Bool(b) => b.to_string(),
        Yaml::Null => "null".into(),
        other => serde_yaml::to_string(other).map(|s| s.trim().to_string()).unwrap_or_default(),
    }
}

/// A section: its heading and lines, left out when it has none.
fn section(out: &mut Vec<String>, heading: &str, items: Vec<String>, always: bool) {
    if items.is_empty() && !always {
        return;
    }
    out.push(heading.to_string());
    out.push(String::new());
    if items.is_empty() {
        out.push(NONE_YET.to_string());
    } else {
        out.extend(items);
    }
    out.push(String::new());
}

/// The body of one definition's note (normalised), with its `base:` lines for an entity.
pub fn render(view: &Ontology, id: &Id, names: &Names) -> Note {
    let mut note = Note { id: id.clone(), area: None, private: false, body: String::new(), base: Vec::new() };
    let body = match id.kind {
        Kind::Index => index_body(view, names),
        Kind::Entity => {
            let t = view.types.get(&id.name);
            note.area = view.domain_of(&id.name);
            note.private = t.is_some_and(|t| t.private);
            entity_body(view, &id.name, names, true)
        }
        Kind::Action => {
            note.private = view.actions.get(&id.name).is_some_and(|a| a.private);
            action_body(view, &id.name, names)
        }
        Kind::Word => {
            let g = view.glossary.iter().find(|g| g.term == id.name && g.scope.clone().filter(|s| !s.trim().is_empty()) == id.scope);
            note.private = g.is_some_and(|g| g.private);
            word_body(view, id, names)
        }
        Kind::Site => {
            note.private = view.sources.get(&id.name).is_some_and(|s| s.private);
            site_body(view, &id.name, names)
        }
    };
    note.body = normalise(&body);
    if id.kind == Kind::Entity {
        // the hashes of what the reader reads back, so "the space did not change" is exact
        let r = read_entity(&note.body);
        note.base.push(format!("description {}", text_hash(&r.description)));
        note.base.extend(r.fields.iter().map(|f| format!("field {} {}", f.name, text_hash(&f.description))));
        note.base.extend(r.links.iter().map(|l| format!("link {} {}", l.name, text_hash(&l.description))));
    }
    note
}

/// Where a field an entity doesn't write itself comes from: `Engagement` (a parent), `set validity`
/// (a field set). A parent or a set the view doesn't show is never named.
fn came_from(view: &Ontology, t: &crate::schema::TypeDef, field: &str) -> Option<String> {
    if let Some(parent) = t.inherited.get(field) {
        return Some(if view.types.contains_key(parent) { parent.clone() } else { "a parent".to_string() });
    }
    let set = t.from_set.get(field)?;
    Some(if view.field_sets.keys().any(|k| k.eq_ignore_ascii_case(set)) { format!("set {}", set) } else { "a field set".to_string() })
}

/// One rule as a note lists it: `- PR-001 No promotion stacking (block, on the link discounted_by)`;
/// where it sits is said when it is not written on `here` itself.
fn rule_line(view: &Ontology, c: &crate::schema::Constraint, here: &str) -> String {
    let on = c.applies_to.trim();
    let place = if on == here {
        String::new()
    } else if let Some(e) = entity_named(view, on) {
        format!(", on {}", e)
    } else if view.actions.contains_key(on) {
        format!(", on the action {}", on)
    } else if view.field_sets.keys().any(|k| k.eq_ignore_ascii_case(on)) {
        format!(", on the field set {}", on)
    } else if !view.relationship(on).is_empty() {
        format!(", on the link {}", on)
    } else {
        format!(", on {}", one_line(on))
    };
    format!("- {} {} ({}{})", c.id, one_line(&seen(view, &c.name)), c.severity, place)
}

/// An entity note's body; with `mask` false, its descriptions as written (`written_entity`).
fn entity_body(view: &Ontology, name: &str, names: &Names, mask: bool) -> String {
    let seen = |view: &Ontology, text: &str| if mask { seen(view, text) } else { text.to_string() };
    let Some(t) = view.types.get(name) else { return format!("# {}\n", name) };
    let mut out = vec![format!("# {}", one_line(&t.name)), String::new(), description_lines(&seen(view, &t.description)), String::new()];
    // fields
    let fields: Vec<String> = t
        .properties
        .iter()
        .map(|(f, spec)| {
            let p = spec.normalize();
            let mut words: Vec<String> = Vec::new();
            let kind = p.kind.trim();
            if kind.eq_ignore_ascii_case("enum") && !p.values.is_empty() {
                words.push(format!("enum: {}", p.values.iter().map(yaml_text).collect::<Vec<_>>().join(", ")));
            } else if !kind.is_empty() {
                words.push(kind.to_string());
            }
            if p.key {
                words.push("key".into());
            }
            if let Some(u) = p.unit.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                words.push(u.to_string());
            }
            if let Some(from) = came_from(view, t, f) {
                words.push(format!("from {}", from));
            }
            if p.private {
                words.push("private".into());
            }
            let mut line = format!("- **{}**", one_line(f));
            if !words.is_empty() {
                line.push_str(&format!(" ({})", words.join(", ")));
            }
            let d = one_line(&seen(view, &p.description));
            if !d.is_empty() {
                line.push_str(&format!(": {}", d));
            }
            line
        })
        .collect();
    section(&mut out, "## Fields", fields, false);
    // links that start here
    let links: Vec<String> = view
        .relationships
        .iter()
        .filter(|r| r.from == t.name)
        .map(|r| {
            let mut line = format!("- **{}** → {}", one_line(&r.name), entity_link(view, names, &r.to));
            if !r.cardinality.trim().is_empty() {
                line.push_str(&format!(" ({})", r.cardinality.trim()));
            }
            let d = one_line(&seen(view, &r.description));
            if !d.is_empty() {
                line.push_str(&format!(": {}", d));
            }
            line
        })
        .collect();
    section(&mut out, "## Links", links, true);
    // links of other entities that end here
    let from: Vec<String> = view
        .relationships
        .iter()
        .filter(|r| r.from != t.name && entity_named(view, &r.to).is_some_and(|e| *e == t.name))
        .map(|r| {
            let mut line = format!("- {} **{}**", entity_link(view, names, &r.from), r.name);
            if !r.cardinality.trim().is_empty() {
                line.push_str(&format!(" ({})", r.cardinality.trim()));
            }
            line
        })
        .collect();
    section(&mut out, "## Linked from", from, false);
    let parents: Vec<String> = t.extends.as_ref().map(|e| e.all()).unwrap_or_default().iter().map(|p| format!("- {}", entity_link(view, names, p))).collect();
    section(&mut out, "## Kind of", parents, false);
    let mut words: Vec<&crate::schema::GlossaryTerm> = view.glossary.iter().filter(|g| entity_named(view, &g.means).is_some_and(|e| *e == t.name)).collect();
    words.sort_by(|a, b| a.term.cmp(&b.term).then(a.scope.cmp(&b.scope)));
    let called: Vec<String> = words.iter().map(|g| format!("- {}", names.link(&Id { kind: Kind::Word, name: g.term.clone(), scope: g.scope.clone().filter(|s| !s.trim().is_empty()) }, &g.term))).collect();
    section(&mut out, "## Also called", called, true);
    // what `lorefile rules` lists: its own, its parents', its field sets' and its links' rules, and
    // a count of those on the actions that take it
    let mut rules: Vec<String> = view.constraints_for(&t.name).iter().map(|c| rule_line(view, c, &t.name)).collect();
    let on_actions = view.rules_on_actions_taking(&t.name);
    if !on_actions.is_empty() {
        let n: usize = on_actions.iter().map(|(_, ids)| ids.len()).sum();
        let list: Vec<String> = on_actions.iter().map(|(a, ids)| format!("{} ({})", one_line(a), ids.join(", "))).collect();
        rules.push(format!("_And {} on the actions that take it: {}_", n, list.join(", ")));
    }
    section(&mut out, "## Rules", rules, false);
    let mut acts: Vec<&String> = view.actions.values().filter(|a| a.input_entities().iter().any(|(_, e)| entity_named(view, e).is_some_and(|e| *e == t.name))).map(|a| &a.name).collect();
    acts.sort();
    acts.dedup();
    section(&mut out, "## Actions", acts.iter().map(|a| format!("- {}", names.link(&Id::new(Kind::Action, a), a))).collect(), false);
    out.join("\n")
}

fn action_body(view: &Ontology, name: &str, names: &Names) -> String {
    let Some(a) = view.actions.get(name) else { return format!("# {}\n", name) };
    let mut out = vec![format!("# {}", one_line(&a.name)), String::new(), description_lines(&seen(view, &a.description)), String::new()];
    let takes: Vec<String> = a
        .inputs
        .iter()
        .map(|(input, written)| {
            let spec = crate::schema::InputSpec::parse(written);
            let what = match &spec.value {
                Some(v) if v == "enum" => format!("enum[{}]", spec.values.join(", ")),
                Some(v) => v.clone(),
                None => spec.entities.iter().map(|e| if e == crate::private::PLACEHOLDER { e.clone() } else { entity_link(view, names, e) }).collect::<Vec<_>>().join(" | "),
            };
            format!("- **{}**: {}{}", input, what, if spec.optional { " (optional)" } else { "" })
        })
        .collect();
    section(&mut out, "## Takes", takes, false);
    // what `lorefile rules` lists: every rule its check runs, less what it skips
    let lines: Vec<String> = view.constraints_for(&a.name).iter().map(|c| rule_line(view, c, &a.name)).collect();
    section(&mut out, "## Rules", lines, false);
    out.join("\n")
}

fn word_body(view: &Ontology, id: &Id, names: &Names) -> String {
    let Some(g) = view.glossary.iter().find(|g| g.term == id.name && g.scope.clone().filter(|s| !s.trim().is_empty()) == id.scope) else { return format!("# {}\n", id.name) };
    let means = if let Some(e) = entity_named(view, &g.means) {
        names.link(&Id::new(Kind::Entity, e), e)
    } else if view.actions.contains_key(g.means.trim()) {
        names.link(&Id::new(Kind::Action, g.means.trim()), g.means.trim())
    } else if let Some((e, f)) = view.word_field(&g.means) {
        // a word for a field (0.4.21): "Means the field onboarding_contact of [[Client]]."
        format!("the field {} of {}", f, names.link(&Id::new(Kind::Entity, &e), &e))
    } else {
        g.means.trim().to_string()
    };
    let scope = id.scope.as_ref().map(|s| format!(" in {}", s)).unwrap_or_default();
    let mut out = vec![format!("# {}", one_line(&g.term)), String::new(), format!("Means {}{}.", means, scope)];
    if !g.description.trim().is_empty() {
        out.push(String::new());
        out.push(description_lines(&seen(view, &g.description)));
    }
    out.join("\n")
}

/// A website's note, from `site::describe_block` only: every address there is already cleaned and
/// masked, and nothing that looks like a login is in it.
fn site_body(view: &Ontology, connection: &str, names: &Names) -> String {
    let Some(src) = view.sources.get(connection) else { return format!("# {}\n", connection) };
    let Some(site) = crate::site::read(src) else { return format!("# {}\n", connection) };
    let block = crate::site::describe_block(view, &site);
    let text = |k: &str| block.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut out = vec![format!("# {}", one_line(connection)), String::new()];
    if !src.description.trim().is_empty() {
        out.push(description_lines(&seen(view, &src.description)));
        out.push(String::new());
    }
    let mut head = Vec::new();
    if let Some(u) = text("url") {
        head.push(format!("Address: {}", u));
    }
    if let Some(a) = text("signed_in_as") {
        head.push(format!("Signed in as: {}", a));
    }
    if !head.is_empty() {
        out.extend(head);
        out.push(String::new());
    }
    let pages: Vec<String> = block
        .get("pages")
        .and_then(|p| p.as_array())
        .map(|ps| {
            ps.iter()
                .map(|p| {
                    let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let pattern = p.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
                    let holds: Vec<String> = p.get("holds").and_then(|h| h.as_array()).map(|h| h.iter().filter_map(|x| x.as_str()).map(|x| entity_link(view, names, x)).collect()).unwrap_or_default();
                    let mut line = format!("- **{}**: {}", seen(view, name), pattern);
                    if !holds.is_empty() {
                        line.push_str(&format!(" (holds {})", holds.join(", ")));
                    }
                    line
                })
                .collect()
        })
        .unwrap_or_default();
    section(&mut out, "## Pages", pages, false);
    let notes: Vec<String> = block.get("notes").and_then(|n| n.as_array()).map(|n| n.iter().filter_map(|x| x.as_str()).map(|x| format!("- {}", seen(view, x))).collect()).unwrap_or_default();
    section(&mut out, "## Notes", notes, false);
    if let Some(w) = text("words") {
        out.push(seen(view, &w));
    }
    out.join("\n")
}

fn index_body(view: &Ontology, names: &Names) -> String {
    let mut out = vec![
        format!("# {}", one_line(&view.manifest.name)),
        String::new(),
        format!("Notes written by `lorefile export --markdown` (notes format {}). One note per entity, action, word and website.", NOTES_VERSION),
        String::new(),
        "You can edit a description on an entity note, add a word under \"Also called\", or add a link under \"Links\". Then run `lorefile import --from-markdown <this folder> --into <the space>`. Your edits wait as one proposal until you accept it on the page. Nothing else you type is sent to the space, and Lorefile never writes over a note you edited.".to_string(),
        String::new(),
    ];
    // what "(private)" means, when this export left something out (the 0.4.3 review, ont S4)
    if view.masked.is_some() {
        out.push("Where a description names something this space keeps private, these notes show (private). Leave those words as they are: an edit that keeps (private) is not read, since a note can't say which name stood there. To edit such a description, export with --include-private, or edit it on the page.".to_string());
        out.push(String::new());
    }
    // entities by their top-level area: the manifest's areas in order, then any other, then none
    let top = |t: &crate::schema::TypeDef| view.domain_of(&t.name).map(|d| d.split(AREA_SEP).next().unwrap_or(&d).trim().to_string()).filter(|d| !d.is_empty());
    let mut order: Vec<String> = view.manifest.domains.iter().map(|d| d.name.clone()).collect();
    let mut others: Vec<String> = view.types.values().filter_map(top).filter(|a| !order.contains(a)).collect();
    others.sort();
    others.dedup();
    order.extend(others);
    let link = |n: &String| format!("- {}", names.link(&Id::new(Kind::Entity, n), n));
    for area in &order {
        let mut ents: Vec<&String> = view.types.values().filter(|t| top(t).as_deref() == Some(area.as_str())).map(|t| &t.name).collect();
        ents.sort();
        section(&mut out, &format!("## {}", area), ents.into_iter().map(link).collect(), false);
    }
    let mut none: Vec<&String> = view.types.values().filter(|t| top(t).is_none()).map(|t| &t.name).collect();
    none.sort();
    section(&mut out, "## No area", none.into_iter().map(link).collect(), false);
    let mut acts: Vec<&String> = view.actions.keys().collect();
    acts.sort();
    section(&mut out, "## Actions", acts.into_iter().map(|a| format!("- {}", names.link(&Id::new(Kind::Action, a), a))).collect(), false);
    let words: Vec<Id> = ids(view).into_iter().filter(|i| i.kind == Kind::Word).collect();
    section(&mut out, "## Words", words.iter().map(|w| format!("- {}", names.link(w, &w.name))).collect(), false);
    let sites: Vec<Id> = ids(view).into_iter().filter(|i| i.kind == Kind::Site).collect();
    section(&mut out, "## Websites", sites.iter().map(|s| format!("- {}", names.link(s, &s.name))).collect(), false);
    out.join("\n")
}

// ===========================================================================
// Reading a note
// ===========================================================================

/// What a generated note's front matter says. Only these keys are read; every other one
/// (`private`, `area`, anything a person adds) is ignored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Front {
    pub kind: String,
    pub name: String,
    pub space: String,
    pub scope: Option<String>,
    pub hash: String,
    pub base: Vec<String>,
}

impl Front {
    /// The definition the note is about, when its kind is one this Lorefile reads.
    pub fn id(&self) -> Option<Id> {
        let kind = Kind::parse(&self.kind)?;
        Some(Id { kind, name: self.name.clone(), scope: if kind == Kind::Word { self.scope.clone().filter(|s| !s.trim().is_empty()) } else { None } })
    }

    /// The hash `base:` holds for one description: `description`, `field <name>`, `link <name>`.
    pub fn base_hash(&self, what: &str) -> Option<String> {
        self.base.iter().find_map(|l| {
            let (head, h) = l.trim().rsplit_once(' ')?;
            (head.trim() == what).then(|| h.trim().to_string())
        })
    }
}

fn scalar_text(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The front matter's keys that are not Lorefile's, as written: every top-level key but `lorefile`,
/// with the lines under it (a comment or a blank line goes with the key above it), each line ending
/// in a line break.
fn foreign_keys(yaml: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let mut ours = false;
    for line in yaml.split('\n') {
        if line.chars().next().is_some_and(|c| !matches!(c, ' ' | '\t' | '#' | '-')) {
            let key = line.split(':').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
            ours = key == "lorefile";
        }
        if !ours {
            lines.push(line);
        }
    }
    let start = lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.trim().is_empty()).map(|i| i + 1).unwrap_or(start);
    lines[start..end].iter().map(|l| format!("{}\n", l)).collect()
}

/// A note's front matter, body and the front-matter keys that are not Lorefile's, when it is
/// generated: its first line is `---`, another `---` closes it within the first 200 lines, what is
/// between is a YAML mapping, and that mapping's `lorefile` is a map with a text `kind`. Anything
/// else is the person's own.
pub fn parse_note(text: &str) -> Option<(Front, String, String)> {
    // the front matter as a markdown source reads it too (#70): one reader for both
    let (yaml, body) = crate::data::front_matter(text)?;
    let doc: Yaml = serde_yaml::from_str(&yaml).ok()?;
    let ours = doc.as_mapping()?.get(Yaml::String("lorefile".into()))?.as_mapping()?;
    let get = |k: &str| ours.get(Yaml::String(k.into()));
    let kind = match get("kind")? {
        Yaml::String(s) => s.clone(),
        _ => return None,
    };
    let front = Front {
        kind,
        name: get("name").and_then(scalar_text).unwrap_or_default(),
        space: get("space").and_then(scalar_text).unwrap_or_default(),
        scope: get("in").and_then(scalar_text),
        hash: get("hash").and_then(scalar_text).unwrap_or_default(),
        base: get("base").and_then(|b| b.as_sequence()).map(|s| s.iter().filter_map(scalar_text).collect()).unwrap_or_default(),
    };
    Some((front, body, foreign_keys(&yaml)))
}

/// One item of a section: a field, a link or a word, as the reader finds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    pub name: String,
    /// A field's type words; a link's cardinality.
    pub types: String,
    /// A link's target, as the link says it (before any `|` or `#`, after the last `/`).
    pub target: Option<String>,
    pub description: String,
}

/// An entity note as the reader reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub title: Option<String>,
    pub description: String,
    pub fields: Vec<Item>,
    pub links: Vec<Item>,
    /// Items under "Links" without a `[[target]]`: not a link the reader can read.
    pub odd_links: usize,
    /// "Also called": each word's term and the description written after it.
    pub words: Vec<Item>,
    /// The raw items of "Linked from", "Kind of", "Rules" and "Actions", by heading.
    pub views: Vec<(String, BTreeSet<String>)>,
    /// Lines of the person's own inside the sections.
    pub left_over: usize,
}

/// The name an item starts with: between the first `**` pair, else the first word; and what follows.
fn item_name(s: &str) -> (String, String) {
    if let Some(a) = s.find("**") {
        if let Some(b) = s[a + 2..].find("**") {
            return (s[a + 2..a + 2 + b].trim().to_string(), s[a + 2 + b + 2..].to_string());
        }
    }
    let t = s.trim_start();
    let end = t.find(char::is_whitespace).unwrap_or(t.len());
    (t[..end].trim_end_matches(':').to_string(), t[end..].to_string())
}

/// The text of a `[[link]]`'s target: before any `|` or `#`, after the last `/`.
fn link_target(inner: &str) -> String {
    let t = inner.split(['|', '#']).next().unwrap_or("");
    t.rsplit('/').next().unwrap_or("").trim().to_string()
}

/// The first `[[…]]` in a text: its inside, and where it ends.
fn first_link(s: &str) -> Option<(String, usize)> {
    let a = s.find("[[")?;
    let b = s[a + 2..].find("]]")?;
    Some((s[a + 2..a + 2 + b].to_string(), a + 2 + b + 2))
}

fn field_item(s: &str) -> Item {
    let (name, rest) = item_name(s);
    let (types, description) = match rest.find('(') {
        Some(a) => {
            let types = rest[a + 1..].find(')').map(|b| rest[a + 1..a + 1 + b].to_string()).unwrap_or_default();
            let desc = rest.find("): ").map(|i| rest[i + 3..].to_string()).unwrap_or_default();
            (types, desc)
        }
        None => (String::new(), rest.find(": ").map(|i| rest[i + 2..].to_string()).unwrap_or_default()),
    };
    Item { name, types: one_line(&types), target: None, description: one_line(&description) }
}

fn link_item(s: &str) -> Option<Item> {
    let (name, rest) = item_name(s);
    if !rest.contains('→') && !rest.contains("->") {
        return None;
    }
    let (inner, end) = first_link(&rest)?;
    let after = &rest[end..];
    let (card, description) = match after.find('(') {
        Some(a) => {
            let card = after[a + 1..].find(')').map(|b| after[a + 1..a + 1 + b].to_string()).unwrap_or_default();
            (card, after.find("): ").map(|i| after[i + 3..].to_string()).unwrap_or_default())
        }
        None => (String::new(), after.strip_prefix(": ").map(str::to_string).unwrap_or_default()),
    };
    Some(Item { name, types: one_line(&card), target: Some(link_target(&inner)), description: one_line(&description) })
}

fn word_item(s: &str) -> Item {
    if let Some((inner, end)) = first_link(s) {
        let term = match inner.split_once('|') {
            Some((_, alias)) => alias.trim().to_string(),
            None => {
                let t = link_target(&inner);
                match t.rfind(" (word") {
                    Some(i) if t.ends_with(')') => t[..i].trim().to_string(),
                    _ => t,
                }
            }
        };
        let description = s[end..].strip_prefix(": ").map(one_line).unwrap_or_default();
        return Item { name: term, description, ..Item::default() };
    }
    match s.split_once(": ") {
        Some((t, d)) => Item { name: t.trim().to_string(), description: one_line(d), ..Item::default() },
        None => Item { name: s.trim().to_string(), ..Item::default() },
    }
}

/// A Markdown heading: up to three spaces, one to six `#`, then a space or the line's end. (`#tag`
/// is a tag, and `\## Fields` is a description line export escaped.)
fn is_heading(line: &str) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return false;
    }
    let hashes = t.chars().take_while(|&c| c == '#').count();
    (1..=6).contains(&hashes) && t[hashes..].chars().next().is_none_or(|c| c == ' ' || c == '\t')
}

/// A Markdown rule (thematic break): up to three spaces, then three or more of one of `-`, `*` or
/// `_`, with only spaces or tabs between them.
fn is_rule(line: &str) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return false;
    }
    let marks: Vec<char> = t.chars().filter(|c| !matches!(c, ' ' | '\t')).collect();
    marks.len() >= 3 && matches!(marks[0], '-' | '*' | '_') && marks.iter().all(|&c| c == marks[0])
}

/// A Markdown heading's underline (setext): up to three spaces, then one or more `=`, or one or
/// more `-`, and nothing else. The line above it is a heading.
fn is_underline(line: &str) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 || t.is_empty() {
        return false;
    }
    let t = t.trim_end();
    !t.is_empty() && (t.chars().all(|c| c == '=') || t.chars().all(|c| c == '-'))
}

/// One of a section's own items, as export writes them: a line that starts with `- `.
fn is_bullet(t: &str) -> bool {
    t.starts_with("- ") || t == "-"
}

/// An entity note's body read: the title, the description (the text between the title and the
/// first heading of any kind, or a rule line), and the items of each of the seven known sections.
/// Any other heading is the person's own, written with `#` or underlined with `===` or `---`, and
/// so is a rule line: it ends the section above it, and nothing under it is read until the next
/// known heading (each of its lines counts as left over). Inside a known section, the first line
/// that isn't one of its bullets (`**My notes**`, `My notes:`) is the person's own too, and ends
/// the section the same way.
pub fn read_entity(body: &str) -> Read {
    let body = normalise(body);
    let mut r = Read::default();
    let all: Vec<&str> = body.split('\n').collect();
    let mut start = 0;
    // the title: the first line, when it starts with "# "
    if let Some(t) = all.first().and_then(|first| first.strip_prefix("# ")) {
        r.title = Some(t.trim().to_string());
        start = 1;
    }
    /// Where a line is: the description, a known section, or text of the person's own.
    enum At {
        Description,
        Section(&'static str),
        Own,
    }
    let mut desc: Vec<String> = Vec::new();
    let mut at = At::Description;
    let mut i = start;
    while i < all.len() {
        let line = all[i];
        i += 1;
        if let Some(h) = ENTITY_HEADINGS.iter().find(|h| line.trim_end() == **h) {
            at = At::Section(h);
            continue;
        }
        // a heading of the person's own: `# …`, a rule line, or a line underlined with `===` or
        // `---` (the underline is part of it)
        let t = line.trim();
        let underlined = !t.is_empty() && !is_bullet(t) && !is_rule(line) && all.get(i).is_some_and(|next| is_underline(next));
        if is_heading(line) || is_rule(line) || underlined {
            at = At::Own;
            r.left_over += 1;
            if underlined {
                i += 1;
                r.left_over += 1;
            }
            continue;
        }
        let h = match at {
            At::Description => {
                desc.push(line.strip_prefix('\\').filter(|l| needs_escape(l)).unwrap_or(line).to_string());
                continue;
            }
            At::Own => {
                if !line.trim().is_empty() {
                    r.left_over += 1;
                }
                continue;
            }
            At::Section(h) => h,
        };
        if t.is_empty() || (t.len() >= 2 && t.starts_with('_') && t.ends_with('_')) {
            continue;
        }
        // a line that isn't one of the section's bullets is the person's own, and so is all that
        // follows it until the next known heading
        let Some(item) = t.strip_prefix("- ") else {
            at = At::Own;
            r.left_over += 1;
            continue;
        };
        match h {
            "## Fields" => r.fields.push(field_item(item)),
            "## Links" => match link_item(item) {
                Some(l) => r.links.push(l),
                None => r.odd_links += 1,
            },
            "## Also called" => r.words.push(word_item(item)),
            other => match r.views.iter_mut().find(|(k, _)| k == other) {
                Some((_, set)) => {
                    set.insert(item.trim().to_string());
                }
                None => r.views.push((other.to_string(), BTreeSet::from([item.trim().to_string()]))),
            },
        }
    }
    let d = normalise(&desc.join("\n"));
    r.description = if d == NO_DESCRIPTION { String::new() } else { d };
    r.views.sort();
    r
}

// ===========================================================================
// The notes folder: scanning, and choosing each note's file
// ===========================================================================

/// One generated note found in a notes folder.
#[derive(Debug, Clone)]
pub struct Found {
    /// Its path under the folder, with `/` between folders.
    pub rel: String,
    pub front: Front,
    /// Everything after the closing `---`.
    pub body: String,
    /// The whole file as read.
    pub text: String,
    /// The front-matter keys a person or a notes app added, as written: kept when export writes
    /// the note again.
    pub kept: String,
}

impl Found {
    /// Nobody edited it: its body still hashes to its `hash:`.
    pub fn unedited(&self) -> bool {
        !self.front.hash.is_empty() && body_hash(&self.body) == self.front.hash.trim()
    }
}

/// What a notes folder holds.
#[derive(Debug, Default)]
pub struct Scan {
    /// The generated notes, in path byte order.
    pub notes: Vec<Found>,
    /// The `.md` files that are the person's own (no `lorefile:`, too large, or unreadable).
    pub hand_written: usize,
    /// The lower-cased base name of every `.md` file, the person's own and symbolic links too.
    pub taken: HashSet<String>,
}

/// The base name of a `.md` path: `entities/Project.md` → `Project`.
fn base_of(rel: &str) -> String {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    file.strip_suffix(".md").or_else(|| file.strip_suffix(".MD")).unwrap_or(file).to_string()
}

fn is_md(name: &str) -> bool {
    name.len() > 3 && name[name.len() - 3..].eq_ignore_ascii_case(".md")
}

/// When `at` (a resolved folder) is a folder a markdown source of the space reads its notes from
/// (#70), or is inside one or holds one, the sentence that refuses an export there: the export
/// would write over the rows. The program's `export --markdown` and the library's
/// `Space::export_markdown` both ask it, so they refuse the same folders in the same words.
pub fn source_folder(ont: &Ontology, at: &Path) -> Option<String> {
    for s in ont.sources.values().filter(|s| crate::data::is_markdown(s)) {
        let Some(p) = s.path.as_deref().map(str::trim).filter(|p| !p.is_empty()) else { continue };
        let folder = resolved(&ont.rows_root().join(p));
        if at.starts_with(&folder) || folder.starts_with(at) {
            return Some(format!(
                "{} is where source `{}` reads its notes from: that folder is a source of this space, and an export there would write over its rows. Write the notes somewhere else",
                folder.display(),
                s.connection
            ));
        }
    }
    None
}

/// A path made absolute with every folder that exists resolved (symbolic links and all), so two
/// spellings of one folder compare equal.
pub fn resolved(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf()) };
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut at = abs.clone();
    loop {
        if let Ok(c) = at.canonicalize() {
            return tail.into_iter().rev().fold(c, |acc, part| acc.join(part));
        }
        match (at.file_name().map(|n| n.to_os_string()), at.parent().map(|x| x.to_path_buf())) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                at = parent;
            }
            _ => return abs,
        }
    }
}

/// Every `.md` file under `dir`, at any depth: folders whose name starts with `.` are skipped, and
/// a symbolic link is never followed (one named `.md` is counted, never read). Past [`MAX_NOTES`]
/// files it stops with `None`.
pub fn scan(dir: &Path) -> Option<Scan> {
    let mut s = Scan::default();
    let mut found: Vec<(String, PathBuf, bool)> = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((at, rel)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&at) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            let child = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
            if ft.is_dir() {
                if !name.starts_with('.') {
                    stack.push((e.path(), child));
                }
            } else if is_md(&name) {
                found.push((child, e.path(), ft.is_symlink()));
                if found.len() > MAX_NOTES {
                    return None;
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, path, link) in found {
        s.taken.insert(base_of(&rel).to_lowercase());
        if link {
            continue;
        }
        let small = std::fs::symlink_metadata(&path).map(|m| m.is_file() && m.len() <= MAX_NOTE_BYTES).unwrap_or(false);
        let parsed = if small { std::fs::read_to_string(&path).ok().and_then(|t| parse_note(&t).map(|(f, b, k)| (f, b, k, t))) } else { None };
        match parsed {
            Some((front, body, kept, text)) => s.notes.push(Found { rel, front, body, text, kept }),
            None => s.hand_written += 1,
        }
    }
    Some(s)
}

/// Where each note of an export goes and what links call it.
#[derive(Debug, Default)]
pub struct Layout {
    /// Each definition's file under the folder.
    pub paths: HashMap<Id, String>,
    pub names: Names,
    /// The generated note already there for a definition (its place in `Scan::notes`).
    pub existing: HashMap<Id, usize>,
    /// Further notes for a definition that has one: never written.
    pub seconds: Vec<(usize, Id)>,
    /// Generated notes of this space for no definition of this export.
    pub strays: Vec<usize>,
}

/// Choose each definition's file: a definition with a generated note keeps it wherever it is; a
/// new one goes in its kind's folder under a base name no other `.md` file has, compared without
/// case (`Order 2`, `gig 2 (word)`).
pub fn layout(space: &str, ids: &[Id], scan: &Scan) -> Layout {
    let mut l = Layout::default();
    let wanted: HashSet<&Id> = ids.iter().collect();
    for (i, f) in scan.notes.iter().enumerate() {
        if f.front.space != space {
            continue;
        }
        match f.front.id() {
            Some(id) if wanted.contains(&id) => match l.existing.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => l.seconds.push((i, e.key().clone())),
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert(i);
                }
            },
            _ => l.strays.push(i),
        }
    }
    let mut taken = scan.taken.clone();
    for id in ids {
        if let Some(&i) = l.existing.get(id) {
            let rel = scan.notes[i].rel.clone();
            l.names.0.insert(id.clone(), base_of(&rel));
            l.paths.insert(id.clone(), rel);
            continue;
        }
        let mut n = 1;
        let base = loop {
            let b = file_base(id, n);
            if !taken.contains(&b.to_lowercase()) {
                break b;
            }
            n += 1;
        };
        taken.insert(base.to_lowercase());
        let folder = id.kind.folder();
        let rel = if folder.is_empty() { format!("{}.md", base) } else { format!("{}/{}.md", folder, base) };
        l.names.0.insert(id.clone(), base);
        l.paths.insert(id.clone(), rel);
    }
    l
}

// ===========================================================================
// Export
// ===========================================================================

/// What an export did.
#[derive(Debug, Default)]
pub struct Exported {
    pub written: Vec<String>,
    pub unchanged: usize,
    pub kept: Vec<String>,
    pub not_in_export: Vec<String>,
    /// (path, why): a symbolic link on the way, a second note for one definition.
    pub skipped: Vec<(String, String)>,
}

/// A path under `out` whose file or any folder between is a symbolic link.
fn through_link(out: &Path, rel: &str) -> bool {
    let mut p = out.to_path_buf();
    rel.split('/').any(|part| {
        p.push(part);
        std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false)
    })
}

/// Write over a file by way of a new temporary one beside it (made with `create_new`, so a file or
/// a link already at that name is never written through).
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    replace_via(path, &path.with_file_name(format!(".{}.lorefile-{}-{}.tmp", name, std::process::id(), nanos)), text)
}

/// `replace` through the temporary file `tmp`, which must not exist yet.
fn replace_via(path: &Path, tmp: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let written = std::fs::OpenOptions::new().write(true).create_new(true).open(tmp).and_then(|mut f| f.write_all(text.as_bytes()));
    match written {
        // something already at that name is someone else's: never written through, never removed
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(e) => {
            let _ = std::fs::remove_file(tmp);
            Err(e)
        }
        Ok(()) => std::fs::rename(tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(tmp);
        }),
    }
}

/// Write a new file, never over one that appeared meanwhile.
fn create(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(text.as_bytes())
}

/// Write the view's notes under `out` (made already, or made here). A note is created where
/// nothing is, written over only when it is a generated note for the same definition that nobody
/// edited (or whose edits are in the space already), and otherwise kept; nothing is deleted.
pub fn export(view: &Ontology, out: &Path, scan: &Scan) -> Exported {
    let space = view.manifest.name.clone();
    let ids = ids(view);
    let lay = layout(&space, &ids, scan);
    let mut done = Exported::default();
    for id in &ids {
        let rel = &lay.paths[id];
        let note = render(view, id, &lay.names);
        let existing = lay.existing.get(id).map(|&i| &scan.notes[i]);
        // the keys a person or a notes app added (`tags:`, `aliases:` …) stay as they are
        let kept = existing.map(|f| f.kept.as_str()).unwrap_or("");
        let text = note.text(&space, kept);
        if through_link(out, rel) {
            done.skipped.push((rel.clone(), "a symbolic link".into()));
            continue;
        }
        let path = out.join(rel);
        match existing {
            Some(f) => {
                if f.text == text {
                    done.unchanged += 1;
                    continue;
                }
                // written again, the note must read back as the same note with the same keys of theirs
                if !parse_note(&text).is_some_and(|(front, _, k)| front.id().as_ref() == Some(id) && k == kept) {
                    done.skipped.push((rel.clone(), "its front matter can't be kept as it is written; left alone".into()));
                    continue;
                }
                let may = f.unedited() || normalise(&f.body) == note.body || same_as_space(view, f, &lay.names, &scan.notes);
                if !may {
                    done.kept.push(rel.clone());
                    continue;
                }
                match replace(&path, &text) {
                    Ok(()) => done.written.push(rel.clone()),
                    Err(e) => done.skipped.push((rel.clone(), e.to_string())),
                }
            }
            None => match create(&path, &text) {
                Ok(()) => done.written.push(rel.clone()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => done.skipped.push((rel.clone(), "a file appeared there; left alone".into())),
                Err(e) => done.skipped.push((rel.clone(), e.to_string())),
            },
        }
    }
    for (i, id) in &lay.seconds {
        done.skipped.push((scan.notes[*i].rel.clone(), format!("a second note for {}: left alone", id.words())));
    }
    done.not_in_export = lay.strays.iter().map(|&i| scan.notes[i].rel.clone()).collect();
    done
}

// ===========================================================================
// Import (Part 2): what a person edited, as ops
// ===========================================================================

/// At most this many changes in one import.
pub const MAX_CHANGES: usize = 100;
/// The longest description a note carries: an entity's, and a field's, a link's or a word's.
const MAX_ENTITY_TEXT: usize = 2_000;
const MAX_TEXT: usize = 500;
/// The ops import ever makes: each is an op `propose_patch` already has.
pub const IMPORT_OPS: [&str; 5] = ["set_type_description", "set_property_description", "set_relationship_description", "add_term", "add_relationship"];
/// The link cardinalities a new link may say.
const CARDINALITIES: [&str; 4] = ["many-to-one", "one-to-many", "one-to-one", "many-to-many"];

/// One change read from an entity note.
#[derive(Debug, Clone)]
pub struct Change {
    /// The note's path under the folder.
    pub file: String,
    /// What it is about, in the caller's own words: "the description of status".
    pub what: String,
    pub op: Json,
}

/// What one edited entity note says, against the note export would write now.
#[derive(Debug, Default)]
pub struct Diffed {
    pub changes: Vec<Change>,
    /// One sentence for each change that was found and not read, the file first.
    pub skipped: Vec<String>,
    /// Edits import never reads (a removed line, a new field, text of the person's own …).
    pub other: bool,
}

/// Where a link's `[[target]]` leads: a generated entity note of this space by its base name, else
/// an entity by its exact name, else the one entity that equals it without case.
pub struct Targets<'a> {
    view: &'a Ontology,
    notes: HashMap<String, String>,
}

impl<'a> Targets<'a> {
    pub fn new(view: &'a Ontology, all: &[Found]) -> Targets<'a> {
        let mut notes = HashMap::new();
        for f in all.iter().filter(|f| f.front.space == view.manifest.name && f.front.kind == "entity" && view.types.contains_key(&f.front.name)) {
            notes.entry(base_of(&f.rel).to_lowercase()).or_insert_with(|| f.front.name.clone());
        }
        Targets { view, notes }
    }

    pub fn resolve(&self, target: &str) -> Option<String> {
        let t = target.trim();
        if t.is_empty() {
            return None;
        }
        if let Some(n) = self.notes.get(&t.to_lowercase()) {
            return Some(n.clone());
        }
        entity_named(self.view, t).cloned()
    }

    /// Two targets lead to the same place (or, unresolved, say the same text).
    fn same(&self, a: Option<&str>, b: Option<&str>) -> bool {
        let at = |x: Option<&str>| x.map(|x| self.resolve(x).unwrap_or_else(|| x.trim().to_lowercase()));
        at(a) == at(b)
    }
}

/// The three-way rule: `N` the note's text, `S` the space's now, `B` the hash `base:` holds.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// The note and the space say the same, or only the space changed: nothing to do.
    Nothing,
    /// The person changed it and the space did not.
    Propose,
    /// Both changed, or the note's `base:` line is gone.
    Both,
}

fn three_way(n: &str, s: &str, b: Option<&str>) -> Way {
    if n == s {
        return Way::Nothing;
    }
    match b {
        None => Way::Both,
        Some(b) if text_hash(n) == b => Way::Nothing,
        Some(b) if text_hash(s) == b => Way::Propose,
        Some(_) => Way::Both,
    }
}

/// The secret check the rest of Lorefile uses for a person's words (`run::looks_secret`: the whole
/// text, each word without the quotes and brackets around it, a secret's name with its value), and
/// each run of token characters, so punctuation stuck to a token (`key:sk_live_…`, `(ghp_…)`) never
/// hides it.
fn looks_secret(text: &str) -> bool {
    crate::run::looks_secret(text) || text.split(|c: char| !(c.is_ascii_alphanumeric() || "_-+=./".contains(c))).any(|piece| crate::sheets::secret_value(piece.trim_matches(['.', '/'])).is_some())
}

/// What is wrong with a text a note carries, in words after "<what>", or `None`.
fn text_problem(text: &str, max: usize, newlines: bool) -> Option<String> {
    let n = text.chars().count();
    if n > max {
        return Some(format!("is {} characters; a note carries at most {}", crate::ontology::grouped(n), crate::ontology::grouped(max)));
    }
    let odd = |c: char| (c.is_control() && !(newlines && c == '\n')) || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    if text.chars().any(odd) {
        return Some("has characters a description cannot hold".into());
    }
    if looks_secret(text) {
        return Some("looks like it holds a secret, which Lorefile never keeps".into());
    }
    None
}

/// Compare one edited entity note (`note`) with the note export would write now (`cur`), by the
/// five edits import reads: the entity's, a field's or a link's description, a new word, a new link.
pub fn diff_entity(file: &str, entity: &str, front: &Front, note: &Read, cur: &Read, view: &Ontology, targets: &Targets) -> Diffed {
    let mut d = Diffed::default();
    let both = |what: &str| format!("{}: {} changed in the note and in the space since the note was written; not read. Run export again, then make the edit again", file, what);
    let t = view.types.get(entity);
    let removed = |what: &str| format!("{}: {} was not read: import never removes a description. Change it on the page or in its YAML", file, what);
    // an edit that keeps a `(private)` the note shows for a private name would write the
    // placeholder over that name: not read
    let private = |what: &str| format!("{}: {} {}; the edit was not read. Export with --include-private to edit it, or change it on the page", file, what, KEEPS_PRIVATE);
    let written_field = |f: &str| t.and_then(|t| t.properties.get(f)).map(|p| p.normalize().description).unwrap_or_default();
    let written_link = |l: &str| view.relationships.iter().find(|r| r.from == entity && r.name == l).map(|r| r.description.clone()).unwrap_or_default();
    let written = written_entity(view, entity);
    // 1: the entity's description
    let base = front.base_hash("description");
    match three_way(&note.description, compared(&cur.description, written.as_ref().map(|w| w.description.as_str()), base.as_deref()), base.as_deref()) {
        Way::Nothing => {}
        Way::Both => d.skipped.push(both("the description")),
        Way::Propose if note.description.is_empty() => d.skipped.push(removed("the description")),
        Way::Propose if keeps_private(view, &t.map(|t| t.description.clone()).unwrap_or_default(), &note.description) => d.skipped.push(private("the description")),
        Way::Propose => match text_problem(&note.description, MAX_ENTITY_TEXT, true) {
            Some(p) => d.skipped.push(format!("{}: the description {}", file, p)),
            None => d.changes.push(Change { file: file.into(), what: "the description".into(), op: json!({ "op": "set_type_description", "type": entity, "text": note.description }) }),
        },
    }
    // 2: a field's description, for a field the note and the space both have
    for cf in &cur.fields {
        let Some(nf) = note.fields.iter().find(|f| f.name == cf.name) else {
            d.other = true;
            continue;
        };
        if nf.types != cf.types {
            d.other = true;
        }
        let what = format!("the description of {}", cf.name);
        let base = front.base_hash(&format!("field {}", cf.name));
        let was = written.as_ref().and_then(|w| w.fields.iter().find(|f| f.name == cf.name)).map(|f| f.description.as_str());
        match three_way(&nf.description, compared(&cf.description, was, base.as_deref()), base.as_deref()) {
            Way::Nothing => {}
            Way::Both => d.skipped.push(both(&what)),
            Way::Propose if nf.description.is_empty() => d.skipped.push(removed(&what)),
            Way::Propose if keeps_private(view, &written_field(&cf.name), &nf.description) => d.skipped.push(private(&what)),
            Way::Propose => {
                if let Some(from) = t.and_then(|t| came_from(view, t, &cf.name)) {
                    let from = from.strip_prefix("set ").map(|s| format!("the field set {}", s)).unwrap_or(from);
                    d.skipped.push(format!("{}: {} comes from {}; edit it there", file, cf.name, from));
                } else if let Some(p) = text_problem(&nf.description, MAX_TEXT, false) {
                    d.skipped.push(format!("{}: {} {}", file, what, p));
                } else {
                    d.changes.push(Change { file: file.into(), what, op: json!({ "op": "set_property_description", "type": entity, "property": cf.name, "text": nf.description }) });
                }
            }
        }
    }
    if note.fields.iter().any(|f| !cur.fields.iter().any(|c| c.name == f.name)) {
        d.other = true;
    }
    // 3: a link's description, for a link the note and the space both have
    for cl in &cur.links {
        let Some(nl) = note.links.iter().find(|l| l.name == cl.name) else {
            d.other = true;
            continue;
        };
        if nl.types != cl.types || !targets.same(nl.target.as_deref(), cl.target.as_deref()) {
            d.other = true;
        }
        let what = format!("the description of the link {}", cl.name);
        let base = front.base_hash(&format!("link {}", cl.name));
        let was = written.as_ref().and_then(|w| w.links.iter().find(|l| l.name == cl.name)).map(|l| l.description.as_str());
        match three_way(&nl.description, compared(&cl.description, was, base.as_deref()), base.as_deref()) {
            Way::Nothing => {}
            Way::Both => d.skipped.push(both(&what)),
            Way::Propose if nl.description.is_empty() => d.skipped.push(removed(&what)),
            Way::Propose if keeps_private(view, &written_link(&cl.name), &nl.description) => d.skipped.push(private(&what)),
            Way::Propose => match text_problem(&nl.description, MAX_TEXT, false) {
                Some(p) => d.skipped.push(format!("{}: {} {}", file, what, p)),
                None => d.changes.push(Change { file: file.into(), what, op: json!({ "op": "set_relationship_description", "type": entity, "relationship": cl.name, "text": nl.description }) }),
            },
        }
    }
    // 5: a new link, under "Links", whose name the entity has no link for
    let has_link = |n: &str| cur.links.iter().any(|l| l.name == n) || view.relationships.iter().any(|r| r.from == entity && r.name == n);
    let mut named: HashSet<String> = HashSet::new();
    for nl in note.links.iter().filter(|l| !has_link(&l.name) && !has_link(&snake(&l.name))) {
        if !named.insert(snake(&nl.name)) {
            d.other = true;
            continue;
        }
        let what = format!("the new link {}", nl.name);
        let target = nl.target.clone().unwrap_or_default();
        let Some(to) = targets.resolve(&target) else {
            d.skipped.push(format!("{}: {} points at [[{}]], which is no entity in this view of the space", file, what, target));
            continue;
        };
        if !nl.types.is_empty() && !CARDINALITIES.contains(&nl.types.as_str()) {
            d.skipped.push(format!("{}: {} says ({}); a link is many-to-one, one-to-many, one-to-one or many-to-many", file, what, nl.types));
            continue;
        }
        if let Some(p) = text_problem(&nl.description, MAX_TEXT, false).or_else(|| text_problem(&nl.name, MAX_TEXT, false)) {
            d.skipped.push(format!("{}: {} {}", file, what, p));
            continue;
        }
        let mut op = json!({ "op": "add_relationship", "type": entity, "name": nl.name, "to": to });
        if !nl.types.is_empty() {
            op["cardinality"] = json!(nl.types);
        }
        if !nl.description.is_empty() {
            op["description"] = json!(nl.description);
        }
        d.changes.push(Change { file: file.into(), what, op });
    }
    if note.odd_links > 0 {
        d.other = true;
    }
    // 4: a new word under "Also called"
    let has_word = |w: &str| cur.words.iter().any(|c| c.name.eq_ignore_ascii_case(w)) || view.glossary.iter().any(|g| g.term.eq_ignore_ascii_case(w) && entity_named(view, &g.means).is_some_and(|e| e == entity));
    if cur.words.iter().any(|c| !note.words.iter().any(|w| w.name.eq_ignore_ascii_case(&c.name))) {
        d.other = true;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for w in note.words.iter().filter(|w| !w.name.is_empty() && !has_word(&w.name)) {
        if !seen.insert(w.name.to_lowercase()) {
            continue;
        }
        let what = format!("the new word {}", w.name);
        if let Some(p) = text_problem(&w.name, MAX_TEXT, false).or_else(|| text_problem(&w.description, MAX_TEXT, false)) {
            d.skipped.push(format!("{}: {} {}", file, what, p));
            continue;
        }
        let mut op = json!({ "op": "add_term", "term": w.name, "means": entity });
        if !w.description.is_empty() {
            op["description"] = json!(w.description);
        }
        d.changes.push(Change { file: file.into(), what, op });
    }
    // everything else the person did: never read
    if note.title != cur.title || note.views != cur.views || note.left_over > 0 {
        d.other = true;
    }
    d
}

/// The sentence for a note whose edits import does not read beyond the five.
pub fn other_edits(file: &str) -> String {
    format!("{}: other edits in this note were not read (import reads descriptions, new words and new links)", file)
}

/// What import made of a notes folder, before anything is planned.
#[derive(Debug, Default)]
pub struct Reading {
    /// Generated notes looked at.
    pub read: usize,
    /// Of those, the ones nobody edited.
    pub unchanged: usize,
    pub hand_written: usize,
    pub changes: Vec<Change>,
    /// (file, sentence after the file) for every note or change not read.
    pub not_read: Vec<(String, String)>,
}

/// Read every generated note under a notes folder against the view: what each edited entity note
/// asks for, and a sentence for every note and change that is not read. The view is what export
/// would write: without `--include-private`, a private definition is not in it, so its note reads
/// exactly as a note for a name nobody defined.
pub fn read_notes(ont: &Ontology, view: &Ontology, scan: &Scan) -> Reading {
    let space = view.manifest.name.clone();
    let ids = ids(view);
    let known: HashSet<&Id> = ids.iter().collect();
    let lay = layout(&space, &ids, scan);
    let targets = Targets::new(view, &scan.notes);
    let mut r = Reading { read: scan.notes.len(), hand_written: scan.hand_written, ..Reading::default() };
    let mut seen: HashSet<Id> = HashSet::new();
    let say = |r: &mut Reading, f: &Found, why: String| r.not_read.push((f.rel.clone(), why));
    for f in &scan.notes {
        if f.unedited() {
            r.unchanged += 1;
        }
        if f.front.space != space {
            say(&mut r, f, format!("written from the space {}, not this one", f.front.space));
            continue;
        }
        let Some(id) = f.front.id() else {
            say(&mut r, f, "not a kind of note this Lorefile reads".into());
            continue;
        };
        if !known.contains(&id) {
            say(&mut r, f, format!("no {} named {} in this view of the space. Notes never add one", id.kind.word(), id.name));
            continue;
        }
        if !seen.insert(id.clone()) {
            say(&mut r, f, format!("a second note for {} {}; the first one was read", id.kind.word(), id.name));
            continue;
        }
        if f.unedited() {
            continue;
        }
        if id.kind != Kind::Entity {
            say(&mut r, f, format!("{} notes are read-only in this release; its edits were not read", id.kind.word()));
            continue;
        }
        if ont.types.get(&id.name).is_some_and(|t| crate::private::under_private(&t.file)) {
            say(&mut r, f, format!("{} is kept under private/, which never enters a proposal. Edit it on the page or in its YAML", id.name));
            continue;
        }
        let cur = read_entity(&render(view, &id, &lay.names).body);
        let note = read_entity(&f.body);
        let d = diff_entity(&f.rel, &id.name, &f.front, &note, &cur, view, &targets);
        r.changes.extend(d.changes);
        for s in d.skipped {
            let why = s.strip_prefix(&format!("{}: ", f.rel)).unwrap_or(&s).to_string();
            say(&mut r, f, why);
        }
        if d.other {
            let s = other_edits(&f.rel);
            say(&mut r, f, s.strip_prefix(&format!("{}: ", f.rel)).unwrap_or(&s).to_string());
        }
    }
    r
}

/// The changes planned one at a time over each other: the files the proposal holds, the sentence
/// for each change that planned, and a sentence for each that did not.
#[derive(Debug, Default)]
pub struct Planned {
    pub files: Vec<(String, String)>,
    /// (op name, its sentence: "described Project").
    pub done: Vec<(String, String)>,
    pub not_read: Vec<(String, String)>,
}

/// Plan each change on top of the ones before. Without `include_private` an op that names a private
/// definition is skipped with the same sentence a name nobody defined would get, and a planning
/// error has every private name taken out. A change that would write under `private/` is skipped.
pub fn plan_changes(ont: &Ontology, changes: &[Change], include_private: bool) -> Planned {
    let set = crate::private::PrivateSet::of(ont);
    let scrub = crate::private::Scrub::new(ont, &set);
    let mut p = Planned::default();
    for c in changes {
        let hidden = !include_private && {
            let link_hidden = c.op["op"] == "add_relationship" && {
                let (from, name) = (c.op["type"].as_str().unwrap_or(""), snake(c.op["name"].as_str().unwrap_or("")));
                ont.relationships.iter().any(|r| r.from == from && r.name == name && set.is_private(crate::private::Kind::Link, &r.qualified()))
            };
            link_hidden || crate::private::touched_by_op(ont, &set, &c.op).is_some()
        };
        // a second lock: a note only ever makes the five ops
        let why = if !IMPORT_OPS.contains(&c.op["op"].as_str().unwrap_or("")) {
            Some("it is not an edit a note can make".to_string())
        } else if hidden {
            Some("it names something this view of the space does not have".to_string())
        } else {
            match crate::patch::plan_many_over(ont, &p.files, std::slice::from_ref(&c.op)) {
                Ok(plan) if plan.op_files.iter().any(|f| crate::private::under_private(f)) => Some("it would be written under private/, which never enters a proposal. Edit it on the page or in its YAML".to_string()),
                Ok(plan) => {
                    p.done.push((c.op["op"].as_str().unwrap_or("").to_string(), plan.summaries.last().cloned().unwrap_or_default()));
                    p.files = plan.files;
                    None
                }
                Err(e) => {
                    let e = cut_op_prefix(&e);
                    Some(if include_private { e } else { scrub.generated(&e) })
                }
            }
        };
        if let Some(why) = why {
            p.not_read.push((c.file.clone(), format!("{} was not read: {}", c.what, why)));
        }
    }
    p
}

/// A planning error without its `op 1 (add_term): ` or `op 1: ` start.
fn cut_op_prefix(e: &str) -> String {
    let Some(rest) = e.strip_prefix("op ") else { return e.to_string() };
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return e.to_string();
    }
    let rest = &rest[digits..];
    if let Some(r) = rest.strip_prefix(": ") {
        return r.to_string();
    }
    if let Some(r) = rest.strip_prefix(" (") {
        if let Some(i) = r.find("): ") {
            return r[i + 3..].to_string();
        }
    }
    e.to_string()
}

/// A note a person edited whose edits are all in the space already (no change by the five edits,
/// no change skipped, no other edit): export may write it again.
pub fn same_as_space(view: &Ontology, found: &Found, names: &Names, all: &[Found]) -> bool {
    let Some(id) = found.front.id().filter(|i| i.kind == Kind::Entity) else { return false };
    if !view.types.contains_key(&id.name) {
        return false;
    }
    let cur = read_entity(&render(view, &id, names).body);
    let note = read_entity(&found.body);
    let d = diff_entity(&found.rel, &id.name, &found.front, &note, &cur, view, &Targets::new(view, all));
    d.changes.is_empty() && d.skipped.is_empty() && !d.other
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn space(dir: &Path) -> Ontology {
        Ontology::from_raw(crate::loader::load(dir).unwrap())
    }

    fn scratch(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-md-unit-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A small space with the names a test asks for: entities, and words meaning the first.
    fn write_space(dir: &Path, entities: &[&str], words: &[(&str, Option<&str>)]) {
        fs::create_dir_all(dir.join("types")).unwrap();
        fs::write(dir.join("ontology.yaml"), "name: notes-test\nversion: 0.1.0\nformat: 5\ndescription: A test space.\nareas:\n  - name: Sales\n    description: Selling.\n").unwrap();
        for (i, e) in entities.iter().enumerate() {
            fs::write(dir.join(format!("types/e{}.yaml", i)), format!("entity: {}\ndescription: The {}.\nproperties:\n  id_{}: {{ type: string, key: true }}\n", e, e, i)).unwrap();
        }
        if !words.is_empty() {
            let mut g = String::from("terms:\n");
            for (t, scope) in words {
                g.push_str(&format!("  - term: {}\n    means: {}\n", t, entities[0]));
                if let Some(s) = scope {
                    g.push_str(&format!("    in: {}\n", s));
                }
            }
            fs::write(dir.join("glossary.yaml"), g).unwrap();
        }
    }

    #[test]
    fn a_file_name_is_cleaned_and_carries_its_kind() {
        assert_eq!(clean("A/B:C?"), "A-B-C-");
        assert_eq!(clean("CON"), "unnamed");
        assert_eq!(clean("lpt9"), "unnamed");
        assert_eq!(clean(" .. "), "unnamed");
        assert_eq!(clean(" .hidden name. "), "hidden name");
        assert_eq!(clean("tab\there"), "tab-here");
        assert_eq!(clean(&"x".repeat(100)).chars().count(), 80);
        assert_eq!(file_base(&Id::new(Kind::Action, "close_project"), 1), "close_project (action)");
        assert_eq!(file_base(&Id { kind: Kind::Word, name: "gig".into(), scope: Some("Sales".into()) }, 1), "gig (word, Sales)");
        assert_eq!(file_base(&Id::new(Kind::Word, "gig"), 2), "gig 2 (word)");
        assert_eq!(file_base(&Id::new(Kind::Site, "client_portal"), 1), "client_portal (site)");
        assert_eq!(file_base(&Id::new(Kind::Index, "sam-consulting"), 1), "sam-consulting (lorefile)");
        assert_eq!(file_base(&Id::new(Kind::Entity, "Order"), 2), "Order 2");
    }

    #[test]
    fn names_that_clash_without_case_get_a_number() {
        let d = scratch("clash");
        write_space(&d, &["Order", "ORDER"], &[("order", None)]);
        let ont = space(&d);
        let ids = ids(&ont);
        let lay = layout(&ont.manifest.name, &ids, &Scan::default());
        // byte order decides: "ORDER" sorts before "Order"
        assert_eq!(lay.paths[&Id::new(Kind::Entity, "ORDER")], "entities/ORDER.md");
        assert_eq!(lay.paths[&Id::new(Kind::Entity, "Order")], "entities/Order 2.md");
        assert_eq!(lay.paths[&Id::new(Kind::Word, "order")], "words/order (word).md");
        let lower: HashSet<String> = lay.names.0.values().map(|n| n.to_lowercase()).collect();
        assert_eq!(lower.len(), lay.names.0.len(), "no two base names equal without case");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_hand_written_file_takes_its_name() {
        let d = scratch("taken");
        write_space(&d, &["Project", "Client"], &[]);
        fs::write(d.join("types/e1.yaml"), "entity: Client\ndescription: Pays.\nproperties:\n  client_id: { type: string, key: true }\nrelationships:\n  for_project: { to: Project, cardinality: many-to-one }\n").unwrap();
        let ont = space(&d);
        let out = scratch("taken-out");
        fs::write(out.join("project.md"), "My own notes about projects.\n").unwrap();
        let s = scan(&out).expect("under the limit");
        assert_eq!(s.hand_written, 1);
        let ids = ids(&ont);
        let lay = layout(&ont.manifest.name, &ids, &s);
        assert_eq!(lay.paths[&Id::new(Kind::Entity, "Project")], "entities/Project 2.md");
        let client = render(&ont, &Id::new(Kind::Entity, "Client"), &lay.names);
        assert!(client.body.contains("→ [[Project 2|Project]]"), "{}", client.body);
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&out);
    }

    #[test]
    fn links_use_the_note_s_base_name() {
        let d = scratch("links");
        write_space(&d, &["Project", "Client"], &[("gig", None)]);
        fs::write(d.join("types/e0.yaml"), "entity: Project\ndescription: Work.\nextends: Ghostly\nproperties:\n  id_0: { type: string, key: true }\nrelationships:\n  for_client: { to: Client, cardinality: many-to-one }\n").unwrap();
        let ont = space(&d);
        let ids = ids(&ont);
        let lay = layout(&ont.manifest.name, &ids, &Scan::default());
        let p = render(&ont, &Id::new(Kind::Entity, "Project"), &lay.names);
        assert!(p.body.contains("- **for_client** → [[Client]] (many-to-one)"), "{}", p.body);
        assert!(p.body.contains("- [[gig (word)|gig]]"), "{}", p.body);
        // something with no note here is plain text
        assert!(p.body.contains("## Kind of\n\n- Ghostly"), "{}", p.body);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn front_matter_quotes_what_yaml_would_misread() {
        assert_eq!(yaml_value("Project"), "Project");
        assert_eq!(yaml_value("true"), "\"true\"");
        assert_eq!(yaml_value("No"), "\"No\"");
        assert_eq!(yaml_value("a: b"), "\"a: b\"");
        assert_eq!(yaml_value("3f9a1c0b7d2e"), "\"3f9a1c0b7d2e\"");
        assert_eq!(yaml_value("say \"hi\" \\ there"), "\"say \\\"hi\\\" \\\\ there\"");
        // and each reads back as the same text
        for v in ["Project", "true", "No", "a: b", "3f9a1c0b7d2e", "say \"hi\" \\ there", "~", "Delivery / Billing", "#tag"] {
            let back: Yaml = serde_yaml::from_str(&format!("k: {}", yaml_value(v))).unwrap();
            assert_eq!(back.get("k").and_then(|x| x.as_str()), Some(v), "{}", v);
        }
    }

    #[test]
    fn a_name_with_line_breaks_is_escaped_and_reads_back() {
        for v in ["split\n---\nlorefile: entity", "tab\there", "cr\rhere", "bell\u{7}", "line\u{2028}sep", "bom\u{feff}"] {
            let q = yaml_value(v);
            assert!(!q.contains(['\n', '\r', '\t', '\u{7}', '\u{2028}', '\u{feff}']), "{:?}", q);
            let back: Yaml = serde_yaml::from_str(&format!("k: {}", q)).unwrap();
            assert_eq!(back.get("k").and_then(|x| x.as_str()), Some(v), "{:?}", q);
        }
        let note = Note { id: Id::new(Kind::Word, "split\n---\nlorefile: entity"), area: None, private: false, body: "# split".into(), base: vec![] };
        let (front, body, kept) = parse_note(&note.text("s", "")).expect("reads back as a note");
        assert_eq!((front.name.as_str(), body.trim(), kept.as_str()), ("split\n---\nlorefile: entity", "# split", ""));
    }

    #[test]
    fn a_heading_is_one_to_six_hashes_and_a_space() {
        for h in ["# Title", "## My notes", "###### Six", "   ## Indented three", "##", "## "] {
            assert!(is_heading(h), "{:?}", h);
        }
        for not in ["#tag", "####### Seven", "    ## Four spaces", "\\## Fields", "text # here", "- ## item"] {
            assert!(!is_heading(not), "{:?}", not);
        }
    }

    #[test]
    fn keys_of_the_persons_own_are_kept_as_written() {
        let yaml = "# a comment first\nlorefile:\n  kind: entity\n  base:\n  - description 1\ntags:\n- a\n- b\n\"quoted key\": x\nlorefile_note: theirs\n";
        assert_eq!(foreign_keys(yaml), "# a comment first\ntags:\n- a\n- b\n\"quoted key\": x\nlorefile_note: theirs\n");
        assert_eq!(foreign_keys("lorefile: { kind: entity }\n"), "");
    }

    #[cfg(unix)]
    #[test]
    fn writing_a_note_again_never_goes_through_a_file_at_the_temporary_name() {
        let d = scratch("tmp");
        let (note, outside, tmp) = (d.join("Project.md"), d.join("outside.txt"), d.join(".Project.md.tmp"));
        fs::write(&note, "old\n").unwrap();
        fs::write(&outside, "keep me\n").unwrap();
        std::os::unix::fs::symlink(&outside, &tmp).unwrap();
        assert!(replace_via(&note, &tmp, "new\n").is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep me\n");
        assert_eq!(fs::read_to_string(&note).unwrap(), "old\n");
        assert!(fs::symlink_metadata(&tmp).unwrap().file_type().is_symlink(), "someone else's file is left alone");
        // and with nothing there, it writes
        fs::remove_file(&tmp).unwrap();
        replace_via(&note, &tmp, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&note).unwrap(), "new\n");
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_hash_ignores_line_endings_and_the_last_newline() {
        let a = "# Project\n\nA piece of work.\n";
        let b = "\u{feff}# Project  \r\n\r\nA piece of work.\r\n\r\n";
        assert_eq!(body_hash(a), body_hash(b));
        assert_eq!(body_hash(a).len(), 12);
        assert_ne!(body_hash(a), body_hash("# Project\n\nA piece of work!\n"));
    }

    #[test]
    fn an_entity_note_reads_back_as_it_was_rendered() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut checked = 0;
        for top in ["examples", "packs"] {
            for e in fs::read_dir(root.join(top)).unwrap() {
                let dir = e.unwrap().path();
                if !dir.join("ontology.yaml").is_file() {
                    continue;
                }
                let ont = space(&dir);
                let ids = ids(&ont);
                let lay = layout(&ont.manifest.name, &ids, &Scan::default());
                for t in ont.types.values() {
                    let note = render(&ont, &Id::new(Kind::Entity, &t.name), &lay.names);
                    let r = read_entity(&note.body);
                    let at = format!("{}: {}", dir.display(), t.name);
                    assert_eq!(r.title.as_deref(), Some(t.name.as_str()), "{}", at);
                    assert_eq!(r.description, normalise(t.description.trim()), "{}", at);
                    let fields: Vec<(String, String)> = t.properties.iter().map(|(f, s)| (f.clone(), one_line(&s.normalize().description))).collect();
                    assert_eq!(r.fields.iter().map(|f| (f.name.clone(), f.description.clone())).collect::<Vec<_>>(), fields, "{}", at);
                    let links: Vec<(String, String, String)> = ont.relationships.iter().filter(|x| x.from == t.name).map(|x| (x.name.clone(), x.cardinality.trim().to_string(), one_line(&x.description))).collect();
                    assert_eq!(r.links.iter().map(|l| (l.name.clone(), l.types.clone(), l.description.clone())).collect::<Vec<_>>(), links, "{}", at);
                    let mut words: Vec<String> = ont.glossary.iter().filter(|g| entity_named(&ont, &g.means).is_some_and(|e| *e == t.name)).map(|g| g.term.clone()).collect();
                    words.sort();
                    let mut read_words: Vec<String> = r.words.iter().map(|w| w.name.clone()).collect();
                    read_words.sort();
                    assert_eq!(read_words, words, "{}", at);
                    assert_eq!(r.left_over, 0, "{}", at);
                    assert_eq!(r.odd_links, 0, "{}", at);
                    checked += 1;
                }
            }
        }
        assert!(checked > 50, "only {} entities", checked);
    }

    #[test]
    fn odd_text_reads_back_as_it_was_written() {
        let d = scratch("odd");
        write_space(&d, &["Project"], &[]);
        fs::write(
            d.join("types/e0.yaml"),
            "entity: Project\ndescription: |-\n  First line.\n  ## Fields\n  # not a title\n  _No description yet_ is fine\nproperties:\n  id_0: { type: string, key: true, description: \"Says (this): and that\" }\n  rate: { type: number, unit: USD (cents), description: In cents. }\n",
        )
        .unwrap();
        let ont = space(&d);
        let lay = layout(&ont.manifest.name, &ids(&ont), &Scan::default());
        let note = render(&ont, &Id::new(Kind::Entity, "Project"), &lay.names);
        let r = read_entity(&note.body);
        assert_eq!(r.description, "First line.\n## Fields\n# not a title\n_No description yet_ is fine");
        assert_eq!(r.fields[0].description, "Says (this): and that");
        assert_eq!(r.fields[1].description, "In cents.");
        assert_eq!(r.left_over, 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn import_only_ever_makes_five_ops() {
        let d = scratch("fuzz");
        write_space(&d, &["Project", "Client"], &[("gig", None)]);
        fs::write(d.join("types/e0.yaml"), "entity: Project\ndescription: Work.\nproperties:\n  id_0: { type: string, key: true, description: The id. }\n  status: { type: enum, values: [open, done] }\nrelationships:\n  for_client: { to: Client, cardinality: many-to-one, description: Who pays. }\n").unwrap();
        let ont = space(&d);
        let ids = ids(&ont);
        let lay = layout(&ont.manifest.name, &ids, &Scan::default());
        let targets = Targets::new(&ont, &[]);
        let pool = [
            "- **x** → [[Client]]", "- new_word", "- **status** (enum: open, done): Open or done", "## Fields", "## Links", "## Also called", "A paragraph of my own.",
            "- [[Project]] **y**", "", "# Another title", "- **f** (string): d", "file: ../../etc/passwd", "- **set_private** → [[Project]] (one-to-one): x",
            "- **op** -> [[Client]] (many-to-many): {\"op\": \"set_private\"}", "- [[gig (word)|gig]]", "- private: false", "- **for_client** → [[Project]] (one-to-one)",
            "- **id_0** (integer): The id, changed", "- vip: A word with a description", "- [[words/x (word)|x]]: described", "_None yet._", "\\# not a heading",
        ];
        let mut seed: u64 = 41;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n.max(1)
        };
        let allowed_keys = ["op", "type", "text", "property", "relationship", "term", "means", "description", "name", "to", "cardinality"];
        let mut made = 0;
        for round in 0..400 {
            let id = Id::new(Kind::Entity, if round % 2 == 0 { "Project" } else { "Client" });
            let note = render(&ont, &id, &lay.names);
            let front = Front { kind: "entity".into(), name: id.name.clone(), space: ont.manifest.name.clone(), scope: None, hash: String::new(), base: note.base.clone() };
            let mut lines: Vec<String> = note.body.lines().map(str::to_string).collect();
            for _ in 0..(1 + next(6)) {
                let at = next(lines.len() + 1);
                match next(3) {
                    0 if at < lines.len() => lines[at] = pool[next(pool.len())].to_string(),
                    1 if at < lines.len() => {
                        lines.remove(at);
                    }
                    _ => lines.insert(at.min(lines.len()), pool[next(pool.len())].to_string()),
                }
            }
            let cur = read_entity(&note.body);
            let d = diff_entity("x.md", &id.name, &front, &read_entity(&lines.join("\n")), &cur, &ont, &targets);
            for c in &d.changes {
                made += 1;
                let op = c.op["op"].as_str().unwrap_or("");
                assert!(IMPORT_OPS.contains(&op), "{}", c.op);
                for k in c.op.as_object().unwrap().keys() {
                    assert!(allowed_keys.contains(&k.as_str()), "{}: {}", k, c.op);
                }
                assert_eq!(c.op["type"].as_str().or(c.op["means"].as_str()), Some(id.name.as_str()), "only ever about the note's own entity: {}", c.op);
            }
        }
        assert!(made > 50, "the fuzz made only {} changes", made);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_private_parent_is_never_named_in_a_public_note() {
        let d = scratch("parent");
        write_space(&d, &["Base", "Kid"], &[]);
        fs::write(d.join("types/e0.yaml"), "entity: Base\ndescription: Hidden.\nprivate: true\nproperties:\n  id_0: { type: string, key: true }\n  shared_note: { type: string, description: A note. }\n").unwrap();
        fs::write(d.join("types/e1.yaml"), "entity: Kid\ndescription: Shown.\nextends: Base\nproperties:\n  own: { type: string, description: Its own. }\n").unwrap();
        let ont = space(&d);
        let (view, _) = crate::private::for_export(&ont, false).expect("a private entity");
        let lay = layout(&view.manifest.name, &ids(&view), &Scan::default());
        let kid = render(&view, &Id::new(Kind::Entity, "Kid"), &lay.names);
        assert!(!kid.body.contains("Base"), "{}", kid.body);
        // a field it inherits from the private parent is private with it: not shown at all
        assert!(!kid.body.contains("shared_note"), "{}", kid.body);
        assert!(kid.body.contains("- **own** (string): Its own."), "{}", kid.body);
        // and if a view ever shows one, its parent is still not named
        let mut t = view.types["Kid"].clone();
        t.inherited.insert("own".into(), "Base".into());
        assert_eq!(came_from(&view, &t, "own").as_deref(), Some("a parent"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn front_matter_with_aliases_is_read_or_refused_quickly() {
        let mut fm = String::from("---\nlorefile: entity\nname: Project\na: &a [x, x, x, x, x, x, x, x, x]\n");
        for (i, c) in "bcdefghi".chars().enumerate() {
            let prev = "abcdefghi".chars().nth(i).unwrap();
            fm.push_str(&format!("{}: &{} [*{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}]\n", c, c, p = prev));
        }
        fm.push_str("---\n\n# Project\n");
        let started = std::time::Instant::now();
        let _ = parse_note(&fm);
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
    }

    #[test]
    fn the_index_groups_entities_by_area_however_the_space_says_it() {
        // the starter lists its entities under the area in ontology.yaml, not with `area:`
        let ont = space(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"));
        let lay = layout(&ont.manifest.name, &ids(&ont), &Scan::default());
        let index = render(&ont, &Id::new(Kind::Index, "starter"), &lay.names);
        assert!(index.body.contains("## Customers\n\n- [[Account]]\n- [[Customer]]"), "{}", index.body);
        assert!(!index.body.contains("## No area"), "{}", index.body);
        let customer = render(&ont, &Id::new(Kind::Entity, "Customer"), &lay.names);
        assert!(customer.text("starter", "").contains("\n  area: Customers\n"));
    }

    #[test]
    fn a_website_note_never_shows_a_login() {
        let d = scratch("site");
        write_space(&d, &["Timesheet"], &[]);
        fs::create_dir_all(d.join("sources")).unwrap();
        fs::write(
            d.join("sources/portal.yaml"),
            "connection: client_portal\nkind: website\ndescription: The portal where clients approve timesheets.\nurl: https://portal.example.com\naccount: sam@acme.example\npages:\n  timesheets: /clients/*/timesheets\n  login: /login?token=abc123secretvalue\nnotes:\n  - Approvals close on Fridays.\n",
        )
        .unwrap();
        let ont = space(&d);
        let lay = layout(&ont.manifest.name, &ids(&ont), &Scan::default());
        let note = render(&ont, &Id::new(Kind::Site, "client_portal"), &lay.names);
        assert!(!note.body.contains('@'), "{}", note.body);
        assert!(!note.body.contains("token="), "{}", note.body);
        assert!(!note.body.contains("abc123"), "{}", note.body);
        assert!(note.body.contains("Address: https://portal.example.com"), "{}", note.body);
        assert!(note.body.contains("- **timesheets**: /clients/*/timesheets"), "{}", note.body);
        assert!(note.body.contains("Lorefile never opens this site and holds no login for it."), "{}", note.body);
        let _ = fs::remove_dir_all(&d);
    }
}
