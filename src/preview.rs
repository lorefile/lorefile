//! Previews (format freeze spec, step 3a): the table of previews, the gate that runs before
//! parsing, and E036, E037, W153, W154. Filled by build step 5c; wired by step 6.
//!
//! A preview is a key a 0.4.x release is trying out. A space turns one on by name in `preview:`
//! (`approvals` is `approvals@1`; `approvals@2` names a later shape), and a copy of Lorefile that
//! doesn't have that name and revision refuses the space in one sentence (E036) instead of reading
//! the keys with another meaning. A file that writes a preview's key while the space doesn't name
//! the preview is refused too (E037). That check reads the YAML before it is parsed, from the one
//! table below, so no preview can forget its own gate.
//!
//! No preview shipped in 0.4.0 to 0.4.3; 0.4.4 ships three: `extend@1` (#71), `review-by@1` (#77)
//! and `origin-policy@1` (#76). Test builds also hold `test-flag@1` (one key on an action) and a
//! few more, all named `test-…`, for the replaced, withdrawn and stable states.

// Every shipped preview is current, so outside test builds the replaced, withdrawn and stable paths
// (and what lists them) are reached only by the tests below.
#![cfg_attr(not(test), allow(dead_code))]

use crate::validate::{Diag, Level, Subject};
use serde_yaml::{Mapping, Value as Yaml};
use std::path::Path;

/// A preview that exists only in test builds (`test-flag`), so the format guard, the fixture and
/// the tests can use one while no real preview ships. Set by build step 6.
#[cfg_attr(not(test), allow(dead_code))]
pub const HAS_TEST_PREVIEW: bool = false;

/// The kinds of definition a preview may add a key to (and `extra:` sits on), in the words messages
/// use, each with the names `stability/format-5.txt` lists its keys under.
pub const KINDS: [(&str, &[&str]); 16] = [
    ("space", &["ontology"]),
    ("area", &["area"]),
    ("sub-area", &["sub_area"]),
    ("entity", &["entity"]),
    ("field", &["property"]),
    ("link", &["relationship_inline", "relationship_standalone"]),
    ("field set", &["field_set"]),
    ("guardrail", &["constraint"]),
    ("action", &["action"]),
    ("metric", &["metric"]),
    ("variant", &["metric_variant"]),
    ("function", &["function"]),
    ("source", &["source"]),
    ("word", &["glossary_term"]),
    ("decision", &["decision"]),
    // a known question (`known-questions@1`, 0.4.22): a kind of its own, in a file of its own
    ("question", &["question"]),
];

/// Where a preview stands in this copy of Lorefile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Being tried out: a space may turn it on.
    Current,
    /// Another revision (or another preview) took its place. The copy that replaced it refuses the
    /// old shape (E036); it never reads it differently.
    Replaced { name: &'static str, revision: u32 },
    /// Taken out in the Lorefile version given.
    Withdrawn { since: &'static str },
    /// A plain key since the Lorefile version given (a major): `migrate` takes the name out of
    /// `preview:`, and its keys are no longer gated.
    Stable { since: &'static str },
}

impl State {
    /// The state in words: `current`, `replaced by approvals@2`, `withdrawn`, `stable since 0.5`.
    pub fn words(&self) -> String {
        match self {
            State::Current => "current".into(),
            State::Replaced { name, revision } => format!("replaced by {name}@{revision}"),
            State::Withdrawn { .. } => "withdrawn".into(),
            State::Stable { since } => format!("stable since {since}"),
        }
    }
}

/// One revision of one preview: what it is called, what it adds, when it arrived, where it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    pub name: &'static str,
    pub revision: u32,
    /// One line for `lorefile preview list` and Settings › Previews.
    pub about: &'static str,
    /// The keys it adds, each as (kind of definition from `KINDS`, key): `("action", "approvals")`.
    pub keys: &'static [(&'static str, &'static str)],
    /// The Lorefile version it arrived in: `1.2`.
    pub since: &'static str,
    pub state: State,
}

/// The kinds `review_by` sits on: every definition kind a preview may add a key to, but the space
/// (a date for a whole space is out of scope) and a source (a source keeps any other key as a
/// setting, so `review_by:` there was a setting before this preview and stays one).
const REVIEW_KEYS: &[(&str, &str)] = &[
    ("area", "review_by"),
    ("sub-area", "review_by"),
    ("entity", "review_by"),
    ("field", "review_by"),
    ("link", "review_by"),
    ("field set", "review_by"),
    ("guardrail", "review_by"),
    ("action", "review_by"),
    ("metric", "review_by"),
    ("variant", "review_by"),
    ("function", "review_by"),
    ("word", "review_by"),
    ("decision", "review_by"),
];

/// `extend@1` (#71, 0.4.4): `extend: true` on an entity adds fields and rows to the entity of the
/// same name that a used pack or space defines, instead of replacing it.
pub const EXTEND: Preview = Preview {
    name: "extend",
    revision: 1,
    about: "Add fields and rows to an entity from a used pack or space (`extend: true` on an entity), without copying it.",
    keys: &[("entity", "extend")],
    since: "0.4.4",
    state: State::Current,
};

/// `review-by@1` (#77): when a person should look at a definition or a decided fact again.
const REVIEW_BY: Preview = Preview { name: "review-by", revision: 1, about: "A review date, `review_by:`, on a definition or a decision: validate, summary, describe and check say when one is past.", keys: REVIEW_KEYS, since: "0.4.4", state: State::Current };

/// `origin-policy@1` (#76): where a decided fact came from, and the space's policy on which changes
/// may not land by Accept or need more than one person.
const ORIGIN_POLICY: Preview = Preview { name: "origin-policy", revision: 1, about: "Where a decided fact came from (`origin:` on a decision) and a `policy:` in ontology.yaml on which changes an Accept may not land or that need several people.", keys: &[("decision", "origin"), ("space", "policy")], since: "0.4.4", state: State::Current };

/// Every key of a known question, each gated: a file of known questions loads only with the preview on.
const QUESTION_KEYS: &[(&str, &str)] = &[
    ("question", "question"),
    ("question", "asks"),
    ("question", "also_asked"),
    ("question", "answer"),
    ("question", "uses"),
    ("question", "params"),
    ("question", "run"),
    ("question", "owner"),
    ("question", "caveats"),
    ("question", "tags"),
    ("question", "decided"),
    ("question", "private"),
    ("question", "retired"),
    ("question", "extra"),
    ("question", "review_by"),
];

/// `known-questions@1` (0.4.22, `specs/2026-12-16-known-questions.md`): the questions a business asks,
/// each with its recipe and who checked it, in files whose top key is `questions:`, and their grades in
/// the `questions:` section of `trust.yaml`.
pub const KNOWN_QUESTIONS: Preview = Preview {
    name: "known-questions",
    revision: 1,
    about: "Known questions: what people ask, the recipe that answers it and who checked it, in a file of `questions:` (and `questions:` in trust.yaml). MCP `can_answer` finds them.",
    keys: QUESTION_KEYS,
    since: "0.4.22",
    state: State::Current,
};

/// The top keys of the kinds of file a preview adds: the frozen format's list of files leaves them out.
pub const FILE_KINDS: &[(&str, &str)] = &[("questions", "known-questions")];

/// The previews this Lorefile ships.
#[cfg(not(test))]
const TABLE: &[Preview] = &[EXTEND, REVIEW_BY, ORIGIN_POLICY, KNOWN_QUESTIONS];

/// Test builds: the shipped previews, then the test-only ones. `test-flag@1` is the test-only
/// preview phase 1 names; the others give the replaced, withdrawn and stable states something to
/// stand on.
#[cfg(test)]
const TABLE: &[Preview] = &[
    EXTEND,
    REVIEW_BY,
    ORIGIN_POLICY,
    KNOWN_QUESTIONS,
    Preview { name: "test-flag", revision: 1, about: "A flag on an action, for tests.", keys: &[("action", "test_flag")], since: "0.4", state: State::Current },
    Preview { name: "test-shape", revision: 1, about: "A shape on an entity, for tests.", keys: &[("entity", "test_shape")], since: "0.4", state: State::Replaced { name: "test-shape", revision: 2 } },
    Preview { name: "test-shape", revision: 2, about: "A shape on an entity, for tests.", keys: &[("entity", "test_shape")], since: "0.4.1", state: State::Current },
    Preview { name: "test-gone", revision: 1, about: "A note on a guardrail, for tests.", keys: &[("guardrail", "test_gone")], since: "0.4", state: State::Withdrawn { since: "0.4.1" } },
    Preview { name: "test-done", revision: 1, about: "A mark on a metric, for tests.", keys: &[("metric", "test_done")], since: "0.4", state: State::Stable { since: "0.5" } },
];

/// Every preview this copy knows, each revision once, in any state.
pub fn table() -> &'static [Preview] {
    TABLE
}

/// The table's entry for one name and revision.
pub fn find(name: &str, revision: u32) -> Option<&'static Preview> {
    TABLE.iter().find(|p| p.name == name && p.revision == revision)
}

/// The revision of a preview a space may turn on now: what `lorefile preview on <name>` writes.
pub fn current(name: &str) -> Option<&'static Preview> {
    TABLE.iter().find(|p| p.name == name && p.state == State::Current)
}

/// One entry of `preview:`, read: a name and its revision (`approvals` is `approvals@1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Named {
    pub name: String,
    pub revision: u32,
}

impl Named {
    /// Read one entry: `approvals`, `approvals@2`. A name is lower-case letters, digits, `-` and
    /// `_`, starting with a letter; a revision is a whole number from 1. Anything else is refused in
    /// a sentence (said under E036, since such a space names a preview no copy has).
    pub fn parse(entry: &str) -> Result<Named, String> {
        let t = entry.trim();
        if t.is_empty() {
            return Err("`preview:` in ontology.yaml has an empty entry. Write a preview's name, or take the entry out.".into());
        }
        let (name, revision) = match t.split_once('@') {
            Some((n, r)) => (n, Some(r)),
            None => (t, None),
        };
        let name_ok = name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !name_ok {
            return Err(format!("`preview:` in ontology.yaml says `{t}`, which is not a preview's name. A name is lower-case letters, digits and `-`, as `lorefile preview list` shows them."));
        }
        let revision = match revision {
            None => 1,
            Some(r) => match r.parse::<u32>() {
                Ok(n) if n >= 1 && r.chars().all(|c| c.is_ascii_digit()) => n,
                _ => return Err(format!("`preview:` in ontology.yaml says `{t}`. A revision is a whole number from 1, written after the name: `{name}@2`.")),
            },
        };
        Ok(Named { name: name.to_string(), revision })
    }
}

impl std::fmt::Display for Named {
    /// Always with the revision: `approvals@1`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}@{}", self.name, self.revision)
    }
}

/// The list as Lorefile writes it into `preview:`: every entry with its revision (`approvals@1`),
/// so a later copy never has to guess which shape a space was written for.
pub fn render(on: &[Named]) -> Vec<String> {
    on.iter().map(Named::to_string).collect()
}

/// Read a space's `preview:` list: the entries that read, and a sentence for each that doesn't
/// (malformed, or a name said twice).
pub fn read(listed: &[String]) -> (Vec<Named>, Vec<String>) {
    let mut on: Vec<Named> = Vec::new();
    let mut bad = Vec::new();
    for entry in listed {
        match Named::parse(entry) {
            Ok(n) if on.iter().any(|o| o.name == n.name) => bad.push(format!("`preview:` in ontology.yaml names `{}` twice. Name each preview once, with the revision this space is written for.", n.name)),
            Ok(n) => on.push(n),
            Err(sentence) => bad.push(sentence),
        }
    }
    (on, bad)
}

/// A line of the format that a preview adds (`action.test_flag`): kept out of
/// `stability/format-5.txt`, since the table, not the frozen format, says what it is.
pub fn is_preview_line(path: &str) -> bool {
    let Some((owner, key)) = path.split_once('.') else { return false };
    // a kind of file a preview adds has its grades in trust.yaml's section of the same name (`questions:`)
    if owner == "trust_book" && FILE_KINDS.iter().any(|(top, _)| *top == key) {
        return true;
    }
    // a key that holds a shape of its own (`policy:`) lists what is inside it too: `ontology.policy[].when`
    let key = key.split(['.', '[']).next().unwrap_or(key);
    TABLE.iter().any(|p| p.keys.iter().any(|(k, y)| *y == key && KINDS.iter().any(|(kind, names)| kind == k && names.contains(&owner))))
}

/// `ontology.yaml`'s text with `preview:` saying exactly `on` (each with its revision), as one flow
/// line: the old `preview:` (a flow line, or a block list under it) replaced, or a line added
/// after `format:` (and `checked_with:`), or taken out when `on` is empty. Every other line stays.
pub fn set_in_manifest(text: &str, on: &[Named]) -> String {
    let top = |l: &str, k: &str| l.strip_prefix(k).map(|r| r.starts_with(':')).unwrap_or(false);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let want = if on.is_empty() { None } else { Some(format!("preview: [{}]", render(on).join(", "))) };
    if let Some(i) = lines.iter().position(|l| top(l, "preview")) {
        // a block list under it: its items go with it
        let mut end = i + 1;
        while end < lines.len() && (lines[end].starts_with(' ') || lines[end].starts_with('-') || lines[end].trim().is_empty()) && !lines[end].trim().is_empty() {
            end += 1;
        }
        lines.drain(i..end);
        if let Some(w) = want {
            lines.insert(i, w);
        }
    } else if let Some(w) = want {
        let after = |k: &str, ls: &[String]| ls.iter().position(|l| top(l, k)).map(|i| i + 1);
        let at = after("checked_with", &lines).or_else(|| after("format", &lines)).unwrap_or(lines.len());
        lines.insert(at, w);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// "entity Order", "action refund_order"; the manifest is "the space".
pub fn words(kind: &str, name: &str) -> String {
    if kind == "space" {
        "the space".into()
    } else {
        format!("{kind} {name}")
    }
}

/// One definition found in a file's YAML before it is parsed: its kind (from `KINDS`), its name
/// (`Order`, `Order.total`, `revenue[collected]`, `2 of action refund_order` for a decision), the
/// item `validate` attaches a line to, and its keys as written.
#[derive(Debug, Clone)]
pub struct Def<'a> {
    pub kind: &'static str,
    pub name: String,
    pub subject: Option<(&'static str, String)>,
    pub map: &'a Mapping,
}

/// Every definition one file writes, read from its YAML in format 5's spelling (after the migrate
/// steps), the file classified by its top-level keys in the loader's order. A value that isn't a
/// mapping where a definition should be is skipped: the strict parse says what is wrong with it.
pub fn definitions<'a>(rel: &str, value: &'a Yaml) -> Vec<Def<'a>> {
    let mut out = Vec::new();
    let Some(top) = value.as_mapping() else { return out };
    let has = |k: &str| top.contains_key(k);
    let list = |k: &str| -> Vec<&'a Mapping> { top.get(k).and_then(Yaml::as_sequence).map(|s| s.iter().filter_map(Yaml::as_mapping).collect()).unwrap_or_default() };
    let file_name = Path::new(rel).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if has("entity") {
        entity(top, &mut out);
    } else if has("entities") {
        list("entities").into_iter().for_each(|m| entity(m, &mut out));
    } else if has("relationship") {
        link(top, &mut out);
    } else if has("relationships") {
        list("relationships").into_iter().for_each(|m| link(m, &mut out));
    } else if has("constraints") {
        list("constraints").into_iter().for_each(|m| plain(m, "guardrail", "id", &mut out));
    } else if has("action") {
        plain(top, "action", "action", &mut out);
    } else if has("actions") {
        list("actions").into_iter().for_each(|m| plain(m, "action", "action", &mut out));
    } else if has("connection") {
        plain(top, "source", "connection", &mut out);
    } else if has("sources") {
        list("sources").into_iter().for_each(|m| plain(m, "source", "connection", &mut out));
    } else if has("metrics") && has("functions") {
        list("metrics").into_iter().for_each(|m| metric(m, &mut out));
        list("functions").into_iter().for_each(|m| plain(m, "function", "function", &mut out));
    } else if has("field_set") {
        field_set(top, &mut out);
    } else if has("field_sets") {
        list("field_sets").into_iter().for_each(|m| field_set(m, &mut out));
    } else if has("metric") {
        metric(top, &mut out);
    } else if has("metrics") {
        list("metrics").into_iter().for_each(|m| metric(m, &mut out));
    } else if has("function") {
        plain(top, "function", "function", &mut out);
    } else if has("functions") {
        list("functions").into_iter().for_each(|m| plain(m, "function", "function", &mut out));
    } else if has("questions") {
        // known questions (`known-questions@1`): each is a definition of its own kind, with its decisions
        list("questions").into_iter().for_each(|m| plain(m, "question", "question", &mut out));
    } else if has("trust") || has("people") {
        // written by Lorefile only, and no definitions in them
    } else if has("terms") {
        list("terms").into_iter().for_each(|m| plain(m, "word", "term", &mut out));
    } else if file_name == "ontology.yaml" || file_name == "ontology.yml" || has("areas") {
        manifest(top, &mut out);
    }
    out
}

/// A key's value as text: a name written as a number (`id: 4`) reads as one.
fn text(m: &Mapping, key: &str) -> String {
    match m.get(key) {
        Some(Yaml::String(s)) => s.trim().to_string(),
        Some(Yaml::Number(n)) => n.to_string(),
        Some(Yaml::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// A definition with nothing inside it but its decisions: a guardrail, an action, a source, a
/// function, a word. `subject` kinds are the ones `validate::Subject` uses.
fn plain<'a>(m: &'a Mapping, kind: &'static str, name_key: &str, out: &mut Vec<Def<'a>>) {
    let name = text(m, name_key);
    let subject = Some((if kind == "word" { "term" } else { kind }, name.clone()));
    out.push(Def { kind, name: name.clone(), subject: subject.clone(), map: m });
    decisions(m, &words(kind, &name), &subject, out);
}

/// Each `decided:` entry on a definition, as "decision 2 of action refund_order" (by its `id` when
/// it has one).
fn decisions<'a>(m: &'a Mapping, owner: &str, subject: &Option<(&'static str, String)>, out: &mut Vec<Def<'a>>) {
    // a list of decisions, or one written alone (an inline row may say `decided: { … }`)
    let list: Vec<&'a Yaml> = match m.get("decided") {
        Some(Yaml::Sequence(s)) => s.iter().collect(),
        Some(one @ Yaml::Mapping(_)) => vec![one],
        _ => Vec::new(),
    };
    for (i, d) in list.into_iter().enumerate() {
        let Some(d) = d.as_mapping() else { continue };
        let id = text(d, "id");
        let which = if id.is_empty() { (i + 1).to_string() } else { id };
        out.push(Def { kind: "decision", name: format!("{which} of {owner}"), subject: subject.clone(), map: d });
    }
}

/// The long-form fields under `properties:` (a short form, `total: number`, has no keys to read).
fn fields<'a>(m: &'a Mapping, owner: &str, subject: &Option<(&'static str, String)>, out: &mut Vec<Def<'a>>) {
    for (k, v) in m.get("properties").and_then(Yaml::as_mapping).into_iter().flatten() {
        let (Some(k), Some(f)) = (k.as_str(), v.as_mapping()) else { continue };
        let name = format!("{owner}.{k}");
        out.push(Def { kind: "field", name: name.clone(), subject: subject.clone(), map: f });
        decisions(f, &words("field", &name), subject, out);
    }
}

fn entity<'a>(m: &'a Mapping, out: &mut Vec<Def<'a>>) {
    let name = text(m, "entity");
    let subject = Some(("entity", name.clone()));
    out.push(Def { kind: "entity", name: name.clone(), subject: subject.clone(), map: m });
    fields(m, &name, &subject, out);
    for (k, v) in m.get("relationships").and_then(Yaml::as_mapping).into_iter().flatten() {
        let (Some(k), Some(l)) = (k.as_str(), v.as_mapping()) else { continue };
        let qualified = format!("{name}.{k}");
        out.push(Def { kind: "link", name: qualified.clone(), subject: subject.clone(), map: l });
        fields(l, &qualified, &subject, out);
        decisions(l, &words("link", &qualified), &subject, out);
    }
    decisions(m, &words("entity", &name), &subject, out);
    for binding in ["source", "sample"] {
        if let Some(b) = m.get(binding).and_then(Yaml::as_mapping) {
            decisions(b, &format!("{}'s {binding}", words("entity", &name)), &subject, out);
        }
    }
    // an inline row's decisions, unless the entity has a field called `decided` (then it is data)
    let has_field = m.get("properties").and_then(Yaml::as_mapping).is_some_and(|p| p.contains_key("decided"));
    if !has_field {
        for (i, row) in m.get("instances").and_then(Yaml::as_sequence).into_iter().flatten().enumerate() {
            if let Some(r) = row.as_mapping() {
                decisions(r, &format!("row {} of {}", i + 1, words("entity", &name)), &subject, out);
            }
        }
    }
}

/// A link in its own file: `relationship:` with `from:`; named `From.name` as an inline one is.
fn link<'a>(m: &'a Mapping, out: &mut Vec<Def<'a>>) {
    let from = text(m, "from");
    let qualified = format!("{}.{}", from, text(m, "relationship"));
    let subject = Some(("entity", from));
    out.push(Def { kind: "link", name: qualified.clone(), subject: subject.clone(), map: m });
    fields(m, &qualified, &subject, out);
    decisions(m, &words("link", &qualified), &subject, out);
}

fn metric<'a>(m: &'a Mapping, out: &mut Vec<Def<'a>>) {
    let name = text(m, "metric");
    let subject = Some(("metric", name.clone()));
    out.push(Def { kind: "metric", name: name.clone(), subject: subject.clone(), map: m });
    for (i, v) in m.get("variants").and_then(Yaml::as_sequence).into_iter().flatten().enumerate() {
        let Some(v) = v.as_mapping() else { continue };
        let short = text(v, "name");
        let which = if short.is_empty() { format!("{} variant {}", name, i + 1) } else { format!("{name}[{short}]") };
        out.push(Def { kind: "variant", name: which.clone(), subject: subject.clone(), map: v });
        decisions(v, &words("variant", &which), &subject, out);
    }
    decisions(m, &words("metric", &name), &subject, out);
}

fn field_set<'a>(m: &'a Mapping, out: &mut Vec<Def<'a>>) {
    let name = text(m, "field_set");
    out.push(Def { kind: "field set", name: name.clone(), subject: None, map: m });
    fields(m, &name, &None, out);
}

fn manifest<'a>(m: &'a Mapping, out: &mut Vec<Def<'a>>) {
    out.push(Def { kind: "space", name: text(m, "name"), subject: None, map: m });
    for a in m.get("areas").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(Yaml::as_mapping) {
        let area = text(a, "name");
        out.push(Def { kind: "area", name: area.clone(), subject: Some(("area", area.clone())), map: a });
        for s in a.get("areas").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(Yaml::as_mapping) {
            let path = format!("{}{}{}", area, crate::schema::AREA_SEP, text(s, "name"));
            out.push(Def { kind: "sub-area", name: path.clone(), subject: Some(("area", path)), map: s });
        }
    }
}

/// One place a file writes a key some preview adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The preview the key belongs to (its current revision's name when several revisions add it).
    pub preview: &'static str,
    pub kind: &'static str,
    /// The definition's name, as `Def::name`.
    pub owner: String,
    pub key: &'static str,
    pub file: String,
    pub subject: Option<(&'static str, String)>,
}

impl Use {
    /// "`approvals:` on action refund_order (actions/refund_order.yaml)": a line under E036's
    /// "listed below".
    pub fn words(&self) -> String {
        format!("`{}:` on {} ({})", self.key, words(self.kind, &self.owner), self.file)
    }
}

/// Every place one file writes a key that a preview adds, from the table: what W154 and a withdrawn
/// preview's E036 count, and what the gate (E037) judges. A stable preview's keys are plain keys
/// and aren't listed.
pub fn uses_in(rel: &str, value: &Yaml) -> Vec<Use> {
    let mut out = Vec::new();
    for d in definitions(rel, value) {
        for key in d.map.keys().filter_map(Yaml::as_str) {
            let adding: Vec<&Preview> = TABLE.iter().filter(|p| !matches!(p.state, State::Stable { .. }) && p.keys.iter().any(|(k, y)| *k == d.kind && *y == key)).collect();
            let Some(first) = adding.first() else { continue };
            let p = adding.iter().find(|p| p.state == State::Current).unwrap_or(first);
            let key = p.keys.iter().find(|(k, y)| *k == d.kind && *y == key).map(|(_, y)| *y).unwrap_or_default();
            out.push(Use { preview: p.name, kind: d.kind, owner: d.name.clone(), key, file: rel.to_string(), subject: d.subject.clone() });
        }
    }
    out
}

/// The space names a preview (by name, any revision) that adds this key. Which revision is right is
/// E036's question; the gate only asks whether the space turned it on at all.
fn names_key(on: &[Named], kind: &str, key: &str) -> bool {
    on.iter().any(|n| TABLE.iter().any(|p| p.name == n.name && p.keys.iter().any(|(k, y)| *k == kind && *y == key)))
}

fn diag(level: Level, code: &'static str, file: &str, subject: Option<(&'static str, String)>, message: String) -> Diag {
    Diag { level, code, message, file: file.to_string(), subject: subject.map(|(kind, name)| Subject { kind, name }), pair: None }
}

/// The version this binary is, as E036 names it.
fn this_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The next version that may change the format: `0.5` for any 0.4.x, `2.0` for any 1.x (the
/// next first non-zero part, which semver treats as breaking). What W153 says a preview may change
/// before.
pub fn next_breaking() -> String {
    let line = crate::schema::release_line(this_version());
    match line.strip_prefix("0.") {
        Some(minor) => format!("0.{}", minor.parse::<u64>().unwrap_or(0) + 1),
        None => format!("{}.0", line.parse::<u64>().unwrap_or(0) + 1),
    }
}

/// The gate that runs before parsing (E037): each key a preview adds that this file writes while
/// the space doesn't name that preview. `on` is the space's own `preview:` list, read (`read`);
/// `value` is the file as YAML, in format 5's spelling. A key of a preview this copy has withdrawn
/// or replaced is still gated, and says so, so a key never loads without its preview.
pub fn gate(on: &[Named], rel: &str, value: &Yaml) -> Vec<Diag> {
    let v = this_version();
    uses_in(rel, value)
        .into_iter()
        .filter(|u| !names_key(on, u.kind, u.key))
        // a known question is a kind of its own: said once, by its name, not once per key
        .filter(|u| u.kind != "question" || u.key == "question")
        .map(|u| {
            let owner = words(u.kind, &u.owner);
            if u.kind == "question" {
                let message = match current(u.preview) {
                    Some(p) => format!("known question {} is a preview. Turn it on with `lorefile preview on {}`, or take the file out.", u.owner, p.name),
                    None => format!("known question {} was part of preview `{}`, which Lorefile {} no longer has. Take the file out.", u.owner, u.preview, v),
                };
                return diag(Level::Error, "E037", &u.file, u.subject.clone(), message);
            }
            let message = match current(u.preview) {
                Some(p) => format!("`{}:` on {} is a preview. Turn it on with `lorefile preview on {}`, or take the key out.", u.key, owner, p.name),
                None => format!("`{}:` on {} was part of preview `{}`, which Lorefile {} no longer has. Take the key out.", u.key, owner, u.preview, v),
            };
            diag(Level::Error, "E037", &u.file, u.subject.clone(), message)
        })
        .collect()
}

/// E037 for a base (`uses:`) that turns on a preview this space doesn't, or another revision of it:
/// the base's files were written for that preview, so this space must name it too. `label` is how
/// the loader names the base (`space client-base`, `pack shopify`); `base_listed` is the base's
/// own `preview:` list as written.
pub fn base_needs(on: &[Named], label: &str, base_listed: &[String]) -> Vec<Diag> {
    let (needs, bad) = read(base_listed);
    let mut out: Vec<Diag> = bad.into_iter().map(|s| diag(Level::Error, "E037", "ontology.yaml", None, format!("The {label} this space uses: {s}"))).collect();
    for n in needs {
        let message = match on.iter().find(|o| o.name == n.name) {
            Some(o) if o.revision == n.revision => continue,
            Some(o) => format!("The {label} this space uses turns on preview `{n}`, and this space turns on `{o}`. Turn on the same revision in both."),
            None => format!("The {} this space uses turns on preview `{}`. Turn it on here too with `lorefile preview on {}`, or take the base out of `uses:`.", label, n, n.name),
        };
        out.push(diag(Level::Error, "E037", "ontology.yaml", None, message));
    }
    out
}

/// E036: the space names a preview this copy doesn't have. An unknown name, a newer revision, one
/// this copy replaced, one withdrawn, one that has since become a plain key, and an entry that
/// doesn't read, each in its own sentence. `listed` is `preview:` as written; `uses` is every
/// `uses_in` of the space's files, so a withdrawn preview's sentence can count the places to change.
/// The wiring drops the "unknown field" errors that follow, as it does after E019.
pub fn e036(listed: &[String], uses: &[Use]) -> Vec<Diag> {
    let v = this_version();
    let (on, bad) = read(listed);
    let mut out: Vec<Diag> = bad.into_iter().map(|s| diag(Level::Error, "E036", "ontology.yaml", None, s)).collect();
    for n in &on {
        // the entry as the space wrote it: `approvals`, not `approvals@1`
        let written = listed.iter().map(|l| l.trim()).find(|l| Named::parse(l).as_ref() == Ok(n)).unwrap_or_default();
        let message = match find(&n.name, n.revision) {
            Some(p) => match p.state {
                State::Current => continue,
                State::Replaced { name, revision } => {
                    let when = find(name, revision).map(|r| format!(" in Lorefile {}", r.since)).unwrap_or_default();
                    format!("Preview `{n}` was replaced by `{name}@{revision}`{when}. Run `lorefile migrate --preview {}` to move this space to it.", n.name)
                }
                State::Withdrawn { since } => {
                    let places = uses.iter().filter(|u| u.preview == p.name || TABLE.iter().any(|q| q.name == p.name && q.keys.iter().any(|(k, y)| *k == u.kind && *y == u.key))).count();
                    let remove = match places {
                        0 => String::new(),
                        1 => " and remove the one place that uses it (listed below)".into(),
                        many => format!(" and remove the {many} places that use it (listed below)"),
                    };
                    format!("Preview `{written}` was withdrawn in Lorefile {since}. Take it out of `preview:`{remove}.")
                }
                State::Stable { since } => format!("Preview `{}` is a plain key since Lorefile {}. Run `lorefile migrate --preview {}` to take it out of `preview:`.", n, since, n.name),
            },
            None => match TABLE.iter().filter(|p| p.name == n.name).max_by_key(|p| p.revision) {
                Some(newest) if n.revision > newest.revision => format!("This space uses preview `{}`; Lorefile {} has `{}@{}`. Upgrade to a Lorefile newer than {}.", n, v, newest.name, newest.revision, v),
                _ => format!("This space turns on preview `{}`, which Lorefile {} doesn't have. Upgrade to a Lorefile newer than {}, or take `{}` out of `preview:` in ontology.yaml.", written, v, v, n.name),
            },
        };
        out.push(diag(Level::Error, "E036", "ontology.yaml", None, message));
    }
    out
}

/// W153: each preview the space turns on that this copy has as current. `later` names, for a preview, the Lorefile
/// a key the space uses was added to it in, when that is newer than the preview (a known question's `run.steps`,
/// 0.4.37): copies older than that will not read the space.
pub fn w153(on: &[Named], later: &[(&str, &str)]) -> Vec<Diag> {
    on.iter()
        .filter_map(|n| find(&n.name, n.revision).filter(|p| p.state == State::Current))
        .map(|p| {
            let since = later.iter().find(|(name, _)| *name == p.name).map_or(p.since, |(_, v)| *v);
            diag(Level::Warning, "W153", "ontology.yaml", None, format!("preview `{}@{}` is on: it may change or be withdrawn before Lorefile {}, and copies older than {} will not read this space", p.name, p.revision, next_breaking(), since))
        })
        .collect()
}

/// W154: a preview the space turns on (current in this copy) that no file uses. `uses` is every
/// `uses_in` of the space's files and of the bases it uses.
pub fn w154(on: &[Named], uses: &[Use]) -> Vec<Diag> {
    on.iter()
        .filter_map(|n| find(&n.name, n.revision).filter(|p| p.state == State::Current))
        .filter(|p| !uses.iter().any(|u| u.preview == p.name || p.keys.iter().any(|(k, y)| *k == u.kind && *y == u.key)))
        .map(|p| diag(Level::Warning, "W154", "ontology.yaml", None, format!("preview `{}` is on and nothing uses it: take it out of `preview:` so older copies read this space again", p.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Yaml {
        serde_yaml::from_str(text).unwrap()
    }

    fn on(entries: &[&str]) -> Vec<Named> {
        let (on, bad) = read(&entries.iter().map(|e| e.to_string()).collect::<Vec<_>>());
        assert!(bad.is_empty(), "{bad:?}");
        on
    }

    fn listed(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|e| e.to_string()).collect()
    }

    fn messages(diags: &[Diag], code: &str) -> Vec<String> {
        diags.iter().filter(|d| d.code == code).map(|d| d.message.clone()).collect()
    }

    const ACTION: &str = "action: refund_order\ndescription: Give the money back.\ntest_flag: true\n";

    #[test]
    fn the_key_without_the_name_is_e037() {
        let d = gate(&[], "actions/refund_order.yaml", &yaml(ACTION));
        assert_eq!(messages(&d, "E037"), vec!["`test_flag:` on action refund_order is a preview. Turn it on with `lorefile preview on test-flag`, or take the key out."]);
        assert_eq!(d[0].level, Level::Error);
        assert_eq!(d[0].file, "actions/refund_order.yaml");
        assert_eq!(d[0].subject, Some(Subject { kind: "action", name: "refund_order".into() }));
        // the same in a list file, and the action beside it that doesn't use it says nothing
        let list = "actions:\n  - action: refund_order\n    test_flag: true\n  - action: cancel_order\n";
        assert_eq!(messages(&gate(&[], "actions/all.yaml", &yaml(list)), "E037").len(), 1);
        // another preview turned on doesn't let this key through
        assert_eq!(gate(&on(&["test-shape@2"]), "actions/refund_order.yaml", &yaml(ACTION)).len(), 1);
    }

    #[test]
    fn with_the_name_no_e037_and_w153() {
        let space = on(&["test-flag"]);
        assert!(gate(&space, "actions/refund_order.yaml", &yaml(ACTION)).is_empty());
        let w = w153(&space, &[]);
        assert_eq!(messages(&w, "W153"), vec![format!("preview `test-flag@1` is on: it may change or be withdrawn before Lorefile {}, and copies older than 0.4 will not read this space", next_breaking())]);
        // a key added to the preview later names the Lorefile it came in (0.4.37 review, engineer S3)
        assert_eq!(messages(&w153(&space, &[("test-flag", "0.4.37")]), "W153"), vec![format!("preview `test-flag@1` is on: it may change or be withdrawn before Lorefile {}, and copies older than 0.4.37 will not read this space", next_breaking())]);
        assert_eq!(messages(&w153(&space, &[("known-questions", "0.4.37")]), "W153"), messages(&w, "W153"), "another preview's key changes nothing here");
        assert_eq!(w[0].level, Level::Warning);
        // used, so no W154
        let uses = uses_in("actions/refund_order.yaml", &yaml(ACTION));
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].words(), "`test_flag:` on action refund_order (actions/refund_order.yaml)");
        assert!(w154(&space, &uses).is_empty());
        // nothing is said for a preview this copy doesn't have as current: that is E036's
        assert!(w153(&on(&["test-shape@1", "nope"]), &[]).is_empty());
    }

    #[test]
    fn the_name_with_no_use_is_w154() {
        let uses = uses_in("actions/cancel_order.yaml", &yaml("action: cancel_order\n"));
        assert!(uses.is_empty());
        let w = w154(&on(&["test-flag@1"]), &uses);
        assert_eq!(messages(&w, "W154"), vec!["preview `test-flag` is on and nothing uses it: take it out of `preview:` so older copies read this space again"]);
    }

    #[test]
    fn an_unknown_name_is_e036() {
        let v = env!("CARGO_PKG_VERSION");
        let d = e036(&listed(&["approvals"]), &[]);
        assert_eq!(messages(&d, "E036"), vec![format!("This space turns on preview `approvals`, which Lorefile {v} doesn't have. Upgrade to a Lorefile newer than {v}, or take `approvals` out of `preview:` in ontology.yaml.")]);
        assert_eq!(d[0].file, "ontology.yaml");
        // the current one beside it is fine
        assert_eq!(e036(&listed(&["test-flag", "approvals@1"]), &[]).len(), 1);
        assert!(e036(&listed(&["test-flag@1", "test-shape@2"]), &[]).is_empty());
    }

    #[test]
    fn a_newer_revision_is_e036() {
        let v = env!("CARGO_PKG_VERSION");
        assert_eq!(messages(&e036(&listed(&["test-flag@2"]), &[]), "E036"), vec![format!("This space uses preview `test-flag@2`; Lorefile {v} has `test-flag@1`. Upgrade to a Lorefile newer than {v}.")]);
        // the newest revision is the one named, whatever its state
        assert_eq!(messages(&e036(&listed(&["test-shape@3"]), &[]), "E036"), vec![format!("This space uses preview `test-shape@3`; Lorefile {v} has `test-shape@2`. Upgrade to a Lorefile newer than {v}.")]);
    }

    #[test]
    fn a_replaced_one_is_e036() {
        assert_eq!(messages(&e036(&listed(&["test-shape"]), &[]), "E036"), vec!["Preview `test-shape@1` was replaced by `test-shape@2` in Lorefile 0.4.1. Run `lorefile migrate --preview test-shape` to move this space to it."]);
    }

    #[test]
    fn a_withdrawn_one_is_e036_counting_its_places() {
        let rules = "constraints:\n  - { id: OR-001, name: a, applies_to: Order, rule: 'true', test_gone: x }\n  - { id: OR-002, name: b, applies_to: Order, rule: 'true', test_gone: y }\n  - { id: OR-003, name: c, applies_to: Order, rule: 'true' }\n";
        let mut uses = uses_in("constraints/orders.yaml", &yaml(rules));
        assert_eq!(uses.len(), 2);
        assert_eq!(messages(&e036(&listed(&["test-gone"]), &uses), "E036"), vec!["Preview `test-gone` was withdrawn in Lorefile 0.4.1. Take it out of `preview:` and remove the 2 places that use it (listed below)."]);
        uses.extend(uses_in("constraints/more.yaml", &yaml("constraints:\n  - { id: OR-009, name: d, applies_to: Order, rule: 'true', test_gone: z }\n")));
        assert_eq!(messages(&e036(&listed(&["test-gone@1"]), &uses), "E036"), vec!["Preview `test-gone@1` was withdrawn in Lorefile 0.4.1. Take it out of `preview:` and remove the 3 places that use it (listed below)."]);
        assert_eq!(messages(&e036(&listed(&["test-gone"]), &uses[..1]), "E036"), vec!["Preview `test-gone` was withdrawn in Lorefile 0.4.1. Take it out of `preview:` and remove the one place that uses it (listed below)."]);
        assert_eq!(messages(&e036(&listed(&["test-gone"]), &[]), "E036"), vec!["Preview `test-gone` was withdrawn in Lorefile 0.4.1. Take it out of `preview:`."]);
        // named, its keys pass the gate (E036 is the one sentence); not named, they are refused
        assert!(gate(&on(&["test-gone"]), "constraints/orders.yaml", &yaml(rules)).is_empty());
        let v = env!("CARGO_PKG_VERSION");
        assert_eq!(messages(&gate(&[], "constraints/orders.yaml", &yaml(rules)), "E037")[0], format!("`test_gone:` on guardrail OR-001 was part of preview `test-gone`, which Lorefile {v} no longer has. Take the key out."));
    }

    #[test]
    fn a_stable_one_is_named_in_e036_and_its_keys_are_plain() {
        assert_eq!(messages(&e036(&listed(&["test-done"]), &[]), "E036"), vec!["Preview `test-done@1` is a plain key since Lorefile 0.5. Run `lorefile migrate --preview test-done` to take it out of `preview:`."]);
        let m = yaml("metric: revenue\ntest_done: true\n");
        assert!(uses_in("logic/revenue.yaml", &m).is_empty());
        assert!(gate(&[], "logic/revenue.yaml", &m).is_empty());
    }

    #[test]
    fn an_entry_that_does_not_read_is_e036() {
        let d = e036(&listed(&["test-flag@x", "test-flag", "test-flag@1", ""]), &[]);
        assert_eq!(
            messages(&d, "E036"),
            vec![
                "`preview:` in ontology.yaml says `test-flag@x`. A revision is a whole number from 1, written after the name: `test-flag@2`.",
                "`preview:` in ontology.yaml names `test-flag` twice. Name each preview once, with the revision this space is written for.",
                "`preview:` in ontology.yaml has an empty entry. Write a preview's name, or take the entry out.",
            ]
        );
    }

    #[test]
    fn a_base_needing_a_preview_this_space_does_not_name_is_e037_naming_the_base() {
        let d = base_needs(&[], "space client-base", &listed(&["test-flag"]));
        assert_eq!(messages(&d, "E037"), vec!["The space client-base this space uses turns on preview `test-flag@1`. Turn it on here too with `lorefile preview on test-flag`, or take the base out of `uses:`."]);
        assert_eq!(d[0].file, "ontology.yaml");
        assert!(base_needs(&on(&["test-flag@1"]), "space client-base", &listed(&["test-flag"])).is_empty());
        assert!(base_needs(&[], "pack shopify", &[]).is_empty());
        assert_eq!(messages(&base_needs(&on(&["test-shape@2"]), "space client-base", &listed(&["test-shape@1"])), "E037"), vec!["The space client-base this space uses turns on preview `test-shape@1`, and this space turns on `test-shape@2`. Turn on the same revision in both."]);
        assert_eq!(messages(&base_needs(&[], "space client-base", &listed(&["Test Flag"])), "E037"), vec!["The space client-base this space uses: `preview:` in ontology.yaml says `Test Flag`, which is not a preview's name. A name is lower-case letters, digits and `-`, as `lorefile preview list` shows them."]);
    }

    #[test]
    fn name_at_revision_reads_and_renders() {
        assert_eq!(Named::parse("test-flag"), Ok(Named { name: "test-flag".into(), revision: 1 }));
        assert_eq!(Named::parse(" test-flag@2 "), Ok(Named { name: "test-flag".into(), revision: 2 }));
        assert_eq!(Named::parse("questions_v2@12").map(|n| n.revision), Ok(12));
        for bad in ["", "  ", "@2", "test-flag@", "test-flag@0", "test-flag@x", "test-flag@+2", "test-flag@-1", "test-flag@1@2", "Test-flag", "test flag", "2fa", "-x"] {
            assert!(Named::parse(bad).is_err(), "{bad:?} should not read");
        }
        // Lorefile always writes the revision
        assert_eq!(render(&on(&["test-flag", "test-shape@2"])), vec!["test-flag@1", "test-shape@2"]);
        assert_eq!(Named::parse("test-flag").unwrap().to_string(), "test-flag@1");
    }

    #[test]
    fn every_kind_of_definition_is_found_before_parsing() {
        let found = |rel: &str, text: &str| -> Vec<(String, String)> { definitions(rel, &yaml(text)).iter().map(|d| (d.kind.to_string(), d.name.clone())).collect() };
        let pair = |k: &str, n: &str| (k.to_string(), n.to_string());
        let entity = "entity: Order\nproperties:\n  id: string\n  total: { type: number, decided: [{ id: D-1, by: Sam }] }\nrelationships:\n  refunds: { to: Refund, properties: { amount: { type: number } } }\nsource: { connection: shop, table: orders, decided: [{ by: Sam }] }\ndecided: [{ by: Sam }, { by: Ann }]\n";
        assert_eq!(
            found("types/order.yaml", entity),
            vec![pair("entity", "Order"), pair("field", "Order.total"), pair("decision", "D-1 of field Order.total"), pair("link", "Order.refunds"), pair("field", "Order.refunds.amount"), pair("decision", "1 of entity Order"), pair("decision", "2 of entity Order"), pair("decision", "1 of entity Order's source")]
        );
        assert_eq!(found("ontology.yaml", "name: shop\nareas:\n  - name: Orders\n    areas: [{ name: Returns }]\n"), vec![pair("space", "shop"), pair("area", "Orders"), pair("sub-area", "Orders / Returns")]);
        assert_eq!(found("logic/sales.yaml", "metrics:\n  - metric: revenue\n    variants: [{ when: a, name: collected }, { when: b }]\nfunctions:\n  - function: refund\n"), vec![pair("metric", "revenue"), pair("variant", "revenue[collected]"), pair("variant", "revenue variant 2"), pair("function", "refund")]);
        assert_eq!(found("relationships/r.yaml", "relationship: refunds\nfrom: Order\nto: Refund\n"), vec![pair("link", "Order.refunds")]);
        assert_eq!(found("fields/validity.yaml", "field_set: validity\nproperties: { from: { type: date } }\n"), vec![pair("field set", "validity"), pair("field", "validity.from")]);
        assert_eq!(found("glossary.yaml", "terms:\n  - { term: basket, means: Order, decided: [{ by: Sam }] }\n"), vec![pair("word", "basket"), pair("decision", "1 of word basket")]);
        assert_eq!(found("sources/shop.yaml", "connection: shop\nkind: csv\n"), vec![pair("source", "shop")]);
        assert_eq!(found("constraints/c.yaml", "constraints:\n  - { id: OR-004, rule: 'true' }\n"), vec![pair("guardrail", "OR-004")]);
        assert!(found("trust.yaml", "trust: {}\n").is_empty());
        assert!(found("notes.yaml", "- a\n- b\n").is_empty());
        // a word's subject is a term, as validate names it
        assert_eq!(definitions("glossary.yaml", &yaml("terms: [{ term: basket, means: Order }]"))[0].subject, Some(("term", "basket".to_string())));
    }

    #[test]
    fn the_table_holds_together() {
        let kinds: Vec<&str> = KINDS.iter().map(|(k, _)| *k).collect();
        for p in table() {
            assert!(Named::parse(p.name).is_ok_and(|n| n.revision == 1), "{} is not a name `preview:` can hold", p.name);
            assert!(p.revision >= 1 && !p.keys.is_empty() && !p.about.is_empty(), "{}@{}", p.name, p.revision);
            assert_eq!(table().iter().filter(|q| q.name == p.name && q.revision == p.revision).count(), 1, "{}@{} is in the table twice", p.name, p.revision);
            for (kind, _) in p.keys {
                assert!(kinds.contains(kind), "{}@{} adds a key to `{}`, which is not a kind of definition", p.name, p.revision, kind);
            }
            if let State::Replaced { name, revision } = p.state {
                assert!(find(name, revision).is_some(), "{}@{} is replaced by {}@{}, which is not in the table", p.name, p.revision, name, revision);
            }
        }
        assert_eq!(table().iter().filter(|p| p.name == "test-flag").count(), 1);
        assert_eq!(current("test-flag").map(|p| (p.revision, p.keys)), Some((1, &[("action", "test_flag")][..])));
        assert_eq!(State::Replaced { name: "approvals", revision: 2 }.words(), "replaced by approvals@2");
        assert_eq!(State::Stable { since: "0.5" }.words(), "stable since 0.5");
        assert_eq!(State::Withdrawn { since: "0.4.4" }.words(), "withdrawn");
        assert_eq!(State::Current.words(), "current");
    }
}

/// Previews wired into the loader, validate, the check, the exports and `set_preview` (build step
/// 6; format freeze spec F2), on test builds' `test-flag@1`.
#[cfg(test)]
mod wired {
    use super::*;
    use crate::ontology::Ontology;

    fn space(tag: &str, files: &[(&str, &str)]) -> (std::path::PathBuf, Ontology) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-previews-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        (d, ont)
    }

    fn coded(ont: &Ontology, code: &str) -> Vec<String> {
        crate::validate::validate(ont).diags.into_iter().filter(|d| d.code == code).map(|d| d.message).collect()
    }

    fn errors(ont: &Ontology) -> Vec<String> {
        crate::validate::validate(ont).diags.into_iter().filter(|d| d.level == Level::Error).map(|d| format!("{} {}", d.code, d.message)).collect()
    }

    const ORDER: (&str, &str) = ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    const FLAGGED: (&str, &str) = ("actions/refund.yaml", "action: refund_order\ndescription: Give the money back.\ninputs: { order: Order }\ntest_flag: true\n");
    const PLAIN: (&str, &str) = ("actions/refund.yaml", "action: refund_order\ndescription: Give the money back.\ninputs: { order: Order }\n");

    #[test]
    fn the_key_without_the_name_is_e037_with_it_w153_and_the_name_unused_w154() {
        let (d, ont) = space("off", &[("ontology.yaml", "name: shop\nformat: 5\n"), ORDER, FLAGGED]);
        assert_eq!(errors(&ont), vec!["E037 `test_flag:` on action refund_order is a preview. Turn it on with `lorefile preview on test-flag`, or take the key out.".to_string()]);
        let _ = std::fs::remove_dir_all(d);
        let (d, ont) = space("on", &[("ontology.yaml", "name: shop\nformat: 5\npreview: [test-flag]\n"), ORDER, FLAGGED]);
        assert!(errors(&ont).is_empty(), "{:?}", errors(&ont));
        assert_eq!(ont.actions["refund_order"].test_flag, Some(true), "the key is a real key once the preview is on");
        assert_eq!(coded(&ont, "W153").len(), 1);
        assert!(coded(&ont, "W154").is_empty());
        // the check that reads it says so
        let rep = crate::rules::check_action(&ont, &crate::data::DataLayer::new(&ont), "refund_order", &indexmap::IndexMap::from([("order".to_string(), serde_json::json!({ "order_id": "o1" }))])).unwrap();
        assert_eq!(rep.previews, vec!["test-flag@1".to_string()]);
        let _ = std::fs::remove_dir_all(d);
        let (d, ont) = space("unused", &[("ontology.yaml", "name: shop\nformat: 5\npreview: [test-flag@1]\n"), ORDER, PLAIN]);
        assert_eq!(coded(&ont, "W154"), vec!["preview `test-flag` is on and nothing uses it: take it out of `preview:` so older copies read this space again".to_string()]);
        let rep = crate::rules::check_action(&ont, &crate::data::DataLayer::new(&ont), "refund_order", &indexmap::IndexMap::from([("order".to_string(), serde_json::json!({ "order_id": "o1" }))])).unwrap();
        assert!(rep.previews.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_preview_this_copy_lacks_is_e036_alone() {
        // an unknown name whose key would be an unknown field: E036 and nothing beside it
        let cases = [
            ("approvals", "approvals: [{ by: Owner }]\n", "This space turns on preview `approvals`, which Lorefile"),
            ("test-flag@2", "test_flag: true\n", "This space uses preview `test-flag@2`; Lorefile"),
            ("test-shape@1", "", "Preview `test-shape@1` was replaced by `test-shape@2` in Lorefile 0.4.1."),
            ("test-gone", "", "Preview `test-gone` was withdrawn in Lorefile 0.4.1."),
        ];
        for (named, key, says) in cases {
            let action = format!("action: refund_order\ndescription: Give the money back.\ninputs: {{ order: Order }}\n{}", key);
            let (d, ont) = space("e036", &[("ontology.yaml", &format!("name: shop\nformat: 5\npreview: [{}]\n", named)), ORDER, ("actions/refund.yaml", &action)]);
            let e = errors(&ont);
            assert_eq!(e.len(), 1, "{}: {:?}", named, e);
            assert!(e[0].starts_with("E036 ") && e[0].contains(says), "{}: {:?}", named, e);
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_base_that_turns_on_a_preview_needs_this_space_to_name_it() {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let top = std::env::temp_dir().join(format!("lorefile-previews-base-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&top);
        for (rel, text) in [
            ("base/ontology.yaml", "name: base\nformat: 5\npreview: [test-flag]\n"),
            ("base/types/order.yaml", ORDER.1),
            ("base/actions/refund.yaml", FLAGGED.1),
            ("shop/ontology.yaml", "name: shop\nformat: 5\nuses:\n  - space: base\n"),
        ] {
            let p = top.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let ont = Ontology::from_raw(crate::loader::load(&top.join("shop")).unwrap());
        let e = coded(&ont, "E037");
        assert!(e.iter().any(|m| m.contains("this space uses turns on preview `test-flag@1`. Turn it on here too with `lorefile preview on test-flag`")), "{:?}", e);
        // named here too: the base's key loads and the space says W153
        std::fs::write(top.join("shop/ontology.yaml"), "name: shop\nformat: 5\npreview: [test-flag]\nuses:\n  - space: base\n").unwrap();
        let ont = Ontology::from_raw(crate::loader::load(&top.join("shop")).unwrap());
        assert!(errors(&ont).is_empty(), "{:?}", errors(&ont));
        assert!(coded(&ont, "W154").is_empty(), "the base's use counts");
        let _ = std::fs::remove_dir_all(top);
    }

    #[test]
    fn set_preview_writes_the_list_and_always_waits_for_a_person() {
        let (d, ont) = space("set", &[("ontology.yaml", "name: shop\nformat: 5  # since 0.4\nchecked_with: 0.4.0\n"), ORDER, PLAIN]);
        let p = crate::patch::plan(&ont, &serde_json::json!({ "op": "set_preview", "name": "test-flag", "on": true })).unwrap();
        assert_eq!(p.text, "name: shop\nformat: 5  # since 0.4\nchecked_with: 0.4.0\npreview: [test-flag@1]\n");
        // what makes an agent's change wait even with edits allowed
        std::fs::write(d.join("ontology.yaml"), &p.text).unwrap();
        let after = Ontology::from_raw(crate::loader::load(&d).unwrap());
        let held = crate::edit::person_only(&ont, &after);
        assert_eq!(held, vec!["it changes which previews the space turns on (only a person turns one on or off)".to_string()]);
        // off again: the line goes
        let off = crate::patch::plan(&after, &serde_json::json!({ "op": "set_preview", "name": "test-flag", "on": false })).unwrap();
        assert_eq!(off.text, "name: shop\nformat: 5  # since 0.4\nchecked_with: 0.4.0\n");
        assert!(crate::patch::plan(&after, &serde_json::json!({ "op": "set_preview", "name": "approvals", "on": true })).err().unwrap_or_default().contains("has no preview `approvals`"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn ossie_and_turtle_round_trips_keep_the_name_and_the_key() {
        let (d, ont) = space("trip", &[("ontology.yaml", "name: shop\nformat: 5\npreview: [test-flag]\n"), ORDER, FLAGGED]);
        assert!(errors(&ont).is_empty(), "{:?}", errors(&ont));
        let back = |dir: &std::path::Path| Ontology::from_raw(crate::loader::load(dir).unwrap());
        // Ossie: the three documents, then back into a new space
        let e = crate::ossie::export(&ont).unwrap();
        let (sm, on, map) = (d.join("x.semantic_model.yaml"), d.join("x.ontology.yaml"), d.join("x.mapping.yaml"));
        std::fs::write(&sm, crate::ossie::to_yaml(&e.semantic_model)).unwrap();
        std::fs::write(&on, crate::ossie::to_yaml(&e.ontology)).unwrap();
        std::fs::write(&map, crate::ossie::to_yaml(&e.mapping)).unwrap();
        crate::ossie::import_into(&sm, Some(&on), Some(&map), &d.join("from-ossie"), true).unwrap();
        let o = back(&d.join("from-ossie"));
        assert_eq!(crate::preview::render(&o.previews_on), vec!["test-flag@1".to_string()]);
        assert_eq!(o.actions["refund_order"].test_flag, Some(true));
        // Turtle
        #[cfg(feature = "rdf")]
        {
            let ttl = d.join("x.ttl");
            std::fs::write(&ttl, crate::rdf::export(&ont).turtle()).unwrap();
            assert!(std::fs::read_to_string(&ttl).unwrap().contains("\"test-flag@1\""));
            crate::rdf::import_into(&ttl, &d.join("from-ttl"), &crate::rdf::ImportOptions { keep_grades: true, ..Default::default() }).unwrap();
            let t = back(&d.join("from-ttl"));
            assert_eq!(crate::preview::render(&t.previews_on), vec!["test-flag@1".to_string()]);
            assert_eq!(t.actions["refund_order"].test_flag, Some(true));
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_preview_key_is_in_no_list_of_the_frozen_format() {
        assert!(is_preview_line("action.test_flag"));
        assert!(!is_preview_line("action.test_flagged") && !is_preview_line("entity.test_flag"));
        assert!(!crate::surface::format_lines().iter().any(|l| l.starts_with("action.test_flag")), "the table lists it, not format-5.txt");
        // a block list under `preview:` is replaced whole
        let text = "name: shop\nformat: 5\npreview:\n  - test-flag\n  - test-shape@2\ndescription: A shop.\n";
        assert_eq!(set_in_manifest(text, &[Named { name: "test-flag".into(), revision: 1 }]), "name: shop\nformat: 5\npreview: [test-flag@1]\ndescription: A shop.\n");
    }
}
