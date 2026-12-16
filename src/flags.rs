//! "This answer is wrong" (specs/2026-12-16-usage-and-flags.md, Part 2, experimental): a person whose AI gave a
//! wrong answer says so on the page, in one note, and names the definitions the answer used. The flag waits in
//! Needs you for whoever may edit, and closes three ways: fixed, right as it is (the why saved as a decision on
//! the definition, `extra: { answers_flag: <id> }`), or not about a definition.
//!
//! A flag is a small file, `.lorefile/flags/<id>.json`, beside the history: never in git, never in the YAML (format
//! 5 stays as it is), and carried by a bucket as `flag-<id>.json` (`bucket::current`). It keeps the person's note,
//! the definitions' names and their prints, who and when. Never the answer, the question, the chat, the AI app or
//! a row: Lorefile never sees them.
//!
//! What a flag is now is read against the space as it is (`state_in`): one whose definitions were all deleted is
//! fixed, and one whose "right as it is" decision is on `main` is right, whatever its file still says.

use crate::ontology::{Listed, Ontology};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::path::Path;

/// The folder, under `.lorefile/`.
pub const FOLDER: &str = "flags";
/// How many open flags one person may have in a space (decision 12).
pub const MOST_OPEN: usize = 20;
/// The longest note, in characters (decision 11).
pub const NOTE_MAX: usize = 500;
/// The most definitions one flag names.
pub const MOST_ABOUT: usize = 12;
/// At most this many notes added to one open flag (0.4.22 review): each is read on every `describe` and Needs you.
pub const MOST_MORE: usize = 10;
/// The key of a decision's `extra:` that says which flag it answers ("It's right as it is").
pub const ANSWERS: &str = "answers_flag";
/// What a person who may not see a private definition reads in its place.
pub const PRIVATE_NAME: &str = "a private definition";
/// A flag's note, to a viewer who may not see a definition it names (0.4.22 review): the note is the person's own
/// words about that definition, so it is held back whole, its added notes and its why too.
pub const PRIVATE_NOTE: &str = "A note on a private definition: not shown here.";
/// The refusal of the 21st open flag.
pub const TOO_MANY: &str = "close or wait for one of your 20 open flags first";

/// One definition a flag is about, with its print when it was flagged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// `entity`, `link`, `guardrail`, `action`, `metric`, `function`, `source` or `word`.
    pub kind: String,
    pub name: String,
    /// `trust::fingerprint` of the definition when it was flagged: "changed since the flag".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub of: String,
}

/// A later note by the same person on the same definitions, while the first was open.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct More {
    pub at: String,
    pub note: String,
}

/// Something that says it answers the flag: a "right as it is" decision saved to a branch, or a person's AI's
/// save with `answers_flag`. It closes nothing: the flag closes when the decision is on main, or a person says.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// "Sam Lee via page", "agent via MCP (…) for Sam Lee".
    pub by: String,
    pub at: String,
    /// The save on a branch, when it was one (`s-3f2a91c0d4`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub save: String,
    /// What it says, when it is a decision's sentence.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub says: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Flag {
    /// `f-20261216-1`.
    pub id: String,
    /// The page's signed-in person, by name: never typed into the flag's sheet.
    pub by: String,
    /// Their id when they signed in as themselves (one of the people, or the app's member).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    pub at: String,
    /// The person's own words, plain text, at most `NOTE_MAX` characters.
    pub note: String,
    pub about: Vec<About>,
    /// `open`, `fixed`, `right` or `aside`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<More>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
}

/// The kinds a flag can be about, in a link's words: what `Listed::parse` reads, but an area.
pub fn kind_of(word: &str) -> Option<Listed> {
    Listed::parse(word).filter(|k| *k != Listed::Area)
}

/// The grade's kind of a flag's kind: what its print is worked out on.
fn graded(k: Listed) -> Option<crate::trust::Kind> {
    use crate::trust::Kind as T;
    Some(match k {
        Listed::Entity => T::Entity,
        Listed::Link => T::Link,
        Listed::Guardrail => T::Guardrail,
        Listed::Action => T::Action,
        Listed::Metric => T::Metric,
        Listed::Function => T::Function,
        Listed::Source => T::Source,
        Listed::Word => T::Term,
        Listed::Area => return None,
    })
}

/// The definition's name as the space writes it: the same name, else the one name that differs from it only in
/// capitals. `None` when there is none.
pub fn resolve(ont: &Ontology, kind: Listed, name: &str) -> Option<String> {
    let name = name.trim();
    let names: Vec<String> = match kind {
        Listed::Entity => ont.types.keys().cloned().collect(),
        Listed::Link => ont.relationships.iter().map(|r| r.qualified()).collect(),
        Listed::Guardrail => ont.constraints.keys().cloned().collect(),
        Listed::Action => ont.actions.keys().cloned().collect(),
        Listed::Metric => ont.metrics.keys().cloned().collect(),
        Listed::Function => ont.functions.keys().cloned().collect(),
        Listed::Source => ont.sources.keys().cloned().collect(),
        Listed::Word => ont.glossary.iter().map(|g| g.term.clone()).collect(),
        Listed::Area => return None,
    };
    if names.iter().any(|n| n == name) {
        return Some(name.to_string());
    }
    let mut same = names.into_iter().filter(|n| n.eq_ignore_ascii_case(name));
    match (same.next(), same.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// The definition's print as compiled (`trust::fingerprint`); `None` when it is gone.
pub fn print(ont: &Ontology, kind: Listed, name: &str) -> Option<String> {
    crate::trust::things(ont, graded(kind)?).get(name).map(crate::trust::fingerprint)
}

/// Who owns the definition, as written on it.
pub fn owner(ont: &Ontology, kind: Listed, name: &str) -> Option<String> {
    let o = match kind {
        Listed::Entity => ont.types.get(name).map(|t| t.owner.clone()),
        Listed::Guardrail => ont.constraints.get(name).map(|c| c.owner.clone()),
        Listed::Metric => ont.metrics.get(name).map(|m| m.owner.clone()),
        Listed::Function => ont.functions.get(name).map(|f| f.owner.clone()),
        Listed::Source => ont.sources.get(name).and_then(|s| s.owner.clone()),
        _ => None,
    };
    o.map(|o| o.trim().to_string()).filter(|o| !o.is_empty())
}

/// Whether `person` answers for the definition: its owner, or its area's owner or reviewer.
fn answers_for(ont: &Ontology, kind: Listed, name: &str, person: &str) -> bool {
    let same = |n: &str| crate::people::fold(n) == crate::people::fold(person);
    if person.trim().is_empty() {
        return false;
    }
    if owner(ont, kind, name).is_some_and(|o| same(&o)) {
        return true;
    }
    ont.areas_of(kind, name).iter().any(|a| {
        let s = crate::areas::stewards(ont, a);
        s.owner.iter().chain(s.reviewer.iter()).any(|st| same(&st.name))
    })
}

/// The definitions a `?flag=` link names, as `kind:name` with commas between them (`source:globex_weekly,entity:Partner`):
/// each read with `kind_of`, the same one once, at most `MOST_ABOUT`. What can't be read is left out.
pub fn read_link(s: &str) -> Vec<(Listed, String)> {
    let mut out: Vec<(Listed, String)> = Vec::new();
    for part in s.split(',') {
        let Some((k, n)) = part.split_once(':') else { continue };
        let (Some(k), n) = (kind_of(k), n.trim()) else { continue };
        if n.is_empty() || n.len() > 200 || n.chars().any(char::is_control) || out.iter().any(|(a, b)| *a == k && b == n) {
            continue;
        }
        out.push((k, n.to_string()));
        if out.len() == MOST_ABOUT {
            break;
        }
    }
    out
}

/// A flag's id as Lorefile makes it (`f-20261216-1`): letters, digits and `-`, at most 60.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 60 && id.starts_with("f-") && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn rel(id: &str) -> String {
    format!("{}/{}.json", FOLDER, id)
}

/// Every flag of the space, newest first. A file that is not the flag its name says is none.
pub fn all(root: &Path) -> Vec<Flag> {
    let dir = root.join(".lorefile").join(FOLDER);
    let mut out: Vec<Flag> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| get(root, e.file_name().to_str()?.strip_suffix(".json")?)).collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
    out
}

pub fn get(root: &Path, id: &str) -> Option<Flag> {
    if !plain_id(id) {
        return None;
    }
    let text = crate::spaces::read_own(root, &rel(id)).ok()?;
    serde_json::from_str::<Flag>(&text).ok().filter(|f| f.id == id)
}

/// Keep a flag that is there already.
fn keep(root: &Path, f: &Flag) -> Result<(), String> {
    if !plain_id(&f.id) {
        return Err(format!("`{}` is not a flag's id", f.id));
    }
    let path = crate::spaces::own_path(root, &rel(&f.id)).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(f).map_err(|e| e.to_string())? + "\n";
    crate::edit::write_beside(&path, text.as_bytes(), crate::edit::Perms::AsItWas).map_err(|e| format!("writing {}: {}", path.display(), e))
}

/// Keep a new flag under the first free id of its day: two people who flag in the same moment both keep theirs.
fn keep_new(root: &Path, f: &mut Flag) -> Result<(), String> {
    use std::io::Write;
    let day = chrono::Utc::now().format("%Y%m%d").to_string();
    let dir = crate::spaces::own_path(root, FOLDER).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {}", dir.display(), e))?;
    let taken = std::fs::read_dir(&dir).map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("f-{}-", day))).count()).unwrap_or(0);
    for n in taken + 1..taken + 200 {
        f.id = format!("f-{}-{}", day, n);
        let path = dir.join(format!("{}.json", f.id));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let text = serde_json::to_string_pretty(&*f).map_err(|e| e.to_string())? + "\n";
                return file.write_all(text.as_bytes()).map_err(|e| format!("writing {}: {}", path.display(), e));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("creating {}: {}", path.display(), e)),
        }
    }
    Err("could not find a free id for the flag".into())
}

/// A note made safe to keep: control characters are spaces, the ends trimmed. Too long is refused, never cut:
/// a cut note could say the opposite of what the person meant.
pub fn clean_note(s: &str) -> Result<String, String> {
    let flat: String = s.chars().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).collect();
    let note = flat.trim().to_string();
    if note.is_empty() {
        return Err("say what your AI got wrong, in a sentence or two".into());
    }
    if note.chars().count() > NOTE_MAX {
        return Err(format!("keep it to {} characters ({} now): say what was wrong, not the whole answer", NOTE_MAX, note.chars().count()));
    }
    Ok(note)
}

/// What `file` did: a new flag, or a note added to the same person's open flag on the same definitions.
#[derive(Debug)]
pub struct Filed {
    pub flag: Flag,
    pub joined: bool,
}

/// Whether two flags are by one person: the same id, else the same name.
fn same_person(f: &Flag, by: &str, person: Option<&str>) -> bool {
    match (f.person.as_deref(), person) {
        (Some(a), Some(b)) => a == b,
        _ => crate::people::fold(&f.by) == crate::people::fold(by),
    }
}

/// A person flags an answer built on `about` as wrong, in `note`. `by` is their name, `person` their id when they
/// signed in as themselves. Each name is read against `ont` (the space as this person reads it): one that isn't
/// there is left out without a word. The 21st open flag of one person is refused; a second one on the same
/// definitions while the first is open adds its note to the first.
pub fn file(root: &Path, ont: &Ontology, by: &str, person: Option<&str>, note: &str, about: &[(Listed, String)]) -> Result<Filed, String> {
    let note = clean_note(note)?;
    let mut named: Vec<About> = Vec::new();
    for (k, n) in about.iter().take(MOST_ABOUT) {
        let Some(name) = resolve(ont, *k, n) else { continue };
        if named.iter().any(|a| a.kind == k.word() && a.name == name) {
            continue;
        }
        named.push(About { kind: k.word().to_string(), of: print(ont, *k, &name).unwrap_or_default(), name });
    }
    if named.is_empty() {
        return Err("tick the definitions the answer used: a flag says which ones to look at".into());
    }
    let _lock = crate::edit::SpaceLock::take(root, LOCK)?;
    let answered = answered_on(ont);
    let mine: Vec<Flag> = all(root).into_iter().filter(|f| same_person(f, by, person) && state_in(f, ont, &answered).0 == "open").collect();
    let key = |a: &[About]| {
        let mut k: Vec<(String, String)> = a.iter().map(|x| (x.kind.clone(), x.name.clone())).collect();
        k.sort();
        k
    };
    if let Some(mut first) = mine.iter().find(|f| key(&f.about) == key(&named)).cloned() {
        if first.more.len() >= MOST_MORE {
            return Err(format!("your open flag {} on these already has {} more notes: wait until somebody closes it", first.id, MOST_MORE));
        }
        first.more.push(More { at: crate::proposals::now(), note });
        keep(root, &first)?;
        return Ok(Filed { flag: first, joined: true });
    }
    if mine.len() >= MOST_OPEN {
        return Err(TOO_MANY.into());
    }
    let mut f = Flag { id: String::new(), by: by.trim().to_string(), person: person.map(str::to_string), at: crate::proposals::now(), note, about: named, state: "open".into(), ..Default::default() };
    keep_new(root, &mut f)?;
    Ok(Filed { flag: f, joined: false })
}

/// The lock around a change to the flags: the cap and the joining read what is there.
const LOCK: &str = "flags.lock";

/// A person closes a flag: `fixed` (the definition was put right) or `aside` (it was not about a definition, with
/// why). Only an open one.
pub fn close(root: &Path, ont: &Ontology, id: &str, by: &str, state: &str, why: &str) -> Result<Flag, String> {
    let why: String = why.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    if !matches!(state, "fixed" | "aside") {
        return Err(format!("a flag closes as `fixed` or `aside` here (\"right as it is\" is a decision on the definition, saved as any edit is); not `{}`", state));
    }
    if state == "aside" && why.is_empty() {
        return Err("say why it is not about a definition: the person who flagged it reads this".into());
    }
    let _lock = crate::edit::SpaceLock::take(root, LOCK)?;
    let mut f = get(root, id).ok_or_else(|| format!("there is no flag {}", id))?;
    let (now, ..) = state_in(&f, ont, &answered_on(ont));
    if now != "open" {
        return Err(format!("{} is {} already", f.id, state_words(&now)));
    }
    f.state = state.to_string();
    f.closed_by = Some(by.to_string());
    f.closed_at = Some(crate::proposals::now());
    f.why = Some(why).filter(|w| !w.is_empty());
    keep(root, &f)?;
    Ok(f)
}

/// Something says it answers a flag: kept on it, so its sheet says so. It closes nothing.
pub fn answer(root: &Path, id: &str, a: Answer) -> Result<Flag, String> {
    let _lock = crate::edit::SpaceLock::take(root, LOCK)?;
    let mut f = get(root, id).ok_or_else(|| format!("there is no flag {}", id))?;
    if f.state != "open" {
        return Err(format!("{} is {} already", f.id, state_words(&f.state)));
    }
    if !f.answers.iter().any(|x| x.by == a.by && x.save == a.save && x.says == a.says) {
        f.answers.push(a);
        f.answers.truncate(20);
        keep(root, &f)?;
    }
    Ok(f)
}

/// The decisions on main that answer a flag ("It's right as it is"): the flag's id, then (by, at, statement).
pub fn answered_on(ont: &Ontology) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    let mut see = |ds: &[crate::schema::Decision]| {
        for d in ds {
            if let Some(id) = d.extra.get(ANSWERS).and_then(|v| v.as_str()).filter(|i| plain_id(i)) {
                out.push((id.to_string(), d.by.clone(), d.at.clone(), d.statement.clone()));
            }
        }
    };
    ont.metrics.values().for_each(|m| see(&m.decided));
    ont.constraints.values().for_each(|c| see(&c.decided));
    ont.glossary.iter().for_each(|g| see(&g.decided));
    ont.types.values().for_each(|t| see(&t.decided));
    ont.relationships.iter().for_each(|r| see(&r.decided));
    ont.actions.values().for_each(|a| see(&a.decided));
    ont.functions.values().for_each(|f| see(&f.decided));
    ont.sources.values().for_each(|s| see(&s.decided));
    out
}

/// What a flag is now, read against `ont` (main): its state, and who closed it, when and why. An open flag whose
/// "right as it is" decision is on main is `right`, by that decision's author; one whose definitions are all gone
/// is `fixed`.
pub fn state_in(f: &Flag, ont: &Ontology, answered: &[(String, String, String, String)]) -> (String, Option<String>, Option<String>, Option<String>) {
    if f.state != "open" {
        return (f.state.clone(), f.closed_by.clone(), f.closed_at.clone(), f.why.clone());
    }
    if let Some((_, by, at, says)) = answered.iter().find(|(id, ..)| *id == f.id) {
        return ("right".into(), Some(by.clone()), Some(at.clone()), Some(says.clone()));
    }
    if !f.about.is_empty() && f.about.iter().all(|a| kind_of(&a.kind).and_then(|k| resolve(ont, k, &a.name)).is_none()) {
        return ("fixed".into(), None, None, Some("every definition it was about was deleted".into()));
    }
    ("open".into(), None, None, None)
}

pub fn state_words(state: &str) -> String {
    match state {
        "fixed" => "fixed",
        "right" => "right as it is",
        "aside" => "not about a definition",
        "open" => "open",
        other => other,
    }
    .to_string()
}

/// Write what `state_in` says of each flag into its file, for every flag it closed: the flags a person's
/// "right as it is" decision closed on reaching main, and those whose definitions are gone. Each closed is returned.
pub fn settle(root: &Path, ont: &Ontology) -> Vec<Flag> {
    let answered = answered_on(ont);
    let ready: Vec<Flag> = all(root).into_iter().filter(|f| f.state == "open" && state_in(f, ont, &answered).0 != "open").collect();
    if ready.is_empty() {
        return Vec::new();
    }
    let Ok(_lock) = crate::edit::SpaceLock::take(root, LOCK) else { return Vec::new() };
    let mut out = Vec::new();
    for f in ready {
        let Some(mut f) = get(root, &f.id).filter(|f| f.state == "open") else { continue };
        let (state, by, at, why) = state_in(&f, ont, &answered);
        if state == "open" {
            continue;
        }
        f.state = state;
        f.closed_by = by.or_else(|| Some("Lorefile".into()));
        f.closed_at = at.or_else(|| Some(crate::proposals::now()));
        f.why = why;
        if keep(root, &f).is_ok() {
            out.push(f);
        }
    }
    out
}

/// What a caller is shown of flags: who they are (for "yours" and "your flag"), and which private definitions
/// they may not see (`None`: they see every one).
#[derive(Default)]
pub struct Viewer<'a> {
    pub person: Option<&'a str>,
    pub person_id: Option<&'a str>,
    pub hide: Option<&'a crate::private::PrivateSet>,
}

impl Viewer<'_> {
    fn hides(&self, kind: &str, name: &str) -> bool {
        let Some(set) = self.hide else { return false };
        kind_of(kind).and_then(crate::private::of_listed).is_some_and(|k| set.is_private(k, name))
    }
}

/// One flag as the page and `needs_you` show it, read against `ont` (main), with what changed since it was filed
/// (`activity`: the space's activity lines, newest first, for who changed a definition since). `None` when every
/// definition it names is one this viewer may not see.
pub fn shown(f: &Flag, ont: &Ontology, answered: &[(String, String, String, String)], activity: &[Json], v: &Viewer<'_>) -> Option<Json> {
    if !f.about.is_empty() && f.about.iter().all(|a| v.hides(&a.kind, &a.name)) {
        return None;
    }
    let (state, closed_by, closed_at, why) = state_in(f, ont, answered);
    let mut yours = false;
    let about: Vec<Json> = f.about.iter().map(|a| {
        if v.hides(&a.kind, &a.name) {
            return json!({ "kind": a.kind, "name": PRIVATE_NAME, "private": true });
        }
        let k = kind_of(&a.kind);
        let here = k.and_then(|k| resolve(ont, k, &a.name));
        let mut j = json!({ "kind": a.kind, "name": a.name });
        match (k, here) {
            (Some(k), Some(name)) => {
                if let Some(o) = owner(ont, k, &name) {
                    j["owner"] = json!(o);
                }
                yours |= v.person.is_some_and(|p| answers_for(ont, k, &name, p));
                let now = print(ont, k, &name).unwrap_or_default();
                if !a.of.is_empty() && now != a.of {
                    j["changed"] = json!(true);
                    // who changed it since, when the activity log says: the last line on its file after the flag
                    let file = file_of(ont, k, &name);
                    if let Some(line) = activity.iter().find(|l| l["at"].as_str().is_some_and(|t| t > f.at.as_str()) && !file.is_empty() && l["file"].as_str() == Some(file.as_str())) {
                        j["changed_by"] = json!(crate::trust::who_said(line["who"].as_str().unwrap_or("")));
                        j["changed_at"] = line["at"].clone();
                    }
                }
            }
            _ => j["gone"] = json!(true),
        }
        j
    }).collect();
    let on: Vec<String> = about.iter().map(|a| a["name"].as_str().unwrap_or("").to_string()).collect();
    let held = about.iter().any(|a| a["private"] == true);
    let mine = match (v.person_id, f.person.as_deref()) {
        (Some(a), Some(b)) => a == b,
        _ => v.person.is_some_and(|p| crate::people::fold(p) == crate::people::fold(&f.by)),
    };
    let note = if held { PRIVATE_NOTE } else { f.note.as_str() };
    let mut j = json!({ "id": f.id, "by": f.by, "at": f.at, "note": note, "about": about, "on": on.join(", "), "state": state, "state_words": state_words(&state), "yours": yours, "mine": mine });
    if !f.more.is_empty() && !held {
        j["more"] = json!(f.more);
    }
    if !f.answers.is_empty() && !held {
        j["answers"] = json!(f.answers.iter().map(|a| json!({ "by": crate::trust::who_said(&a.by), "at": a.at, "save": a.save, "says": a.says })).collect::<Vec<_>>());
    }
    if state != "open" {
        j["closed_by"] = json!(closed_by.map(|b| crate::trust::who_said(&b)));
        j["closed_at"] = json!(closed_at);
        if let Some(w) = why.filter(|_| !held) {
            j["why"] = json!(w);
        }
    }
    Some(j)
}

/// The file a definition is written in, for the activity log's lines about it.
fn file_of(ont: &Ontology, kind: Listed, name: &str) -> String {
    match kind {
        Listed::Entity => ont.types.get(name).map(|t| t.file.clone()),
        Listed::Link => ont.relationships.iter().find(|r| r.qualified() == name).map(|r| r.file.clone()),
        Listed::Guardrail => ont.constraints.get(name).map(|c| c.file.clone()),
        Listed::Action => ont.actions.get(name).map(|a| a.file.clone()),
        Listed::Metric => ont.metrics.get(name).map(|m| m.file.clone()),
        Listed::Function => ont.functions.get(name).map(|f| f.file.clone()),
        Listed::Source => ont.sources.get(name).map(|s| s.file.clone()),
        Listed::Word => ont.glossary.iter().find(|g| g.term == name).map(|g| g.file_or_default().to_string()),
        Listed::Area => None,
    }
    .unwrap_or_default()
}

/// The open flags as Needs you lists them (`needs::Around::flags`): those on something the viewer answers for
/// first ("yours"), then the newest. Each row: `summary` (the note, quoted, and what it is on), the note, `on`,
/// `who`, `at`, `id`, `yours`.
pub fn needs_rows(root: &Path, ont: &Ontology, v: &Viewer<'_>) -> Vec<Json> {
    let answered = answered_on(ont);
    let activity = crate::proposals::activity(root, 500);
    let mut rows: Vec<Json> = all(root).iter().filter(|f| f.state == "open").filter_map(|f| shown(f, ont, &answered, &activity, v)).filter(|j| j["state"] == "open").collect();
    rows.sort_by(|a, b| b["yours"].as_bool().cmp(&a["yours"].as_bool()).then(b["at"].as_str().cmp(&a["at"].as_str())));
    rows.into_iter().map(|j| {
        let note = j["note"].as_str().unwrap_or("");
        let short: String = if note.chars().count() > 160 { format!("{}…", note.chars().take(159).collect::<String>()) } else { note.to_string() };
        json!({ "summary": format!("“{}” · on {}", short, j["on"].as_str().unwrap_or("")), "note": note, "on": j["on"], "who": j["by"], "at": j["at"], "id": j["id"], "yours": j["yours"] })
    }).collect()
}

/// What `describe` says of a definition with an open flag (decision 14): the day and how many, never the note.
pub fn flagged_words(root: &Path, ont: &Ontology, kind: Listed, name: &str) -> Option<Json> {
    let answered = answered_on(ont);
    let open: Vec<Flag> = all(root).into_iter().filter(|f| f.state == "open" && f.about.iter().any(|a| kind_of(&a.kind) == Some(kind) && a.name == name) && state_in(f, ont, &answered).0 == "open").collect();
    let last = open.iter().map(|f| f.at.as_str()).max()?;
    let day = chrono::DateTime::parse_from_rfc3339(last).map(|t| t.format("%-d %b").to_string()).unwrap_or_else(|_| last.chars().take(10).collect());
    let n = open.len();
    let said = if n == 1 {
        format!("A person flagged an answer that used this as wrong on {}. It is not settled. Say so when you use it.", day)
    } else {
        format!("People flagged {} answers that used this as wrong, the last on {}. They are not settled. Say so when you use it.", n, day)
    };
    Some(json!({ "words": said, "count": n, "last": last }))
}

/// The activity line and the event of a new flag (or a note added to one).
pub fn told_filed(root: &Path, ont: &Ontology, via: &str, f: &Filed) {
    let on: Vec<String> = f.flag.about.iter().map(|a| format!("{} {}", a.kind, a.name)).collect();
    let text = if f.joined { format!("added a note to flag {}", f.flag.id) } else { format!("flagged an answer as wrong ({}): on {}", f.flag.id, on.join(", ")) };
    crate::proposals::log(root, via, &text, "");
    crate::events::emit(root, crate::events::answer_flagged(&f.flag.id, via, &f.flag.about.iter().map(|a| (a.kind.clone(), a.name.clone())).collect::<Vec<_>>(), ont));
}

/// The activity line and the event of a closed flag.
pub fn told_closed(root: &Path, via: &str, f: &Flag) {
    crate::proposals::log(root, via, &format!("closed flag {}: {}{}", f.id, state_words(&f.state), f.why.as_deref().map(|w| format!(" ({})", w)).unwrap_or_default()), "");
    crate::events::emit(root, crate::events::flag_closed(&f.id, via, &f.state));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(tag: &str) -> (std::path::PathBuf, Ontology) {
        let d = std::env::temp_dir().join(format!("lorefile-flags-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("types")).unwrap();
        std::fs::create_dir_all(d.join("sources")).unwrap();
        std::fs::write(d.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
        std::fs::write(d.join("types/partner.yaml"), "entity: Partner\ndescription: A company that sends Acme data.\nowner: Sam Lee\nproperties:\n  partner_id: { type: string, key: true, description: Its id. }\n").unwrap();
        std::fs::write(d.join("sources/globex.yaml"), "connection: globex_weekly\nkind: csv\npath: data\ndescription: Globex's impressions file. Refreshed every day.\nowner: Sam Lee\n").unwrap();
        let ont = crate::load_ontology(&d).unwrap().0;
        (d, ont)
    }

    #[test]
    fn a_link_names_definitions_by_kind_and_name() {
        let got = read_link("source:globex_weekly,entity:Partner,entity:Partner,area:Clients,nothing,type:Order, metric : success ");
        let words: Vec<(&str, &str)> = got.iter().map(|(k, n)| (k.word(), n.as_str())).collect();
        assert_eq!(words, [("source", "globex_weekly"), ("entity", "Partner"), ("entity", "Order"), ("metric", "success")]);
        assert!(read_link(&"entity:A,".repeat(40)).len() == 1);
        assert_eq!(read_link(&(0..40).map(|i| format!("entity:E{}", i)).collect::<Vec<_>>().join(",")).len(), MOST_ABOUT);
    }

    #[test]
    fn priyas_flag_is_filed_joined_capped_and_closed() {
        let (d, ont) = space("filed");
        let about = [(Listed::Source, "globex_weekly".to_string()), (Listed::Entity, "partner".to_string()), (Listed::Entity, "Nobody".to_string())];
        let f = file(&d, &ont, "Priya Shah", None, "It said Globex sends data daily. Globex sends it weekly, on Mondays.", &about).unwrap();
        assert!(!f.joined && f.flag.id.starts_with("f-") && f.flag.state == "open");
        // a name that isn't there is left out without a word; a name in other capitals is the space's
        assert_eq!(f.flag.about.iter().map(|a| (a.kind.as_str(), a.name.as_str())).collect::<Vec<_>>(), [("source", "globex_weekly"), ("entity", "Partner")]);
        assert!(f.flag.about.iter().all(|a| a.of.len() == 12));
        // the same person, the same definitions, while it is open: one flag with two notes
        let again = file(&d, &ont, "priya shah", None, "Still daily in Claude today.", &about).unwrap();
        assert!(again.joined && again.flag.id == f.flag.id && again.flag.more.len() == 1);
        assert_eq!(all(&d).len(), 1);
        // describe's words: the day and the count, never the note
        let said = flagged_words(&d, &ont, Listed::Source, "globex_weekly").unwrap();
        assert!(said["words"].as_str().unwrap().starts_with("A person flagged an answer that used this as wrong on "), "{}", said);
        assert!(!said.to_string().contains("Mondays"));
        // Sam owns both: his Needs you has it first, marked his
        let rows = needs_rows(&d, &ont, &Viewer { person: Some("Sam Lee"), ..Default::default() });
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["yours"], true);
        assert!(rows[0]["summary"].as_str().unwrap().starts_with("“It said Globex sends data daily."), "{}", rows[0]);
        // closing: aside needs a why; fixed closes it, once
        assert!(close(&d, &ont, &f.flag.id, "Sam Lee via page", "aside", " ").is_err());
        assert!(close(&d, &ont, &f.flag.id, "Sam Lee via page", "right", "").is_err());
        let closed = close(&d, &ont, &f.flag.id, "Sam Lee via page", "fixed", "").unwrap();
        assert_eq!(closed.state, "fixed");
        assert!(close(&d, &ont, &f.flag.id, "Sam Lee via page", "fixed", "").unwrap_err().contains("fixed already"));
        assert!(flagged_words(&d, &ont, Listed::Source, "globex_weekly").is_none());
        assert!(needs_rows(&d, &ont, &Viewer::default()).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_21st_open_flag_is_refused_and_a_long_note_is_never_cut() {
        let (d, ont) = space("cap");
        // 20 open flags of Priya's (kept as earlier days' would be), each on Partner and one gone name
        for i in 0..MOST_OPEN {
            let mut f = Flag { by: "Priya Shah".into(), person: Some("u1".into()), at: crate::proposals::now(), note: format!("Wrong number {}.", i), about: vec![About { kind: "entity".into(), name: format!("Gone{}", i), of: String::new() }, About { kind: "entity".into(), name: "Partner".into(), of: String::new() }], state: "open".into(), ..Default::default() };
            keep_new(&d, &mut f).unwrap();
        }
        assert_eq!(all(&d).len(), MOST_OPEN);
        assert_eq!(needs_rows(&d, &ont, &Viewer::default()).len(), MOST_OPEN, "a flag with one name left is still open");
        let e = file(&d, &ont, "Priya Shah", Some("u1"), "One more.", &[(Listed::Source, "globex_weekly".into()), (Listed::Entity, "Partner".into())]).err().unwrap();
        assert_eq!(e, TOO_MANY);
        // somebody else may still flag
        assert!(file(&d, &ont, "Sam Lee", Some("u2"), "Mine.", &[(Listed::Entity, "Partner".into())]).is_ok());
        let long = "x".repeat(NOTE_MAX + 1);
        assert!(file(&d, &ont, "Sam Lee", Some("u2"), &long, &[(Listed::Entity, "Partner".into())]).unwrap_err().contains("500 characters"));
        assert!(file(&d, &ont, "Sam Lee", Some("u2"), "  \n ", &[(Listed::Entity, "Partner".into())]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_private_definition_is_never_named_to_a_viewer_who_may_not_see_it() {
        let (d, _) = space("private");
        std::fs::create_dir_all(d.join("private")).unwrap();
        std::fs::write(d.join("private/payroll.yaml"), "entity: PayrollRun\ndescription: Each month's pay.\nproperties:\n  run_id: { type: string, key: true, description: Its id. }\n").unwrap();
        let ont = crate::load_ontology(&d).unwrap().0;
        let set = crate::private::PrivateSet::of(&ont);
        assert!(set.is_private(crate::private::Kind::Entity, "PayrollRun"));
        file(&d, &ont, "Priya Shah", None, "Pay runs are monthly.", &[(Listed::Entity, "PayrollRun".into())]).unwrap();
        file(&d, &ont, "Priya Shah", None, "Both wrong: PayrollRun pays NOTELEAK monthly.", &[(Listed::Entity, "PayrollRun".into()), (Listed::Entity, "Partner".into())]).unwrap();
        let hidden = Viewer { hide: Some(&set), ..Default::default() };
        let rows = needs_rows(&d, &ont, &hidden);
        assert_eq!(rows.len(), 1, "the flag only on a private definition is not shown at all");
        assert!(!rows[0].to_string().contains("PayrollRun") && rows[0]["on"].as_str().unwrap().contains(PRIVATE_NAME), "{}", rows[0]);
        // the note of a flag that names a private definition is the person's words about it: held back whole (0.4.22 review)
        assert!(!rows[0].to_string().contains("NOTELEAK") && rows[0]["note"] == PRIVATE_NOTE, "{}", rows[0]);
        assert_eq!(needs_rows(&d, &ont, &Viewer::default()).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_decision_that_answers_the_flag_closes_it_once_it_is_on_main() {
        let (d, ont) = space("answered");
        let f = file(&d, &ont, "Priya Shah", None, "It said daily.", &[(Listed::Source, "globex_weekly".into())]).unwrap().flag;
        std::fs::write(d.join("sources/globex.yaml"), format!("connection: globex_weekly\nkind: csv\npath: data\ndescription: Globex's impressions file. Refreshed every day.\nowner: Sam Lee\ndecided:\n  - by: Sam Lee\n    at: 2026-12-16\n    statement: Globex moved to daily delivery on 9 Dec.\n    extra: {{ answers_flag: {} }}\n", f.id)).unwrap();
        let ont = crate::load_ontology(&d).unwrap().0;
        let (state, by, ..) = state_in(&get(&d, &f.id).unwrap(), &ont, &answered_on(&ont));
        assert_eq!((state.as_str(), by.as_deref()), ("right", Some("Sam Lee")));
        assert!(flagged_words(&d, &ont, Listed::Source, "globex_weekly").is_none());
        let settled = settle(&d, &ont);
        assert_eq!(settled.len(), 1);
        assert_eq!(get(&d, &f.id).unwrap().state, "right");
        // a flag whose definitions are all deleted closes as fixed
        let g = file(&d, &ont, "Priya Shah", None, "Wrong.", &[(Listed::Entity, "Partner".into())]).unwrap().flag;
        std::fs::remove_file(d.join("types/partner.yaml")).unwrap();
        let ont = crate::load_ontology(&d).unwrap().0;
        assert_eq!(state_in(&g, &ont, &answered_on(&ont)).0, "fixed");
        let _ = std::fs::remove_dir_all(&d);
    }
}
