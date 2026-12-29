//! What to do next (0.4.38, experimental; specs/2026-12-29-spaces-pr-view-and-advice.md, items 7 and 8). Two halves:
//!
//! - **Ask first.** A new or nearly empty space has five short questions with ready answers (`questions`): what it is
//!   for, who reads it, which systems hold the data, what it must answer, what stays with the team. An AI asks the
//!   person, the page asks them after New space, and the answers are kept (`Said`) and used by every step after.
//! - **Then keep recommending.** After each save, at most three next steps (`steps`), ranked: what is off, why it
//!   matters, the question to ask the person when one is needed, and the exact call that does it. A person may say Not
//!   now, and that step stays quiet.
//!
//! All of it is Lorefile's own checks, ranking and words: no model, no other MCP, no warehouse is ever called. Nothing is
//! moved, made or taken out by a step: each is a suggestion somebody says yes to. A step never names a private
//! definition, nor a space its caller can't open; that a space is marked internal is said only to the workspace's owner.
//!
//! The answers and the Not nows are the workspace's, beside its other lists (`.lorefile/workspace-advice.json`), so the
//! YAML and its format stay as they are, and a workspace in a bucket carries them.

use crate::ontology::Ontology;
use crate::private::{Kind, PrivateSet};
use crate::schema::TypeDef;
use crate::validate::{live, Diag};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// At most this many steps after a save.
pub const STEPS: usize = 3;
/// A space with fewer entities of its own than this is new: its questions are asked first.
pub const NEW_BELOW: usize = 3;
/// An answer's length, and how many steps a space keeps set aside.
const ANSWER_MAX: usize = 600;
const SET_ASIDE_MAX: usize = 300;
/// The most definitions a step names in its words, and in its call.
const NAMED: usize = 3;
const IN_CALL: usize = 40;
/// How many ops with something left to fill in a call writes out.
const TO_FILL: usize = 4;

/// The five questions: id, what to ask, ready answers, and why it is asked.
const QUESTIONS: [(&str, &str, &[&str], &str); 5] = [
    ("purpose", "What is this space for?", &["One customer's data and numbers", "Our own business, for our team only", "A shared base that several spaces build on"], "says what belongs here and what belongs in another space"),
    ("readers", "Who will read it?", &["Only our team", "The customer, or their AI", "Both"], "whatever is saved here, everybody who reads it can see"),
    ("systems", "Which systems hold the data?", &["A warehouse (BigQuery, Snowflake, Postgres…)", "Google Sheets or files", "An app, or another MCP", "Nothing yet"], "each becomes a source, and each entity is connected to its table or sheet"),
    ("questions", "Which three questions must it answer?", &["What did we spend last week, by channel?", "How is revenue doing against last month?", "Let the AI suggest three from the data"], "decides which numbers and links to define first"),
    ("internal", "What must stay with your team, and out of this space?", &["Contacts and call notes", "Approvals, pricing and contracts", "Nothing: all of it may be read"], "those go to a space your team keeps for itself, which no customer key reads"),
];

/// The questions a new space asks, with their ready answers.
pub fn questions() -> Json {
    unanswered(&Said::default())
}

/// The questions nobody has answered yet.
pub fn unanswered(said: &Said) -> Json {
    Json::Array(QUESTIONS.iter().filter(|(id, ..)| !said.answers.contains_key(*id)).map(|(id, ask, options, why)| json!({ "id": id, "ask": ask, "options": options, "why": why })).collect())
}

/// `unanswered`, with the space of the business's own named where what stays inside goes, when the caller opens one: so
/// nobody makes a second one. The mark `internal` is told to the workspace's owner, or their own AI, alone.
pub fn unanswered_in(a: &Around) -> Json {
    let mut left = unanswered(&a.said);
    let own = a.others.iter().filter(|p| (p.marked && a.owner) || looks_own(p)).max_by_key(|p| (p.marked && a.owner, std::cmp::Reverse(p.id.clone())));
    if let (Some(p), Some(q)) = (own, left.as_array_mut().and_then(|l| l.iter_mut().find(|q| q["id"] == "internal"))) {
        q["why"] = json!(format!("those go to {}, {}", p.id, if p.marked && a.owner { "which is internal: no customer key ever reads it" } else { "where your own notes are kept" }));
    }
    left
}

/// The questions answered, as they were asked, for the page.
pub fn answered(said: &Said) -> Json {
    Json::Array(QUESTIONS.iter().filter_map(|(id, ask, options, _)| said.answers.get(*id).map(|a| json!({ "id": id, "ask": ask, "options": options, "answer": a.text, "by": a.by, "at": a.at }))).collect())
}

/// The steps set aside, each in a few words, so a person can bring one back. A definition that is gone, or private now, is
/// left out.
#[cfg(feature = "serve")]
pub fn set_aside(ont: &Ontology, said: &Said) -> Json {
    let set = PrivateSet::of(ont);
    let known = |n: &str| ont.sources.contains_key(n) || ont.types.contains_key(n) && !set.is_private(Kind::Entity, n);
    Json::Array(
        said.not_now
            .iter()
            .filter_map(|(k, a)| {
                let (kind, name) = k.split_once(':')?;
                if !name.is_empty() && !known(name) {
                    return None;
                }
                let words = match kind {
                    "belongs_elsewhere" | "customer_elsewhere" => format!("Move {} to another space", name),
                    "ask_first" => "Say what this space is for".into(),
                    "notes_as_sources" => format!("Make sources of what {} says", name),
                    "mark_internal" => "Mark this space internal".into(),
                    "make_internal" => "Make an internal space".into(),
                    "connect_tables" if name.is_empty() => "Add the systems you named as sources".into(),
                    "connect_tables" => format!("Connect {} to its table", name),
                    "leftover_audit" => format!("Take {} out", name),
                    "keep_inside" => "Save what stays with your team in your own space".into(),
                    "rows_of_another" => format!("Put what {} says in rows of another entity", name),
                    "no_key" => format!("Give {} a key", name),
                    "maybe_one" => format!("Decide whether {} is said twice", name),
                    "shared_shape" => format!("Link {} to a shared shape", name),
                    "typed_results" => format!("Read {} from where it comes from", name),
                    "questions" => "Define the numbers people ask for".into(),
                    _ => "Leave the customer's name out of the names".into(),
                };
                Some(json!({ "id": k, "words": words, "by": a.by, "at": a.at }))
            })
            .collect(),
    )
}

/// One answer, who gave it and when.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub text: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
}

/// What people said about one space.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Said {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<String, Answer>,
    /// Steps set aside: `kind:Name`, and who said so.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub not_now: BTreeMap<String, Answer>,
}

impl Said {
    fn has(&self, question: &str, words: &[&str]) -> bool {
        let t = self.answers.get(question).map(|a| a.text.to_lowercase()).unwrap_or_default();
        words.iter().any(|w| t.contains(w))
    }

    /// The customer reads it, as somebody said.
    pub fn customer_reads(&self) -> bool {
        self.has("readers", &["customer", "client", "both"]) && !self.has("readers", &["no customer", "not the customer", "never the customer"])
    }

    /// It is the business's own, as somebody said.
    pub fn own_business(&self) -> bool {
        self.has("purpose", &["our own", "internal", "our team only"])
    }

    fn aside(&self, kind: &str, name: &str) -> bool {
        self.not_now.contains_key(&format!("{}:{}", kind, name))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    spaces: BTreeMap<String, Said>,
}

#[cfg(feature = "serve")]
const RECORD: &str = "advice.json";

#[cfg(feature = "serve")]
fn kept(root: &Path) -> Result<(Kept, Option<String>), String> {
    use crate::structure::records::{Folder, Records};
    match Folder::new(root).read(RECORD)? {
        None => Ok((Kept::default(), None)),
        Some((t, v)) => serde_json::from_str(&t).map(|k| (k, Some(v))).map_err(|e| format!("what was said about these spaces can't be read (.lorefile/workspace-advice.json: {})", e)),
    }
}

/// What people said about a space; nothing when nobody said anything, or the file can't be read (advice never stops a save).
pub fn said(root: &Path, space: &str) -> Said {
    #[cfg(feature = "serve")]
    {
        kept(root).ok().and_then(|(mut k, _)| k.spaces.remove(space)).unwrap_or_default()
    }
    #[cfg(not(feature = "serve"))]
    {
        let _ = (root, space);
        Said::default()
    }
}

/// What people said about every space of the workspace.
fn all_said(root: &Path) -> BTreeMap<String, Said> {
    #[cfg(feature = "serve")]
    {
        kept(root).map(|(k, _)| k.spaces).unwrap_or_default()
    }
    #[cfg(not(feature = "serve"))]
    {
        let _ = root;
        BTreeMap::new()
    }
}

/// Change what is kept about one space, over what is there: read again when somebody else wrote meanwhile.
#[cfg(feature = "serve")]
fn change(root: &Path, space: &str, f: &dyn Fn(&mut Said)) -> Result<Said, String> {
    use crate::structure::records::{Folder, Records, Swap};
    for _ in 0..8 {
        let (mut k, was) = kept(root)?;
        let s = k.spaces.entry(space.to_string()).or_default();
        let before = s.clone();
        f(s);
        let now = s.clone();
        if now == before {
            return Ok(now);
        }
        if now == Said::default() {
            k.spaces.remove(space);
        }
        let text = serde_json::to_string_pretty(&k).map_err(|e| e.to_string())? + "\n";
        match Folder::new(root).write(RECORD, &text, was.as_deref()) {
            Ok(_) => return Ok(now),
            Err(Swap::Moved) => continue,
            Err(Swap::Failed(e)) => return Err(e),
        }
    }
    Err("somebody else is changing this: try again".into())
}

#[cfg(not(feature = "serve"))]
fn change(_: &Path, _: &str, _: &dyn Fn(&mut Said)) -> Result<Said, String> {
    Err("this build of Lorefile keeps no answers: say what the space is for in its description (describe_space)".into())
}

/// A new space starts with nothing said about it, whatever an older one of the same id had.
pub fn forget(root: &Path, space: &str) {
    #[cfg(feature = "serve")]
    if kept(root).is_ok_and(|(k, _)| k.spaces.contains_key(space)) {
        let _ = change(root, space, &|s| *s = Said::default());
    }
    #[cfg(not(feature = "serve"))]
    let _ = (root, space);
}

/// The answers a person gave, read and checked: `{purpose: "…", questions: ["…", "…"]}`.
pub fn read_answers(v: &Json) -> Result<Vec<(String, String)>, String> {
    let ids: Vec<&str> = QUESTIONS.iter().map(|q| q.0).collect();
    let Some(m) = v.as_object().filter(|m| !m.is_empty()) else { return Err(format!("setup_answers needs `answers`: what the person said, by question: {{{}}}, any of them", ids.join(", "))) };
    let mut out = Vec::new();
    for (k, v) in m {
        if !ids.contains(&k.as_str()) {
            return Err(format!("setup_answers has no question `{}`: its questions are {}", k, ids.join(", ")));
        }
        let text = match v {
            Json::String(s) => s.clone(),
            Json::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; "),
            Json::Null => String::new(),
            _ => return Err(format!("`{}` is what the person said, as text (or a list of texts)", k)),
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > ANSWER_MAX {
            return Err(format!("`{}` is at most {} characters: say it shorter", k, ANSWER_MAX));
        }
        if text.chars().any(crate::ontology::invisible) {
            return Err(format!("`{}` holds a character that doesn't show", k));
        }
        if let Some(why) = crate::site::note_secret(&text) {
            return Err(format!("`{}` looks like it holds a secret ({}): Lorefile never keeps one", k, why));
        }
        out.push((k.clone(), text));
    }
    Ok(out)
}

/// Keep what a person answered. An empty answer takes that one out.
pub fn answer(root: &Path, space: &str, answers: &[(String, String)], by: &str) -> Result<Said, String> {
    let at = crate::proposals::now();
    change(root, space, &|s| {
        for (k, t) in answers {
            if t.is_empty() {
                s.answers.remove(k);
            } else if s.answers.get(k).is_none_or(|a| a.text != *t) {
                s.answers.insert(k.clone(), Answer { text: t.clone(), by: by.to_string(), at: at.clone() });
            }
        }
    })
}

/// Set a step aside for this space (`kind:Name,Name`), or bring it back.
pub fn not_now(root: &Path, space: &str, id: &str, back: bool, by: &str) -> Result<Said, String> {
    let (kind, names) = id.split_once(':').unwrap_or((id, ""));
    if !KINDS.contains(&kind) || id.len() > 4000 || names.chars().any(crate::ontology::invisible) {
        return Err("no step is called that: send the `id` a next step gave".into());
    }
    let keys: Vec<String> = names.split(',').map(|n| format!("{}:{}", kind, n.trim())).collect();
    let at = crate::proposals::now();
    change(root, space, &|s| {
        for k in &keys {
            if back {
                s.not_now.remove(k);
            } else {
                s.not_now.insert(k.clone(), Answer { text: String::new(), by: by.to_string(), at: at.clone() });
            }
        }
        while s.not_now.len() > SET_ASIDE_MAX {
            let Some(oldest) = s.not_now.iter().min_by(|a, b| a.1.at.cmp(&b.1.at)).map(|(k, _)| k.clone()) else { break };
            s.not_now.remove(&oldest);
        }
    })
}

/// A row of `t` for the caller to fill: its key, which is theirs to choose (small models asked the person for it), and
/// each field with what it holds in words.
fn row_to_fill(t: &TypeDef, who: &str) -> Json {
    let key = t.key_property().unwrap_or_default();
    let set: Map<String, Json> = t.own_properties().filter(|(f, _)| **f != key).take(6).map(|(f, p)| (f.clone(), json!(format!("<{}>", p.normalize().description.trim().trim_end_matches('.').to_lowercase())))).collect();
    json!({ "op": "set_row", "type": t.name, "key": format!("<an id you make up, such as {}-1>", if who.is_empty() { "ana-ruiz".to_string() } else { who.replace(' ', "-") }), "set": set })
}

/// Every kind of step.
pub const KINDS: [&str; 16] = ["keep_inside", "rows_of_another", "belongs_elsewhere", "customer_elsewhere", "ask_first", "notes_as_sources", "mark_internal", "connect_tables", "leftover_audit", "no_key", "maybe_one", "shared_shape", "typed_results", "questions", "name_repeated", "make_internal"];

/// Another space of the workspace this caller opens.
#[derive(Clone, Default)]
pub struct Place {
    pub id: String,
    pub loaded: Option<Arc<crate::spaces::Loaded>>,
    /// Marked internal in the workspace's list: used to choose, said only to the owner.
    pub marked: bool,
    /// Somebody said it is the business's own.
    pub said_own: bool,
}

impl Place {
    /// Whether something in the space names one of these words: a row, a decision, or a file the caller's own branch of
    /// it changed.
    fn names(&self, about: &BTreeSet<String>, draft: Option<&(PathBuf, String)>) -> bool {
        let Some(l) = self.loaded.as_ref() else { return false };
        let has = |text: &str| words(text).iter().any(|w| about.contains(w));
        let row = |r: &IndexMap<String, serde_yaml::Value>| r.values().any(|v| has(&crate::ontology::yaml_words(v)));
        if l.ont.types.values().any(|t| t.instances.iter().any(row)) || crate::decisions::all(&l.ont).iter().any(|d| has(&d.statement)) {
            return true;
        }
        let Some((root, id)) = draft else { return false };
        let theirs = crate::branch::Repo::of(&l.dir, root).ok().flatten().and_then(|r| crate::branch::draft(&r, id).ok().flatten());
        theirs.is_some_and(|d| d.pending().values().any(|t| has(t)))
    }
}

/// What is around a space, for one caller.
#[derive(Clone, Default)]
pub struct Around {
    pub id: String,
    pub said: Said,
    /// This space is marked internal.
    pub marked: bool,
    /// Some space here builds on it: a shape with no table is what a base is for.
    pub is_base: bool,
    pub others: Vec<Place>,
    /// The caller is the workspace's owner, or their own AI.
    pub owner: bool,
    /// The caller may make a space at once.
    pub may_make: bool,
    /// The caller's own branch, whose saves nobody published count as said too: where the spaces are, and its id.
    pub draft: Option<(PathBuf, String)>,
}

/// One next step.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: String,
    pub kind: &'static str,
    pub rank: u32,
    pub title: String,
    pub why: String,
    pub ask: Option<String>,
    /// The exact call: `{tool, args}`.
    pub call: Json,
    /// What the page does: `{label, go}` or `{label, post: {path, body}}`.
    pub act: Json,
}

impl Step {
    /// As an AI reads it.
    pub fn json(&self) -> Json {
        let mut j = json!({ "id": self.id, "title": self.title, "why": self.why });
        if let Some(a) = &self.ask {
            j["ask"] = json!(a);
        }
        j["call"] = self.call.clone();
        j
    }

    /// As the page reads it.
    pub fn page(&self) -> Json {
        let mut j = self.json();
        j["kind"] = json!(self.kind);
        // where the words are to an AI in a chat, the page has its own
        if let Some(w) = self.act["why"].as_str() {
            j["why"] = json!(w);
        }
        j["do"] = self.act.clone();
        j
    }
}

/// Words a space's id may hold that say nothing of whose it is.
const PLAIN: &[&str] = &["client", "customer", "brand", "account", "space", "ontology", "data", "base", "shared", "common", "core", "own", "our", "the", "and", "main", "new", "test", "demo", "internal", "ops", "operation", "team", "company", "business", "agency", "group", "inc", "llc", "ltd", "co", "hq", "marketing", "sale", "finance", "store", "shop", "app", "web", "us", "uk", "eu", "prod", "dev", "staging"];
/// Words in a space's id or description that say it is the business's own.
const OWN_ID: &[&str] = &["internal", "ops", "operation", "own", "hq", "team", "agency", "backoffice", "admin"];
const OWN_WORDS: &[&str] = &["internal", "our own", "our team", "own side", "own business", "never shown to", "no customer"];

/// The last word of an entity that is the business's own notes and work, and words that say so anywhere in a name.
const CONTEXT_LAST: &[&str] = &["contact", "note", "message", "email", "call", "meeting", "conversation", "thread", "correspondence", "approval", "roadblock", "blocker", "renewal", "stakeholder", "escalation", "kickoff", "handover", "handoff", "onboarding"];
const CONTEXT_ANY: &[&str] = &["onboarding", "approval", "roadblock", "renewal", "stakeholder", "escalation"];

fn words(s: &str) -> Vec<String> {
    crate::source_notes::words(s)
}

/// The words of a space's id and name that say whose it is.
fn own_words(id: &str, name: &str) -> BTreeSet<String> {
    words(id).into_iter().chain(words(name)).filter(|w| w.chars().count() >= 3 && !PLAIN.contains(&w.as_str()) && w.chars().any(char::is_alphabetic)).collect()
}

/// Whether what anybody who opens it reads says the space is the business's own.
fn looks_own(p: &Place) -> bool {
    p.said_own || words(&p.id).iter().any(|w| OWN_ID.contains(&w.as_str())) || p.loaded.as_ref().is_some_and(|l| says_own(&l.ont.manifest.description))
}

fn says_own(text: &str) -> bool {
    let t = text.to_lowercase();
    OWN_WORDS.iter().any(|w| t.contains(w))
}

/// Notes and work of the business's own, by its name.
fn context_name(name: &str) -> bool {
    let ws = words(name);
    ws.last().is_some_and(|w| CONTEXT_LAST.contains(&w.as_str())) || ws.iter().any(|w| CONTEXT_ANY.contains(&w.as_str()))
}

fn ticked(names: &[&str]) -> String {
    let shown: Vec<String> = names.iter().take(NAMED).map(|n| n.to_string()).collect();
    match (shown.len(), names.len().saturating_sub(NAMED)) {
        (0, _) => String::new(),
        (1, 0) => shown[0].clone(),
        (n, 0) => format!("{} and {}", shown[..n - 1].join(", "), shown[n - 1]),
        (_, more) => format!("{} and {} more", shown.join(", "), more),
    }
}

/// `patch` for ops the AI still fills in, the same for each of `names`: a few written out, the rest named beside them, so
/// twenty near copies never push what a save found out of its answer.
fn patch_like(space: &str, ops: Vec<Json>, names: &[&str]) -> Json {
    let shown = if ops.len() > TO_FILL + 1 { TO_FILL } else { ops.len() };
    let rest: Vec<&str> = names.iter().take(IN_CALL).skip(shown).copied().collect();
    let mut call = patch(space, ops.into_iter().take(shown).collect());
    if !rest.is_empty() {
        call["and"] = json!(format!("the same for {}", rest.join(", ")));
    }
    call
}

fn patch(space: &str, ops: Vec<Json>) -> Json {
    let mut args = json!({ "space": space });
    if ops.len() == 1 {
        for (k, v) in ops[0].as_object().into_iter().flatten() {
            args[k.as_str()] = v.clone();
        }
    } else {
        args["ops"] = Json::Array(ops);
    }
    json!({ "tool": "propose_patch", "args": args })
}

fn go(label: &str, to: String) -> Json {
    json!({ "label": label, "go": to })
}

fn entity_page(name: &str) -> String {
    format!("#entities/{}", encoded(name))
}

/// A name as a page address holds it.
fn encoded(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn is_are(n: usize) -> &'static str {
    if n == 1 {
        "is"
    } else {
        "are"
    }
}

/// Whether a space is new: fewer entities of its own, in use, than `NEW_BELOW`.
pub fn is_new(ont: &Ontology) -> bool {
    ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/")).take(NEW_BELOW).count() < NEW_BELOW
}

/// Whether a space still asks its first questions: a new one, unless anybody can read that it is the business's own, whose
/// purpose and readers are known. An AI that only looks around there is not sent to ask about it.
pub fn asks(ont: &Ontology, a: &Around) -> bool {
    is_new(ont) && !plainly_own(ont, a)
}

/// Whether a space says itself that it is the business's own (or is marked so, told to its owner's AI only).
fn plainly_own(ont: &Ontology, a: &Around) -> bool {
    (a.marked && a.owner) || a.said.own_business() || looks_own(&Place { id: a.id.clone(), ..Default::default() }) || says_own(&ont.manifest.description)
}

/// The questions nobody answered, as `summary` says them; `None` when all are.
pub fn ask_lines(a: &Around) -> Option<String> {
    let left = unanswered_in(a);
    let left = left.as_array().filter(|l| !l.is_empty())?;
    let lines: Vec<String> = left.iter().map(|q| format!("- `{}`: {} ({})", q["id"].as_str().unwrap_or(""), q["ask"].as_str().unwrap_or(""), q["options"].as_array().into_iter().flatten().filter_map(|o| o.as_str()).collect::<Vec<_>>().join(" · "))).collect();
    Some(format!("Next to nothing is saved here yet. If the user wants this space set up, ask them these first, in one message (say what you know already and let them correct it), then keep what they say with propose_patch {{op: \"setup_answers\", answers: {{…}}}}:\n{}", lines.join("\n")))
}

/// The steps in words, for an AI that reads an answer's note and not its lists: the ones it can do now, else what to
/// ask first. Nothing left to do is `None`.
pub fn next_words(steps: &[Json]) -> Option<String> {
    let title = |s: &Json| {
        let mut low = s["title"].as_str().unwrap_or("").chars();
        low.next().map(|c| c.to_lowercase().collect::<String>() + low.as_str())
    };
    let first = title(steps.first()?)?;
    let now: Vec<String> = steps.iter().filter(|s| s["ask"].as_str().is_none()).filter_map(title).collect();
    Some(match now.as_slice() {
        [] => format!("next, ask the user what `next_steps` says ({})", first),
        [one] => format!("not done yet, and it needs no answer from the user: {}. Send the call in `next_steps` now", one),
        more => format!("not done yet, and they need no answer from the user: {}. Send their calls in `next_steps` now, one after the other", more.join("; ")),
    })
}

/// What is around `space`: the spaces `opens` says the caller may open, as they are loaded. One that may be the
/// business's own is loaded when it isn't yet (two at most), so a name that is already there is found.
pub fn around(reg: &std::sync::Mutex<crate::spaces::Registry>, space: &str, opens: &dyn Fn(&str) -> bool) -> Option<Around> {
    let lock = || reg.lock().unwrap_or_else(|e| e.into_inner());
    let (root, ids, mut is_base) = {
        let r = lock();
        if r.info(space).is_none_or(|s| s.builtin) {
            return None;
        }
        let ids: Vec<String> = if r.single { Vec::new() } else { r.user_spaces().iter().map(|s| s.id.clone()).filter(|id| id != space).collect() };
        (r.root.clone(), ids, false)
    };
    #[cfg(feature = "serve")]
    let (marks, archived): (HashSet<String>, HashSet<String>) = match crate::space_list::read(&root) {
        Ok(l) => (l.internal().cloned().collect(), l.archived().map(|(id, _)| id.clone()).collect()),
        // the list can't be read: nothing is said of any other space
        Err(_) => return Some(Around { id: space.to_string(), said: said(&root, space), ..Default::default() }),
    };
    #[cfg(not(feature = "serve"))]
    let (marks, archived): (HashSet<String>, HashSet<String>) = Default::default();
    let everything = all_said(&root);
    let mut others: Vec<Place> = Vec::new();
    for id in ids.into_iter().filter(|id| !archived.contains(id)) {
        let loaded = lock().kept(&id);
        is_base |= loaded.as_ref().is_some_and(|l| l.ont.manifest.uses.iter().any(|u| u.space.as_deref().map(str::trim) == Some(space)));
        if opens(&id) {
            others.push(Place { marked: marks.contains(&id), said_own: everything.get(&id).is_some_and(Said::own_business), id, loaded });
        }
    }
    for p in others.iter_mut().filter(|p| p.loaded.is_none() && (p.marked || looks_own(p))).take(2) {
        p.loaded = lock().get(&p.id).ok();
    }
    Some(Around { id: space.to_string(), said: everything.get(space).cloned().unwrap_or_default(), marked: marks.contains(space), is_base, others, ..Default::default() })
}

/// What a caller may be told to do next in a space, best first; the ones set aside are left out. `diags`: the check of the
/// space as it is after the save. `touched`: the entities the save wrote, which come first.
pub fn steps(ont: &Ontology, diags: &[Diag], around: &Around, touched: &[String]) -> Vec<Step> {
    let set = PrivateSet::of(ont);
    // only the space's own, in use and never private: a step names nothing its caller may not read
    let own: Vec<&TypeDef> = ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/") && !set.is_private(Kind::Entity, &t.name)).collect();
    let mut s = Steps { ont, around, touched, own, out: Vec::new() };
    s.where_it_belongs();
    s.rows_of_another();
    s.keep_inside();
    s.ask_first();
    s.notes(diags);
    s.tables();
    s.keys(diags);
    s.stand_ins();
    s.twice(diags);
    s.shapes();
    s.typed_in();
    s.answers_wanted();
    s.names();
    let mut out = s.out;
    for x in out.iter_mut() {
        let names = x.id.split_once(':').map(|(_, n)| n).unwrap_or("");
        if names.split(',').any(|n| touched.iter().any(|t| t == n)) {
            x.rank += 8;
        } else if !touched.is_empty() && ["connect_tables", "no_key", "maybe_one", "shared_shape", "typed_results"].contains(&x.kind) {
            // after a save, what was like this before it waits behind what the save is about
            x.rank = x.rank.saturating_sub(24);
        }
    }
    out.sort_by(|a, b| b.rank.cmp(&a.rank).then_with(|| a.id.cmp(&b.id)));
    out
}

struct Steps<'a> {
    ont: &'a Ontology,
    around: &'a Around,
    touched: &'a [String],
    own: Vec<&'a TypeDef>,
    out: Vec<Step>,
}

impl<'a> Steps<'a> {
    fn space(&self) -> &str {
        &self.around.id
    }

    /// The names of a step nobody set aside.
    fn left<'n>(&self, kind: &str, names: Vec<&'n str>) -> Vec<&'n str> {
        names.into_iter().filter(|n| !self.around.said.aside(kind, n)).collect()
    }

    /// Of those, the ones the save wrote, when it wrote any: a step after a save is about that save.
    fn in_hand<'n>(&self, names: Vec<&'n str>) -> Vec<&'n str> {
        let wrote: Vec<&str> = names.iter().copied().filter(|n| self.touched.iter().any(|t| t == n)).collect();
        if wrote.is_empty() { names } else { wrote }
    }

    fn quiet(&self, kind: &str) -> bool {
        self.around.said.aside(kind, "")
    }

    #[allow(clippy::too_many_arguments)] // the parts of one step, each named by the struct it fills
    fn add(&mut self, kind: &'static str, names: &[&str], rank: u32, title: String, why: String, ask: Option<String>, call: Json, act: Json) {
        self.out.push(Step { id: format!("{}:{}", kind, names.iter().take(IN_CALL).copied().collect::<Vec<_>>().join(",")), kind, rank, title, why, ask, call, act });
    }

    /// Item 7: the business's own notes in a customer's space, and one customer's tables in somebody else's.
    fn where_it_belongs(&mut self) {
        let a = self.around;
        let here_own = a.marked || a.said.own_business() || looks_own(&Place { id: a.id.clone(), ..Default::default() }) || says_own(&self.ont.manifest.description);
        if !here_own {
            // more words when somebody said what must stay inside
            let also: Vec<String> = a.said.answers.get("internal").map(|x| words(&x.text)).unwrap_or_default();
            let notes: Vec<&TypeDef> = self.own.iter().copied().filter(|t| t.source.is_none() && t.sample.is_none()).filter(|t| context_name(&t.name) || words(&t.name).last().is_some_and(|w| w.len() > 4 && also.contains(w) && !["nothing", "customer", "client"].contains(&w.as_str()))).collect();
            self.point_to_our_space(&notes);
        }
        self.point_to_its_customer();
    }

    /// In the business's own space, one customer's notes made an entity of their own beside the entity that keeps such
    /// notes: they are rows of that one. Said of what the save itself added, while it can still be sent again.
    fn rows_of_another(&mut self) {
        if !plainly_own(self.ont, self.around) {
            return;
        }
        let last = |t: &TypeDef| words(&t.name).last().cloned().unwrap_or_default();
        let bare = |t: &TypeDef| t.source.is_none() && t.sample.is_none() && t.instances.is_empty() && t.parent.is_none() && t.own_properties().count() <= 1;
        let keeps: Vec<&TypeDef> = self.own.iter().copied().filter(|t| context_name(&t.name) && t.key_property().is_some() && t.own_properties().count() > 1).collect();
        let found: Vec<(&TypeDef, &TypeDef)> = self.own.iter().copied().filter(|t| self.touched.contains(&t.name) && bare(t) && context_name(&t.name)).filter_map(|t| keeps.iter().find(|k| k.name != t.name && last(k) == last(t)).map(|k| (t, *k))).collect();
        let names = self.left("rows_of_another", found.iter().map(|(t, _)| t.name.as_str()).collect());
        let Some((_, to)) = found.iter().find(|(t, _)| names.first() == Some(&t.name.as_str())).copied() else { return };
        // each kind of note that is here gets its own rows: what was said, and who the people are
        let mut into: Vec<&TypeDef> = vec![to];
        into.extend(keeps.iter().copied().filter(|k| k.name != to.name && !names.contains(&k.name.as_str())).take(NAMED - 1));
        let call = json!({ "tool": "propose_patch", "args": { "space": self.space(), "replaces": "<this save's id>", "whole": true, "ops": into.iter().map(|t| row_to_fill(t, "")).collect::<Vec<_>>() } });
        let kept: Vec<&str> = into.iter().map(|t| t.name.as_str()).collect();
        self.add(
            "rows_of_another",
            &names,
            93,
            format!("Put what {} say{} in rows of {}", ticked(&names), if names.len() == 1 { "s" } else { "" }, ticked(&kept)),
            format!("{} {} here for this already, one row each time: an entity of its own for each customer can't be searched or listed with the others", ticked(&kept), is_are(kept.len())),
            None,
            call,
            go("Look at it", entity_page(names[0])),
        );
    }

    /// They said what must stay with the team, and the team's own space says nothing about this customer yet: an AI keeps
    /// it out of here, and then it is nowhere. Quiet once a row, a decision or a save of theirs there names the customer.
    fn keep_inside(&mut self) {
        let a = self.around;
        let Some(inside) = a.said.answers.get("internal").map(|x| x.text.trim()).filter(|t| !t.is_empty() && !t.to_lowercase().starts_with("nothing")) else { return };
        if a.is_base || self.quiet("keep_inside") || plainly_own(self.ont, a) {
            return;
        }
        let about = own_words(&a.id, "");
        let keeps = |p: &Place| -> Vec<TypeDef> {
            let Some(l) = p.loaded.as_ref() else { return Vec::new() };
            l.ont.types.values().filter(|t| live(t) && t.source.is_none() && context_name(&t.name) && t.key_property().is_some() && !l.private_set().is_private(Kind::Entity, &t.name)).cloned().collect()
        };
        let best = a.others.iter().filter(|p| looks_own(p) || (p.marked && a.owner)).map(|p| (p, keeps(p))).filter(|(_, k)| !k.is_empty()).max_by_key(|(p, _)| (p.marked, std::cmp::Reverse(p.id.clone())));
        let Some((to, kept)) = best else { return };
        if about.is_empty() || to.names(&about, a.draft.as_ref()) {
            return;
        }
        let who = about.iter().cloned().collect::<Vec<_>>().join(" ");
        let shown: Vec<&str> = kept.iter().map(|t| t.name.as_str()).take(NAMED).collect();
        let title = format!("Save in {} what stays with your team", to.id);
        let short: String = if inside.chars().count() > 160 { format!("{}…", inside.chars().take(160).collect::<String>().trim_end()) } else { inside.trim_end_matches('.').to_string() };
        let why = format!("They said this stays with the team: {}. {} says nothing about {} yet, and what isn't saved is gone when this chat ends. Write there what the user told you, as rows of {}; if they told you none of it, leave this", short, to.id, who, ticked(&shown));
        let ops: Vec<Json> = kept.iter().take(NAMED).map(|t| row_to_fill(t, &who)).collect();
        self.add("keep_inside", &[], 78, title, why, None, patch(&to.id, ops), json!({ "label": format!("Open {}", to.id), "space": to.id, "why": format!("You said this stays with your team: {}. {} says nothing about {} yet", short, to.id, who) }));
    }

    fn point_to_our_space(&mut self, notes: &[&TypeDef]) {
        let a = self.around;
        let names = self.left("belongs_elsewhere", notes.iter().map(|t| t.name.as_str()).collect());
        if names.is_empty() {
            return;
        }
        let holds = |p: &Place, n: &str| p.loaded.as_ref().is_some_and(|l| l.ont.types.get(n).is_some_and(|t| live(t) && !t.file.starts_with("uses/") && !l.private_set().is_private(Kind::Entity, n)));
        // the best place: the most of these already there, then one marked internal, then one that says it is our own
        let best = a.others.iter().filter(|p| p.marked || looks_own(p)).max_by_key(|p| (names.iter().filter(|n| holds(p, n)).count(), p.marked, std::cmp::Reverse(p.id.clone())));
        let readers = if a.said.customer_reads() { "The customer reads this space, so they would read these too" } else { "Whoever reads this space, a customer's key too, reads these" };
        let rank = if a.said.customer_reads() { 110 } else { 96 };
        let Some(to) = best else {
            // nowhere to put them yet: only where this is one customer's space among others, and only to who may make one
            if a.owner && a.may_make && (a.said.customer_reads() || a.others.len() >= 2) && !self.quiet("make_internal") {
                let call = json!({ "tool": "make_space", "args": { "name": "internal", "description": "Our own notes and work: contacts, call notes, approvals. No customer reads it.", "internal": true } });
                let act = go("Make an internal space", "#new-space".into());
                self.add("make_internal", &[], rank - 4, format!("Make a space of your own for {}", ticked(&names)), format!("{}, and no space here is only yours", readers), Some(format!("{} {} your team's own notes. Shall I make an internal space for them, which no customer key ever reads?", ticked(&names), is_are(names.len()))), call, act);
            }
            return;
        };
        let tell_own = looks_own(to) || (to.marked && a.owner);
        let (there, moves): (Vec<&str>, Vec<&str>) = names.iter().copied().partition(|n| holds(to, n));
        let id = to.id.clone();
        let is = if to.marked && a.owner { format!("{} is internal: no customer key ever reads it", id) } else { format!("{} is where your own notes are kept", id) };
        if !there.is_empty() {
            let n = there.len();
            // one move does it when every row fits what is there; else the rows are written out, for the caller to fit
            let one = to.loaded.as_ref().is_some_and(|l| there.iter().all(|x| rows_may_join(self.ont, &l.ont, x, false).is_ok()));
            let list: Vec<Json> = there.iter().take(IN_CALL).map(|n| json!({ "kind": "entity", "name": n })).collect();
            let (call, act) = if one {
                (patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": format!("{} already keeps {}, where no customer reads it", id, ticked(&there)) })]), json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } }))
            } else {
                (patch(&id, self.rows_for(&there, to)), go("Look at it", entity_page(there[0])))
            };
            self.add(
                "belongs_elsewhere",
                &there,
                rank + 2,
                format!("Add {} to {}, not here", ticked(&there), id),
                format!("{} already exist{} in {}: add the rows there. {}", ticked(&there), if n == 1 { "s" } else { "" }, id, readers),
                Some(format!("{} already {} {}. Shall I put {} there, and take {} out of {}?", id, if n == 1 { "has" } else { "have" }, ticked(&there), if n == 1 { "this" } else { "these" }, if n == 1 { "it" } else { "them" }, a.id)),
                call,
                act,
            );
        }
        if !moves.is_empty() && tell_own {
            let list: Vec<Json> = moves.iter().take(IN_CALL).map(|n| json!({ "kind": "entity", "name": n })).collect();
            self.add(
                "belongs_elsewhere",
                &moves,
                rank,
                format!("Move {} to {}", ticked(&moves), id),
                format!("{}. {}", readers, is),
                Some(format!("{} {} your team's own notes. Shall I move {} to {}?", ticked(&moves), is_are(moves.len()), if moves.len() == 1 { "it" } else { "them" }, id)),
                patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": "Our own notes, kept where no customer reads them" })]),
                json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } }),
            );
        }
    }

    /// The rows of entities that already exist in `to`, as the calls that add them there: with the fields it has, and
    /// never a masked value. A few rows are written out; more are the caller's to copy.
    fn rows_for(&self, names: &[&str], to: &Place) -> Vec<Json> {
        let mut ops = Vec::new();
        for n in names.iter().take(NAMED) {
            let (Some(t), Some(there)) = (self.ont.types.get(*n), to.loaded.as_ref().and_then(|l| l.ont.types.get(*n))) else { continue };
            let masked: HashSet<String> = t.masked_fields().iter().chain(there.masked_fields().iter()).map(|f| f.to_lowercase()).collect();
            let key = there.key_property();
            if t.instances.is_empty() || t.instances.len() > 5 || key.is_none() || !masked.is_empty() {
                ops.push(json!({ "op": "set_row", "type": n, "key": "<the row's key>", "set": { "<field>": "<each row's own values>" } }));
                continue;
            }
            let key = key.unwrap_or_default();
            for row in &t.instances {
                let mut fields = Map::new();
                for (f, v) in row.iter().filter(|(f, _)| f.as_str() != "decided" && !f.eq_ignore_ascii_case(&key)) {
                    if let Some((as_there, _)) = there.properties.iter().find(|(p, _)| p.eq_ignore_ascii_case(f)) {
                        fields.insert(as_there.clone(), serde_json::to_value(v).unwrap_or(Json::Null));
                    }
                }
                let k = row.iter().find(|(f, _)| f.eq_ignore_ascii_case(&key)).map(|(_, v)| crate::ontology::yaml_words(v)).unwrap_or_else(|| "<the row's key>".into());
                ops.push(json!({ "op": "set_row", "type": n, "key": k, "set": fields }));
            }
        }
        ops
    }

    /// A customer's tables beside somebody else's: an entity whose table, connection or name carries another space's word.
    fn point_to_its_customer(&mut self) {
        let a = self.around;
        let mine = own_words(&a.id, &self.ont.manifest.name);
        let mut seen: HashMap<String, usize> = HashMap::new();
        let theirs: Vec<(&Place, BTreeSet<String>)> = a.others.iter().filter(|p| !p.marked && !looks_own(p)).map(|p| (p, own_words(&p.id, p.loaded.as_ref().map(|l| l.ont.manifest.name.as_str()).unwrap_or("")))).collect();
        theirs.iter().flat_map(|(_, w)| w.iter()).for_each(|w| *seen.entry(w.clone()).or_default() += 1);
        for (p, ws) in &theirs {
            let ws: Vec<&String> = ws.iter().filter(|w| !mine.contains(*w) && seen.get(*w) == Some(&1)).collect();
            if ws.is_empty() {
                continue;
            }
            let has = |t: &str| words(t).iter().any(|w| ws.contains(&w));
            let found: Vec<&str> = self.own.iter().filter(|t| t.source.as_ref().is_some_and(|s| !s.table.trim().is_empty() && (has(&s.table) || (has(&s.connection) && has(&t.name)) || has(&t.name)))).map(|t| t.name.as_str()).collect();
            let found = self.left("customer_elsewhere", found);
            if found.is_empty() {
                continue;
            }
            let list: Vec<Json> = found.iter().take(IN_CALL).map(|n| json!({ "kind": "entity", "name": n })).collect();
            let (one, id) = (found.len() == 1, p.id.clone());
            self.add(
                "customer_elsewhere",
                &found,
                88,
                format!("Move {} to {}", ticked(&found), id),
                format!("{} {} tables named after {}, which has a space of its own here", if one { "It reads" } else { "They read" }, if one { "a" } else { "" }, ws[0]).replace("  ", " ").replace("a tables", "a table"),
                Some(format!("{} look{} like {}'s own. Shall I move {} to {}?", ticked(&found), if one { "s" } else { "" }, id, if one { "it" } else { "them" }, id)),
                patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": format!("These are {}'s own tables", id) })]),
                json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } }),
            );
        }
    }

    /// Nobody said what a new space is for: the questions first.
    fn ask_first(&mut self) {
        let a = self.around;
        if !a.said.answers.is_empty() || self.quiet("ask_first") || self.own.len() > 12 || a.is_base {
            // somebody said it is our own, and nothing marks it: a customer key could still be let in
            if a.owner && a.said.own_business() && !a.marked && !self.quiet("mark_internal") {
                let act = json!({ "label": "Mark it internal", "post": { "path": format!("/api/workspace/spaces/{}/internal", encoded(&a.id)), "body": { "on": true } } });
                self.add("mark_internal", &[], 84, format!("Mark {} internal", a.id), "You said it is for your team only, and nothing stops somebody giving a customer key to it yet".into(), Some(format!("Shall {} be marked internal, so no customer key can ever read it? You do it on the page: Settings › Workspace › Spaces", a.id)), json!({ "on_the_page": "Settings › Workspace › Spaces › Mark internal" }), act);
            }
            return;
        }
        // the business's own space, as anybody can read: what it is for and who reads it is known
        if plainly_own(self.ont, a) {
            return;
        }
        let asks: Vec<&str> = QUESTIONS.iter().map(|q| q.1).collect();
        self.add(
            "ask_first",
            &[],
            if self.own.len() < NEW_BELOW { 94 } else { 66 },
            format!("Ask what {} is for", a.id),
            "Nobody has said what this space is for, who reads it or where its data is, so the rest is a guess".into(),
            Some(asks.join(" ")),
            patch(self.space(), vec![json!({ "op": "setup_answers", "answers": QUESTIONS.iter().map(|q| (q.0.to_string(), json!("<what they say>"))).collect::<Map<_, _>>() })]),
            go("Answer five questions", "#setup".into()),
        );
    }

    /// Where data lives, saved as a note (W199, W173); once the sources say it all, the note can go.
    fn notes(&mut self, diags: &[Diag]) {
        let notes = crate::source_notes::all(self.ont);
        let owner: String = own_words(self.space(), "").into_iter().next().map(|w| format!("{}_", w)).unwrap_or_default();
        for n in notes.iter().filter(|n| !n.in_words && !self.around.said.aside("notes_as_sources", &n.entity)) {
            let missing = n.missing(self.ont);
            let name = [n.entity.as_str()];
            if n.covered {
                if self.around.said.aside("leftover_audit", &n.entity) {
                    continue;
                }
                self.add(
                    "leftover_audit",
                    &name,
                    62,
                    format!("Take {} out", n.entity),
                    format!("Your sources say where the data is now, and {} says it a second time, so the two can drift apart", n.entity),
                    Some(format!("Is there anything in {} that the sources don't say yet? If not, shall I take it out?", n.entity)),
                    patch(self.space(), vec![json!({ "op": "set_retired", "kind": "entity", "name": n.entity, "since": crate::proposals::now().get(..10).unwrap_or_default(), "why": "The sources say where the data is" })]),
                    go("Look at it", entity_page(&n.entity)),
                );
                continue;
            }
            let ops: Vec<Json> = if missing.is_empty() && !self.ont.sources.is_empty() {
                // the systems are here, and the tables it writes out are connected to nothing
                let from = if self.ont.sources.len() == 1 { self.ont.sources.keys().next().cloned().unwrap_or_default() } else { "<its source>".into() };
                n.tables.iter().take(IN_CALL).map(|t| json!({ "op": "set_source", "type": "<the entity its rows are>", "connection": from, "table": t })).collect()
            } else if missing.is_empty() {
                vec![json!({ "op": "add_source", "connection": "<a short name>", "kind": "<bigquery, google_sheets, …>", "status": "proposed" })]
            } else {
                missing.iter().map(|k| json!({ "op": "add_source", "connection": format!("{}{}", owner, k), "kind": k, "status": "proposed" })).collect()
            };
            let said = if missing.is_empty() { "where the data is".to_string() } else { missing.iter().map(|k| crate::changelist::system_words(k)).collect::<Vec<_>>().join(" and ") };
            self.add(
                "notes_as_sources",
                &name,
                90,
                format!("Make sources of what {} says", n.entity),
                format!("{} keeps {} as text, which nothing reads: with real sources, every entity can say which table it is", n.entity, said),
                Some(format!("Which tables or sheets {} {} hold, and what is in each?", if missing.len() > 1 { "do" } else { "does" }, said)),
                patch(self.space(), ops),
                go("Add sources", "#sources".into()),
            );
        }
        let words_of: Vec<&str> = notes.iter().filter(|n| n.in_words).map(|n| n.entity.as_str()).collect();
        let other: Vec<&str> = diags.iter().filter(|d| d.code == "W173").filter_map(|d| d.subject.as_ref()).map(|s| s.name.as_str()).filter(|n| self.own.iter().any(|t| t.name == **n)).collect();
        for e in self.left("connect_tables", words_of.into_iter().chain(other).collect()) {
            let table = notes.iter().find(|n| n.entity == e).and_then(|n| n.tables.first().cloned()).unwrap_or_else(|| "<the table>".into());
            let connection = self.ont.sources.keys().next().cloned().unwrap_or_else(|| "<its source>".into());
            self.add("connect_tables", &[e], 82, format!("Connect {} to its table", e), format!("{} says where its rows are in words, and nothing reads words", e), None, patch(self.space(), vec![json!({ "op": "set_source", "type": e, "connection": connection, "table": table })]), go("Connect it", entity_page(e)));
        }
    }

    /// Entities with no table, and sources nothing reads.
    fn tables(&mut self) {
        if self.around.is_base {
            return;
        }
        let parents: HashSet<&str> = self.ont.types.values().filter_map(|t| t.parent.as_deref()).collect();
        let notes: HashSet<String> = crate::source_notes::all(self.ont).into_iter().map(|n| n.entity).collect();
        let bare: Vec<&str> = self.own.iter().filter(|t| t.source.is_none() && t.sample.is_none() && t.rows_of.is_none() && !t.rows_are_kinds() && t.instances.is_empty() && !parents.contains(t.name.as_str()) && !notes.contains(&t.name) && !context_name(&t.name) && t.own_properties().count() >= 1).map(|t| t.name.as_str()).collect();
        let bare = self.in_hand(self.left("connect_tables", bare));
        let read: HashSet<&str> = self.ont.types.values().filter_map(|t| t.source.as_ref()).map(|s| s.connection.as_str()).chain(self.ont.types.values().flat_map(|t| t.copies.iter().map(|c| c.connection.as_str()))).chain(self.ont.metrics.values().filter_map(|m| m.source.as_ref()).map(|s| s.connection.as_str())).collect();
        let idle: Vec<&str> = self.ont.sources.iter().filter(|(k, s)| !s.file.starts_with("uses/") && !read.contains(k.as_str()) && !crate::mcp_source::is_mcp(s) && !s.kind.eq_ignore_ascii_case("website")).map(|(k, _)| k.as_str()).collect();
        let idle = self.left("connect_tables", idle);
        if self.systems_said(&bare) || self.named_in_words() {
            return;
        }
        let connection = idle.first().map(|s| s.to_string()).or_else(|| (self.ont.sources.len() == 1).then(|| self.ont.sources.keys().next().cloned()).flatten()).unwrap_or_else(|| "<its source>".into());
        let named_systems = self.around.said.answers.get("systems").is_some_and(|a| !a.text.to_lowercase().contains("nothing"));
        if !bare.is_empty() && (!self.ont.sources.is_empty() || named_systems || bare.len() >= 3) {
            let ops: Vec<Json> = bare.iter().take(IN_CALL).map(|n| json!({ "op": "set_source", "type": n, "connection": connection, "table": "<the table they name>" })).collect();
            let why = format!("Nothing says where {} rows are, so no question about {} can be answered", if bare.len() == 1 { "its" } else { "their" }, if bare.len() == 1 { "it" } else { "them" });
            self.add("connect_tables", &bare, 74, format!("Connect {} to {}", ticked(&bare), if bare.len() == 1 { "its table" } else { "their tables" }), why, Some(format!("Which table or sheet holds {}? If none does, I can write {} rows here instead.", ticked(&bare), if bare.len() == 1 { "its" } else { "their" })), patch_like(self.space(), ops, &bare), go(if bare.len() == 1 { "Connect it" } else { "Connect them" }, entity_page(bare[0])));
        } else if !idle.is_empty() {
            let ask = format!("Which tables or sheets of {} matter, and what is in each?", ticked(&idle));
            let kind = self.ont.sources.get(idle[0]).map(|s| s.kind.to_lowercase()).unwrap_or_default();
            let call = if crate::warehouse::DATABASES.contains(&kind.as_str()) {
                json!({ "tool": "learn_schema", "args": { "space": self.space(), "source": { "kind": kind, "connection": idle[0] }, "tables": [{ "name": "<a table>", "columns": [{ "name": "<a column>", "type": "<its type>" }] }] } })
            } else {
                patch(self.space(), vec![json!({ "op": "add_type", "name": "<what one row is>", "description": "<what one row is, in their words>" }), json!({ "op": "set_source", "type": "<that entity>", "connection": idle[0], "table": "<the tab or table they name>" })])
            };
            self.add("connect_tables", &idle, 72, format!("Add what {} {}", ticked(&idle), if idle.len() == 1 { "holds" } else { "hold" }), format!("{} {} here and no entity reads {}, so nothing can be asked of {} yet", ticked(&idle), is_are(idle.len()), if idle.len() == 1 { "it" } else { "them" }, if idle.len() == 1 { "it" } else { "them" }), Some(ask), call, go("Look at sources", "#sources".into()));
        }
    }

    /// They said which systems hold the data, and the space has no source at all: each one first.
    fn systems_said(&mut self, bare: &[&str]) -> bool {
        let Some(said) = self.around.said.answers.get("systems").map(|a| a.text.as_str()).filter(|_| self.ont.sources.is_empty() && !self.quiet("connect_tables")) else { return false };
        // the ready answer names three warehouses as examples, and says none
        let kinds = if said.contains('…') { Vec::new() } else { crate::source_notes::stores_in(said) };
        if kinds.is_empty() {
            return false;
        }
        let owner: String = own_words(self.space(), "").into_iter().next().map(|w| format!("{}_", w)).unwrap_or_default();
        let mut ops: Vec<Json> = kinds.iter().map(|k| json!({ "op": "add_source", "connection": format!("{}{}", owner, k), "kind": k, "description": "<what it holds, in the user's words>" })).collect();
        ops.extend(bare.iter().take(TO_FILL).map(|n| json!({ "op": "set_source", "type": n, "connection": "<its source>", "table": "<its table or tab>" })));
        let names: Vec<String> = kinds.iter().map(|k| crate::changelist::system_words(k)).collect();
        let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let why = "They said the data is there, and this space has no source: until it has, no entity can say which table it is. A source can be added while access still waits (`status: planned`)".to_string();
        self.add("connect_tables", &[], 86, format!("Add {} as {}", ticked(&names), if names.len() == 1 { "a source" } else { "sources" }), why, None, patch(self.space(), ops), go("Add sources", "#sources".into()));
        true
    }

    /// Tables a source's description (or the answer about systems) names and no entity reads: an AI that knew them wrote
    /// them down as words. A table's name is enough to connect it.
    fn named_in_words(&mut self) -> bool {
        let bound: HashSet<String> = self.ont.types.values().flat_map(|t| t.source.iter().map(|s| &s.table).chain(t.copies.iter().map(|c| &c.table))).map(|s| s.trim().to_lowercase()).chain(self.ont.metrics.values().filter_map(|m| m.source.as_ref()).map(|s| s.table.trim().to_lowercase())).collect();
        let free = |t: &String| !bound.iter().any(|b| *b == t.to_lowercase() || b.ends_with(&format!(".{}", t.to_lowercase())));
        let mut found: Vec<(String, String)> = Vec::new();
        for (name, s) in self.ont.sources.iter().filter(|(_, s)| !s.file.starts_with("uses/") && !crate::mcp_source::is_mcp(s) && !s.kind.eq_ignore_ascii_case("website")) {
            found.extend(crate::source_notes::tables_named(&s.description).into_iter().filter(free).map(|t| (name.clone(), t)));
        }
        let databases: Vec<&String> = self.ont.sources.iter().filter(|(_, s)| crate::warehouse::DATABASES.contains(&s.kind.to_lowercase().as_str())).map(|(k, _)| k).collect();
        if let ([one], Some(a)) = (databases.as_slice(), self.around.said.answers.get("systems")) {
            for t in crate::source_notes::tables_named(&a.text).into_iter().filter(|t| t.contains('.')).filter(free) {
                if !found.iter().any(|(_, x)| *x == t) {
                    found.push(((*one).clone(), t));
                }
            }
        }
        // an entity with no table whose description writes one out by the entity's own name (`BOOKINGS.APPOINTMENTS` on
        // Appointment), when one database here can hold it
        if let [one] = databases.as_slice() {
            for t in self.own.iter().filter(|t| t.source.is_none() && t.sample.is_none() && t.instances.is_empty()) {
                let named = crate::source_notes::tables_named(&t.description).into_iter().filter(|x| x.contains('.') && words(x.rsplit('.').next().unwrap_or(x)).last() == words(&t.name).last()).find(free);
                if let Some(x) = named.filter(|x| !found.iter().any(|(_, y)| y.eq_ignore_ascii_case(x))) {
                    found.push(((*one).clone(), x));
                }
            }
        }
        found.retain(|(s, _)| !self.around.said.aside("connect_tables", s));
        let Some((first, _)) = found.first().cloned() else { return false };
        let mut ops: Vec<Json> = Vec::new();
        // the entity a table was made for: by its name, by its own words about the table, else the only one that ends alike
        let open: Vec<&TypeDef> = self.own.iter().copied().filter(|t| t.source.is_none() && t.sample.is_none()).collect();
        let said: Vec<(&str, Vec<String>)> = open.iter().map(|t| (t.name.as_str(), crate::source_notes::tables_named(&t.description))).collect();
        let mut used: Vec<String> = Vec::new();
        for (source, table) in found.iter().take(TO_FILL) {
            let last = table.rsplit('.').next().unwrap_or(table);
            let plain: String = words(last).iter().map(|w| crate::changelist::capital(w)).collect();
            // a shape of a base goes by that name already: the space's own table is a kind of it
            let by_words = said.iter().filter(|(_, ts)| ts.iter().any(|x| x.eq_ignore_ascii_case(table) || x.eq_ignore_ascii_case(last))).map(|(n, _)| *n).collect::<Vec<_>>();
            let alike = open.iter().filter(|t| words(&t.name).last().is_some() && words(&t.name).last() == words(last).last()).map(|t| t.name.as_str()).collect::<Vec<_>>();
            let same = self.ont.types.values().find(|t| words(&t.name) == words(last)).or_else(|| match (by_words.as_slice(), alike.as_slice()) {
                ([one], _) | ([], [one]) => self.ont.types.get(*one),
                _ => None,
            });
            let same = same.filter(|t| !used.contains(&t.name));
            used.extend(same.map(|t| t.name.clone()));
            let (name, extends) = match same {
                None => (plain, None),
                // the entity is here and has no table yet
                Some(t) if !t.file.starts_with("uses/") && t.source.is_none() => {
                    ops.push(json!({ "op": "set_source", "type": t.name, "connection": source, "table": table }));
                    continue;
                }
                Some(t) => (format!("{}{}", if self.ont.sources.get(source).is_some_and(|s| s.kind.contains("sheet")) { "Sheet" } else { "Warehouse" }, t.name), Some(t.name.clone())),
            };
            let mut add = json!({ "op": "add_type", "name": name, "description": "<what one row is, in the user's words>" });
            if let Some(e) = extends {
                add["extends"] = json!(e);
            }
            ops.push(add);
            ops.push(json!({ "op": "set_source", "type": name, "connection": source, "table": table }));
        }
        let shown: Vec<&str> = found.iter().map(|(_, t)| t.as_str()).collect();
        let sources: Vec<&str> = found.iter().fold(Vec::new(), |mut l, (s, _)| {
            if !l.contains(&s.as_str()) {
                l.push(s.as_str());
            }
            l
        });
        let title = format!("Connect the {} {} {}", crate::review::plural(shown.len(), "table"), ticked(&sources), if sources.len() == 1 { "names" } else { "name" });
        let why = format!("{} {} written down as words, and nothing reads words. A table's name is enough to connect it: its key and columns can come later, also while access waits. Send the call as it is, with each description filled in", ticked(&shown), is_are(shown.len()));
        let mut call = patch(self.space(), ops);
        if shown.len() > TO_FILL {
            call["and"] = json!(format!("the same two ops for {}", shown.iter().skip(TO_FILL).take(IN_CALL).copied().collect::<Vec<_>>().join(", ")));
        }
        self.add("connect_tables", &sources, 86, title, why, None, call, go("Look at sources", format!("#sources/{}", encoded(&first))));
        true
    }

    /// Entities whose key is the stand-in `add_type` writes when nobody names one: a field no table is known to have.
    fn stand_ins(&mut self) {
        let found: Vec<(&str, String)> = self
            .own
            .iter()
            .filter_map(|t| {
                let b = t.source.as_ref().filter(|b| !b.table.trim().is_empty())?;
                let mut fields = t.own_properties();
                let (f, p) = fields.next().map(|(f, p)| (f, p.normalize()))?;
                (fields.next().is_none() && t.parent.is_none() && b.columns.is_empty() && p.key && p.description == format!("Identifier of one {}", t.name) && f.ends_with("_id")).then(|| (t.name.as_str(), b.table.trim().to_string()))
            })
            .collect();
        let names = self.in_hand(self.left("no_key", found.iter().map(|(n, _)| *n).collect()));
        let Some(first) = names.first().copied() else { return };
        let tables: Vec<&str> = found.iter().filter(|(n, _)| names.contains(n)).map(|(_, t)| t.as_str()).collect();
        let source = self.ont.types.get(first).and_then(|t| t.source.as_ref()).map(|s| s.connection.clone()).unwrap_or_default();
        let kind = self.ont.sources.get(&source).map(|s| s.kind.to_lowercase()).unwrap_or_default();
        let call = if crate::warehouse::DATABASES.contains(&kind.as_str()) {
            json!({ "tool": "learn_schema", "args": { "space": self.space(), "source": { "kind": kind, "connection": source }, "tables": [{ "name": tables.first(), "columns": [{ "name": "<a column>", "type": "<its type>" }] }] } })
        } else {
            patch(self.space(), vec![json!({ "op": "add_property", "type": first, "property": "<a column>", "description": "<what it holds>" })])
        };
        let one = names.len() == 1;
        self.add("no_key", &names, 64, format!("Get the columns of {}", ticked(&tables)), format!("Nobody has said which columns {} {}: the key {} is a stand-in, so no row can be told from another", if one { "it" } else { "they" }, if one { "has" } else { "have" }, if one { "written now" } else { "written on each now" }), Some(format!("What are the columns of {}, and which of them tell one row from another? A pasted list of names is enough.", ticked(&tables))), call, go("Look at it", entity_page(first)));
    }

    fn keys(&mut self, diags: &[Diag]) {
        let named: Vec<&str> = diags.iter().filter(|d| d.code == "W103" || d.code == "W171").filter_map(|d| d.subject.as_ref()).filter_map(|s| self.own.iter().find(|t| t.name == s.name).map(|t| t.name.as_str())).collect();
        let mut names: Vec<&str> = Vec::new();
        named.into_iter().for_each(|n| {
            if !names.contains(&n) {
                names.push(n)
            }
        });
        let names = self.in_hand(self.left("no_key", names));
        if names.is_empty() {
            return;
        }
        // a field that reads like the key is offered, never set
        let guess = |n: &str| -> Option<String> {
            let t = self.ont.types.get(n)?;
            let snake = words(n).join("_");
            t.own_properties().map(|(f, _)| f.clone()).find(|f| {
                let l = f.to_lowercase();
                l == "id" || l == format!("{}_id", snake) || words(n).last().is_some_and(|w| l == format!("{}_id", w))
            })
        };
        let ops: Vec<Json> = names.iter().take(IN_CALL).map(|n| json!({ "op": "set_key", "type": n, "key": [guess(n).unwrap_or_else(|| "<the field that names one row>".into())] })).collect();
        let ask = match (names.as_slice(), guess(names[0])) {
            ([one], Some(f)) => format!("Does {} tell one {} from another?", f, one),
            _ => format!("What tells one row from another in {}? One field, or a few together (a date and a campaign).", ticked(&names)),
        };
        self.add("no_key", &names, 58, format!("Give {} a key", ticked(&names)), "Without one, no row can be looked up, linked or counted once".into(), Some(ask), patch_like(self.space(), ops, &names), go("Choose a key", entity_page(names[0])));
    }

    /// Two that are probably one (W116).
    fn twice(&mut self, diags: &[Diag]) {
        let pairs: Vec<(String, String)> = diags.iter().filter(|d| d.code == "W116").filter_map(|d| d.pair.as_ref()).filter_map(|p| Some((p[0].strip_prefix("entity:")?.to_string(), p[1].strip_prefix("entity:")?.to_string()))).filter(|(x, y)| [x, y].iter().all(|n| self.own.iter().any(|t| t.name == **n))).collect();
        let more = pairs.len();
        for (b, a) in pairs.into_iter().filter(|(b, a)| !(self.around.said.aside("maybe_one", b) && self.around.said.aside("maybe_one", a))).take(1) {
            let call = patch(self.space(), vec![json!({ "op": "set_retired", "kind": "entity", "name": b, "since": crate::proposals::now().get(..10).unwrap_or_default(), "use": a, "why": format!("The same as {}", a) })]);
            let why = if more > 1 { format!("They share most of their fields or read the same rows; {} pairs here do", more) } else { "They share most of their fields, or read the same rows, so an answer may come from either".to_string() };
            self.add("maybe_one", &[a.as_str(), b.as_str()], 54, format!("Decide whether {} and {} are one", a, b), why, Some(format!("Are {} and {} the same thing? If so, which name do you keep?", a, b)), call, go("Look at both", entity_page(&b)));
        }
    }

    /// A shape of the shared base that an entity here fits, and nothing links them.
    fn shapes(&mut self) {
        let shapes: Vec<&TypeDef> = self.ont.types.values().filter(|t| live(t) && t.file.starts_with("uses/") && t.parent.is_none() && t.own_properties().count() >= 2).take(300).collect();
        if shapes.is_empty() {
            return;
        }
        let norm = crate::learn::normalize_header;
        let fields = |t: &TypeDef| -> HashSet<String> { t.own_properties().map(|(n, _)| norm(n)).collect() };
        let theirs: Vec<(&TypeDef, HashSet<String>, Vec<String>)> = shapes.iter().map(|t| (*t, fields(t), words(&t.name))).collect();
        let mine = own_words(self.space(), &self.ont.manifest.name);
        let mut found: Vec<(&str, &str, usize, usize)> = Vec::new();
        for t in self.own.iter().filter(|t| t.parent.is_none() && t.extends.is_none()).take(400) {
            if self.around.said.aside("shared_shape", &t.name) {
                continue;
            }
            let (f, w) = (fields(t), words(&t.name));
            let bare: Vec<&String> = w.iter().filter(|x| !mine.contains(*x)).collect();
            let best = theirs
                .iter()
                .filter(|(s, ..)| s.name != t.name)
                .map(|(s, sf, sw)| (*s, sf.len(), sf.iter().filter(|x| f.contains(*x)).count(), bare.iter().copied().eq(sw.iter())))
                .filter(|(_, n, same, named)| (*named && *same >= 1) || (*same >= 3 && same * 3 >= n * 2))
                .max_by_key(|(_, _, same, named)| (*named, *same));
            if let Some((s, n, same, _)) = best {
                found.push((t.name.as_str(), s.name.as_str(), same, n));
            }
        }
        if found.is_empty() {
            return;
        }
        let names: Vec<&str> = found.iter().map(|f| f.0).collect();
        let ops: Vec<Json> = found.iter().take(IN_CALL).map(|(n, s, ..)| json!({ "op": "set_kind_of", "type": n, "extends": s })).collect();
        let (n, s, same, of) = found[0];
        self.add("shared_shape", &names, 50, if found.len() == 1 { format!("Say {} is a kind of {}", n, s) } else { format!("Link {} to the shared shapes they fit", ticked(&names)) }, format!("{} has {} of {}'s {} fields: as a kind of it, it gets the shape's words, links and rules too", n, same, s, of), Some(format!("Is {} your own {}?", n, s)), patch(self.space(), ops), go("Look at it", entity_page(n)));
    }

    /// Results typed in as rows, where a source or another MCP gives them fresh.
    fn typed_in(&mut self) {
        let from: Option<(&String, bool)> = self.ont.sources.iter().find(|(_, s)| crate::mcp_source::is_mcp(s)).map(|(k, _)| (k, true)).or_else(|| self.ont.sources.keys().next().map(|k| (k, false)));
        let Some((from, mcp)) = from else { return };
        let typed = |t: &TypeDef| -> bool {
            if t.source.is_some() || t.rows_of.is_some() || t.instances.len() < 3 {
                return false;
            }
            let kind = |p: &crate::schema::PropertySpec| p.normalize().kind.to_lowercase();
            let numbers = t.own_properties().filter(|(_, p)| ["number", "integer", "float", "decimal", "money", "currency", "percent"].contains(&kind(p).as_str())).count();
            let when = t.own_properties().any(|(n, p)| kind(p).starts_with("date") || ["week", "month", "period", "quarter", "day", "date"].iter().any(|w| words(n).iter().any(|x| x == w)));
            numbers >= 2 && when
        };
        let names = self.in_hand(self.left("typed_results", self.own.iter().filter(|t| typed(t)).map(|t| t.name.as_str()).collect()));
        if names.is_empty() {
            return;
        }
        let ops: Vec<Json> = names.iter().take(IN_CALL).map(|n| if mcp { json!({ "op": "set_source", "type": n, "connection": from, "tool": "<the tool that gives them>" }) } else { json!({ "op": "set_source", "type": n, "connection": from, "table": "<the table they come from>" }) }).collect();
        self.add("typed_results", &names, 46, format!("Read {} from where {} from", ticked(&names), if names.len() == 1 { "it comes" } else { "they come" }), format!("The numbers were typed in, so they are already going out of date; {} can say where to read them each time", from), Some(format!("Where do the numbers in {} come from: {}, or somewhere else?", ticked(&names), from)), patch_like(self.space(), ops, &names), go("Look at it", entity_page(names[0])));
    }

    /// Tables are connected and nothing is defined to answer with.
    fn answers_wanted(&mut self) {
        let bound = self.own.iter().filter(|t| t.source.is_some()).count();
        if self.around.is_base || bound < 2 || !self.ont.metrics.is_empty() || !self.ont.questions.is_empty() || self.quiet("questions") {
            return;
        }
        let wanted = self.around.said.answers.get("questions").map(|a| a.text.clone());
        let (ask, call) = match &wanted {
            Some(q) => {
                let first = q.split(['?', ';']).next().unwrap_or(q).trim().to_string();
                (None, json!({ "tool": "can_answer", "args": { "space": self.space(), "question": format!("{}?", first) } }))
            }
            None => (Some("Which three questions do you want answered every week?".to_string()), patch(self.space(), vec![json!({ "op": "add_metric", "metric": "<the number they ask for>", "description": "<what it counts, in their words>", "connection": "<its source>", "table": "<its table>", "measure": "<sum(spend)>" })])),
        };
        let why = match &wanted {
            Some(q) => format!("You said it must answer: {} No number is defined yet, so each AI would work it out its own way", if q.trim().ends_with(['?', '.', '!']) { q.trim().to_string() } else { format!("{}.", q.trim()) }),
            None => format!("{} tables are connected and no number is defined, so each AI would work one out its own way", bound),
        };
        self.add("questions", &[], if wanted.is_some() { 60 } else { 40 }, "Define the numbers people ask for".into(), why, ask, call, go("Add a metric", "#logic".into()));
    }

    /// The customer's name on every entity of the customer's own space.
    fn names(&mut self) {
        let mine = own_words(self.space(), &self.ont.manifest.name);
        let named: Vec<&str> = self.own.iter().filter(|t| words(&t.name).len() >= 2 && words(&t.name).first().is_some_and(|w| mine.contains(w))).map(|t| t.name.as_str()).collect();
        if named.len() < 3 || named.len() * 4 < self.own.len() * 3 || self.quiet("name_repeated") {
            return;
        }
        let w = words(named[0]).remove(0);
        let short: String = named[0].chars().skip(w.chars().count()).collect::<String>().trim_start_matches(['_', '-', ' ']).to_string();
        // nothing here renames an entity in one call: the rule is for what comes next, here and in the next customer's space
        self.add("name_repeated", &[], 20, format!("Leave \"{}\" out of the names", &named[0][..named[0].len() - short.len()].trim_end_matches(['_', '-'])), format!("This whole space is {}'s, and {} of its {} entities say so again: {} reads better, and matches the other spaces", self.space(), named.len(), self.own.len(), short), Some(format!("Shall new entities here be called {} rather than {}?", short, named[0])), patch(self.space(), vec![json!({ "op": "suggest_house_rule", "rule": "In a customer's own space, leave the customer's name out of entity names", "reason": format!("{} of {} entities in {} start with it", named.len(), self.own.len(), self.space()) })]), go("Look at the names", "#entities".into()));
    }
}

/// Whether the rows of `here`'s entity can go into the one of the same name `there` (0.4.38): both keep their rows in
/// their own files, by the same key, and that one has every field these rows fill. Nothing hidden here is shown there,
/// and no row of it is written over. Otherwise why not.
pub fn rows_may_join(here: &Ontology, there: &Ontology, name: &str, sees_private: bool) -> Result<(), String> {
    let find = |o: &Ontology| o.types.values().find(|t| t.name.eq_ignore_ascii_case(name)).cloned();
    let (Some(a), Some(b)) = (find(here), find(there)) else { return Err("one of them isn't there".into()) };
    if there.layer_of(&b.file).is_some() || !live(&b) || crate::private::under_private(&b.file) || (!sees_private && PrivateSet::of(there).is_private(Kind::Entity, &b.name)) {
        return Err("it isn't that space's own to add to".into());
    }
    if a.instances.is_empty() {
        return Err("it has no rows here".into());
    }
    if [&a, &b].iter().any(|t| t.source.is_some() || t.sample.is_some() || t.rows_of.is_some()) {
        return Err("one of them reads its rows from a table".into());
    }
    let keys = b.key_properties();
    if keys.is_empty() || keys != a.key_properties() {
        return Err("their rows aren't told apart the same way".into());
    }
    let filled: std::collections::BTreeSet<&String> = a.instances.iter().flat_map(|r| r.keys()).filter(|k| k.as_str() != "decided").collect();
    let missing: Vec<&str> = filled.iter().filter(|k| !b.properties.contains_key(k.as_str())).map(|k| k.as_str()).collect();
    if !missing.is_empty() {
        return Err(format!("that one has no field {}: add it there first", missing.join(", ")));
    }
    let hidden = b.masked_fields();
    let shown: Vec<String> = a.masked_fields().into_iter().filter(|f| !hidden.contains(f)).collect();
    if !shown.is_empty() {
        return Err(format!("{} is hidden here and not there: hide it there first", shown.join(", ")));
    }
    let key = |r: &indexmap::IndexMap<String, serde_yaml::Value>| -> Vec<String> { keys.iter().map(|k| r.get(k.as_str()).map(crate::ontology::yaml_words).unwrap_or_default().to_lowercase()).collect() };
    let have: Vec<Vec<String>> = b.instances.iter().map(key).collect();
    if a.instances.iter().any(|r| have.contains(&key(r))) {
        return Err("it has a row with the same key".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "advice_tests.rs"]
mod tests;
