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

/// The most a person's own list sets aside in one space, the longest name in it, and how many people's own words a space keeps.
const ASIDE_OWN_MAX: usize = 80;
const ASIDE_NAME_MAX: usize = 120;
const PEOPLE_MAX: usize = 200;

/// The five questions: id, what to ask, ready answers, and why it is asked. The ready answers fit any business.
const QUESTIONS: [(&str, &str, &[&str], &str); 5] = [
    ("purpose", "What is this space for?", &[ONE_CUSTOMER, OUR_OWN, A_BASE], "says what belongs here and what belongs in another space"),
    ("readers", "Who will read it?", &["Only our team", THE_CUSTOMER, BOTH], "whatever is saved here, everybody who reads it can see"),
    ("systems", "Which systems hold the data?", &["A warehouse (BigQuery, Snowflake, Postgres…)", "Google Sheets or files", "An app, or another MCP", "Nothing yet"], "each becomes a source, and each entity is connected to its table or sheet"),
    ("questions", "Which three questions must it answer?", &["How are we doing against last month?", "What changed this week, and where?", SUGGEST_THREE], "decides which numbers and links to define first"),
    ("internal", "What must stay with your team, and out of this space?", &["Contacts and call notes", "Approvals, pricing and contracts", "Nothing: all of it may be read"], "those go to a space your team keeps for itself, which no customer key reads"),
];

/// The ready answers something is decided by: only these words, whole, and never a word found in somebody's own (0.4.38
/// reviews: "your team" holds "our team").
const ONE_CUSTOMER: &str = "One customer's data and numbers";
const OUR_OWN: &str = "Our own business, for our team only";
const A_BASE: &str = "A shared base that several spaces build on";
const THE_CUSTOMER: &str = "The customer, or their AI";
const BOTH: &str = "Both";
const SUGGEST_THREE: &str = "Let the AI suggest three from the data";

/// The questions a new space asks, with their ready answers.
pub fn questions() -> Json {
    unanswered(&Said::default())
}

/// The questions nobody has answered yet, as whoever reads them stands: their own answer counts, and one that decides.
pub fn unanswered(said: &Said) -> Json {
    Json::Array(QUESTIONS.iter().filter(|(id, ..)| said.answer(id).is_none()).map(|(id, ask, options, why)| json!({ "id": id, "ask": ask, "options": options, "why": why })).collect())
}

/// `unanswered`, with the space of the business's own named where what stays inside goes, when this is a customer's space
/// and the caller opens such a one: so nobody makes a second one.
pub fn unanswered_in(a: &Around) -> Json {
    let mut left = unanswered(&a.said);
    let ours = if a.here("") == Whose::Customers { a.ours(&|_| 0) } else { None };
    if let (Some(p), Some(q)) = (ours, left.as_array_mut().and_then(|l| l.iter_mut().find(|q| q["id"] == "internal"))) {
        q["why"] = json!(format!("those go to {}, {}", p.id, if a.told_marked(p) { "which is internal: no customer key ever reads it" } else { "your team's own space" }));
    }
    left
}

/// What people answered, for whoever may at least suggest here: the answer that counts, and beside it what somebody who
/// can't decide for the space said, which counts for that person alone. What must stay with the team is told only to who
/// opens every space, and to who wrote it: the customer's own people may suggest here too.
pub fn answered(a: &Around) -> Json {
    let me = &a.me;
    let mut out: Vec<Json> = Vec::new();
    for (id, ask, options, _) in QUESTIONS.iter() {
        let own = a.said.people.get(&me.id).and_then(|t| t.answers.get(*id)).map(|x| (x, true));
        let others = a.said.people.iter().filter(|(who, _)| **who != me.id).filter_map(|(_, t)| t.answers.get(*id)).map(|x| (x, false));
        let counts = a.said.answers.get(*id);
        for (x, mine, whose) in counts.map(|x| (x, x.who == me.id && !me.id.is_empty(), false)).into_iter().chain(own.into_iter().chain(others).map(|(x, mine)| (x, mine, true))) {
            if *id == "internal" && !mine && !me.opens_all {
                continue;
            }
            let mut j = json!({ "id": id, "ask": ask, "options": options, "answer": x.text, "by": x.by, "at": x.at });
            if mine {
                j["yours"] = json!(true);
            }
            if whose {
                // it steers nobody else, until somebody who edits every space answers too
                j["counts_for"] = json!(if mine { "you" } else { "them" });
            }
            out.push(j);
        }
    }
    Json::Array(out)
}

/// The steps set aside, each in a few words, so a person can bring one back. A definition that is gone, or private now, is
/// left out.
#[cfg(feature = "serve")]
pub fn set_aside(ont: &Ontology, a: &Around) -> Json {
    let set = PrivateSet::of(ont);
    let known = |n: &str| ont.sources.contains_key(n) || ont.types.contains_key(n) && !set.is_private(Kind::Entity, n);
    let own = a.said.people.get(&a.me.id).map(|t| &t.not_now);
    Json::Array(
        a.said
            .not_now
            .iter()
            .chain(own.into_iter().flatten())
            .filter_map(|(k, x)| {
                let (kind, name) = k.split_once(':')?;
                let all = name == ALL;
                if !name.is_empty() && !all && !known(name) {
                    return None;
                }
                let words = match kind {
                    "belongs_elsewhere" | "customer_elsewhere" if all => "Move entities to another space".into(),
                    "belongs_elsewhere" | "customer_elsewhere" => format!("Move {} to another space", name),
                    "ask_first" => "Say what this space is for".into(),
                    "notes_as_sources" if all => "Make sources of what is kept as notes".into(),
                    "notes_as_sources" => format!("Make sources of what {} says", name),
                    "mark_internal" => "Mark this space internal".into(),
                    "make_internal" => "Make an internal space".into(),
                    "connect_tables" if name.is_empty() => "Add the systems you named as sources".into(),
                    "connect_tables" if all => "Connect entities to their tables".into(),
                    "connect_tables" => format!("Connect {} to its table", name),
                    "leftover_audit" => format!("Take {} out", name),
                    "keep_inside" => "Save what stays with your team in your own space".into(),
                    "rows_of_another" => format!("Put what {} says in rows of another entity", name),
                    "no_key" if all => "Give entities a key".into(),
                    "no_key" => format!("Give {} a key", name),
                    "maybe_one" => format!("Decide whether {} is said twice", name),
                    "shared_shape" if all => "Link entities to the shared shapes they fit".into(),
                    "shared_shape" => format!("Link {} to a shared shape", name),
                    "typed_results" if all => "Read results from where they come from".into(),
                    "typed_results" => format!("Read {} from where it comes from", name),
                    "questions" => "Define the numbers people ask for".into(),
                    _ => "Leave the customer's name out of the names".into(),
                };
                Some(json!({ "id": k, "words": words, "by": x.by, "at": x.at }))
            })
            .collect(),
    )
}

/// The name a set-aside step takes when it is about more than it can name: the whole kind stays quiet.
const ALL: &str = "*";

/// Whose word it is, for one request: whether it counts for everybody or for that person alone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voice {
    /// Their branch's id, the same on the page and for their own AI; `owner` for the workspace's owner with no name.
    pub id: String,
    /// The name shown beside what they say.
    pub name: String,
    /// The workspace's owner, or somebody who edits every space (or an AI that acts for one): what they answer decides
    /// whose a space is.
    pub decides: bool,
    /// They edit this space: what they answer, and what they set aside, counts for everybody here.
    pub edits: bool,
    /// They open every space: told what must stay with the team.
    pub opens_all: bool,
    /// The workspace's owner, or their own AI: told which space is internal and what a customer key reads.
    pub owner: bool,
}

impl Voice {
    /// The workspace's owner, and a person's own folder over stdio.
    pub fn owner(name: &str) -> Voice {
        Voice { id: "owner".into(), name: name.to_string(), decides: true, edits: true, opens_all: true, owner: true }
    }
}

/// One answer, who gave it and when.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub text: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
    /// Who wrote it (`Voice::id`), so only they are told it as their own words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub who: String,
    /// The owner or somebody who edits every space gave it: it may say whose the space is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decides: bool,
}

impl Answer {
    /// "Dana (29 Dec 2026)": who said it and when, for a sentence that never quotes it to anybody else.
    fn who_said(&self) -> String {
        let by = if self.by.trim().is_empty() { "Somebody" } else { self.by.trim() };
        let at = crate::trust::short_date(self.at.get(..10).unwrap_or(&self.at));
        // "a person", "the owner": it starts a sentence
        let by = if ["a ", "an ", "the "].iter().any(|w| by.starts_with(w)) { crate::changelist::capital(by) } else { by.to_string() };
        if at.trim().is_empty() { by } else { format!("{} ({})", by, at) }
    }
}

/// What people said about one space: what counts for everybody, and what somebody who may only suggest here said, which
/// counts for them alone (0.4.38 reviews: a customer's own person answered for the business, and steered everybody's AI).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Said {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<String, Answer>,
    /// Steps set aside: `kind:Name`, and who said so.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub not_now: BTreeMap<String, Answer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub people: BTreeMap<String, Own>,
    /// Whose view it is (`Voice::id`): never kept.
    #[serde(skip)]
    me: String,
}

/// What one person said that counts for them alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Own {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<String, Answer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub not_now: BTreeMap<String, Answer>,
}

/// A text as its words, lower case, so a ready answer is known whatever case and points it was sent with.
fn plain(text: &str) -> String {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Whether `text` is one of these ready answers, whole.
fn is_ready(text: &str, ready: &[&str]) -> bool {
    let t = plain(text);
    ready.iter().any(|r| plain(r) == t)
}

/// The ready answers of a question among the parts of an answer (the page joins them with "; ").
fn ready_in(question: &str, text: &str) -> Vec<&'static str> {
    let Some((_, _, options, _)) = QUESTIONS.iter().find(|q| q.0 == question) else { return Vec::new() };
    // a ready answer may hold a point of its own, never a "; "
    options.iter().copied().filter(|o| text.split(';').any(|p| plain(p) == plain(o))).collect()
}

/// An answer that says no more than no ("No", "None yet", "Not sure", "Nothing: all of it may be read"): read by how it
/// begins, so a doubtful one is silence and never a claim.
fn says_none(text: &str) -> bool {
    let t = plain(text);
    let first = t.split(' ').next().unwrap_or("");
    ["", "no", "none", "nothing", "not", "nope", "n", "na", "never", "unsure", "unknown", "all", "everything", "anything", "any", "later", "tbd", "skip", "dunno", "idk", "maybe"].contains(&first) || t.starts_with("don t know") || t.starts_with("i don t") || t.starts_with("we don t")
}

impl Said {
    /// These answers and Not nows as `me` reads them.
    pub fn seen_by(mut self, me: &Voice) -> Said {
        self.me = me.id.clone();
        self
    }

    /// The answer that counts for whoever reads this: the space's, else their own.
    pub fn answer(&self, question: &str) -> Option<&Answer> {
        self.answers.get(question).or_else(|| self.people.get(&self.me).and_then(|t| t.answers.get(question)))
    }

    fn mine(&self, a: &Answer) -> bool {
        !self.me.is_empty() && a.who == self.me
    }

    /// Whose the space is, as somebody who decides that said in a ready answer; `None` when nobody did. "Only our team"
    /// says nothing: a customer's space may be read by the team alone.
    fn whose(&self) -> Option<Whose> {
        let said = |q: &str, ready: &[&str]| self.answers.get(q).is_some_and(|a| a.decides && is_ready(&a.text, ready));
        if said("purpose", &[ONE_CUSTOMER]) || said("readers", &[THE_CUSTOMER, BOTH]) {
            Some(Whose::Customers)
        } else if said("purpose", &[OUR_OWN]) {
            Some(Whose::Ours)
        } else {
            None
        }
    }

    /// Somebody who decides said the customer reads it.
    pub fn customer_reads(&self) -> bool {
        self.answers.get("readers").is_some_and(|a| a.decides && is_ready(&a.text, &[THE_CUSTOMER, BOTH]))
    }

    /// Somebody who decides said it is a shared base.
    fn base(&self) -> bool {
        self.answers.get("purpose").is_some_and(|a| a.decides && is_ready(&a.text, &[A_BASE]))
    }

    fn aside(&self, kind: &str, name: &str) -> bool {
        let (one, all) = (format!("{}:{}", kind, name), format!("{}:{}", kind, ALL));
        [Some(&self.not_now), self.people.get(&self.me).map(|t| &t.not_now)].into_iter().flatten().any(|m| m.contains_key(&one) || m.contains_key(&all))
    }

    fn is_empty(&self) -> bool {
        self.answers.is_empty() && self.not_now.is_empty() && self.people.is_empty()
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

/// What people said about every space of the workspace; nothing when the file can't be read (advice never stops a save).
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
fn change(root: &Path, space: &str, f: &dyn Fn(&mut Said) -> Result<(), String>) -> Result<Said, String> {
    use crate::structure::records::{Folder, Records, Swap};
    for _ in 0..8 {
        let (mut k, was) = kept(root)?;
        let s = k.spaces.entry(space.to_string()).or_default();
        let before = s.clone();
        f(s)?;
        s.people.retain(|_, t| *t != Own::default());
        let now = s.clone();
        if now == before {
            return Ok(now);
        }
        if now.is_empty() {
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
fn change(_: &Path, _: &str, _: &dyn Fn(&mut Said) -> Result<(), String>) -> Result<Said, String> {
    Err("this build of Lorefile keeps no answers: say what the space is for in its description (describe_space)".into())
}

/// A new space starts with nothing said about it, whatever an older one of the same id had.
pub fn forget(root: &Path, space: &str) {
    #[cfg(feature = "serve")]
    if kept(root).is_ok_and(|(k, _)| k.spaces.contains_key(space)) {
        let _ = change(root, space, &|s| {
            *s = Said::default();
            Ok(())
        });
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
        if let Some(p) = text.split("; ").find(|p| crate::patch::left_blank(p)) {
            return Err(format!("`{}` still holds \"{}\", which is there to be filled in: send what the person said, and leave out a question they didn't answer", k, p));
        }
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

/// What one person said, kept beside what counts: over `PEOPLE_MAX` people, nobody new.
#[cfg(feature = "serve")]
fn own<'s>(s: &'s mut Said, me: &Voice) -> Result<&'s mut Own, String> {
    if !s.people.contains_key(&me.id) && s.people.len() >= PEOPLE_MAX {
        return Err("enough people answered for this space: somebody who edits it answers now".into());
    }
    Ok(s.people.entry(me.id.clone()).or_default())
}

/// Keep what a person answered. An empty answer takes that one out. What somebody who edits here says counts for
/// everybody; what a Suggester says is kept under their name and counts for them alone; and nobody takes the place of an
/// answer that decides unless theirs does too.
pub fn answer(root: &Path, space: &str, answers: &[(String, String)], me: &Voice) -> Result<Said, String> {
    #[cfg(not(feature = "serve"))]
    {
        let _ = (answers, me);
        change(root, space, &|_| Ok(()))
    }
    #[cfg(feature = "serve")]
    {
        let at = crate::proposals::now();
        change(root, space, &|s| {
            for (k, t) in answers {
                let new = Answer { text: t.clone(), by: me.name.clone(), at: at.clone(), who: me.id.clone(), decides: me.decides };
                let counts = me.decides || (me.edits && s.answers.get(k).is_none_or(|a| !a.decides || a.who == me.id));
                let map = if counts {
                    // said to everybody now: what they said for themselves before goes with it
                    if let Some(t) = s.people.get_mut(&me.id) {
                        t.answers.remove(k);
                    }
                    &mut s.answers
                } else {
                    &mut own(s, me)?.answers
                };
                if t.is_empty() {
                    map.remove(k);
                } else if map.get(k).is_none_or(|a| a.text != *t || (new.decides && !a.decides)) {
                    map.insert(k.clone(), new);
                }
            }
            Ok(())
        })
        .map(|s| s.seen_by(me))
    }
}

/// Set a step aside for this space (`kind:Name,Name`), or bring it back: for everybody when who says so edits here, for
/// themselves alone when they may only suggest.
pub fn not_now(root: &Path, space: &str, id: &str, back: bool, me: &Voice) -> Result<Said, String> {
    let (kind, names) = id.split_once(':').unwrap_or((id, ""));
    let names: Vec<&str> = names.split(',').map(str::trim).collect();
    if !KINDS.contains(&kind) || names.len() > IN_CALL || names.iter().any(|n| n.chars().count() > ASIDE_NAME_MAX || n.chars().any(crate::ontology::invisible)) {
        return Err("no step is called that: send the `id` a next step gave".into());
    }
    #[cfg(not(feature = "serve"))]
    {
        let _ = (back, me);
        change(root, space, &|_| Ok(()))
    }
    #[cfg(feature = "serve")]
    {
        let keys: Vec<String> = names.iter().map(|n| format!("{}:{}", kind, n)).collect();
        let at = crate::proposals::now();
        change(root, space, &|s| {
            let everybody = me.edits || me.decides;
            if back {
                for k in &keys {
                    if everybody {
                        s.not_now.remove(k);
                    }
                    if let Some(t) = s.people.get_mut(&me.id) {
                        t.not_now.remove(k);
                    }
                }
                return Ok(());
            }
            let (map, most) = if everybody { (&mut s.not_now, SET_ASIDE_MAX) } else { (&mut own(s, me)?.not_now, ASIDE_OWN_MAX) };
            for k in &keys {
                map.insert(k.clone(), Answer { by: me.name.clone(), at: at.clone(), who: me.id.clone(), ..Default::default() });
            }
            while map.len() > most {
                let Some(oldest) = map.iter().min_by(|a, b| a.1.at.cmp(&b.1.at)).map(|(k, _)| k.clone()) else { break };
                map.remove(&oldest);
            }
            Ok(())
        })
        .map(|s| s.seen_by(me))
    }
}

/// A row of `t` for the caller to fill: its key, which is theirs to choose (small models asked the person for it), and
/// each field with what it holds in words. A private field is as one that isn't there. `hidden`: that space's private set.
fn row_to_fill(t: &TypeDef, who: &str, hidden: &PrivateSet) -> Json {
    let key = t.key_property().unwrap_or_default();
    let set: Map<String, Json> = t.own_properties().filter(|(f, _)| **f != key && !hidden.is_private(Kind::Field, &format!("{}.{}", t.name, f))).take(6).map(|(f, p)| (f.clone(), json!(format!("<{}>", blank(&p.normalize().description, f))))).collect();
    json!({ "op": "set_row", "type": t.name, "key": format!("<an id you make up, such as {}-1>", if who.is_empty() { "ana-ruiz".to_string() } else { who.replace(' ', "-") }), "set": set })
}

/// What a field holds, as a blank to fill in: its description without what would end the blank, else its name.
fn blank(said: &str, field: &str) -> String {
    let t = said.trim().trim_end_matches('.').to_lowercase().replace(['<', '>'], "");
    if t.is_empty() { field.replace('_', " ") } else { t }
}

/// Every kind of step.
pub const KINDS: [&str; 16] = ["keep_inside", "rows_of_another", "belongs_elsewhere", "customer_elsewhere", "ask_first", "notes_as_sources", "mark_internal", "connect_tables", "leftover_audit", "no_key", "maybe_one", "shared_shape", "typed_results", "questions", "name_repeated", "make_internal"];

/// Whose a space is, as far as this caller may know (0.4.38 reviews: one customer's notes were sent to another customer's
/// space, taken for the business's own by a word in its description). Not known is an answer too: then nothing is said
/// of what belongs where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Whose {
    /// The business's own, for its team: marked internal, said so by somebody who decides, or called `internal`.
    Ours,
    /// One customer's: said so by somebody who decides, a customer key reads it, or called `client-globex`.
    Customers,
    #[default]
    Unknown,
}

/// What is known of one space when asked whose it is.
struct Known<'a> {
    id: &'a str,
    name: &'a str,
    marked: bool,
    /// A customer key reads it.
    key: bool,
    said: Option<Whose>,
    /// Other spaces build on it.
    base: bool,
    /// The caller is told marks and keys: the workspace's owner, or their own AI.
    told: bool,
}

/// The one place that says whose a space is. Never a phrase in a description, never a word like `agency`, `team` or `ops`;
/// where two signs disagree, not known.
fn whose(k: &Known) -> Whose {
    if k.marked && k.told {
        return Whose::Ours;
    }
    let ours = k.said == Some(Whose::Ours) || [k.id, k.name].iter().any(|n| lower(n).iter().any(|w| w == "internal"));
    let theirs = !k.base && (k.said == Some(Whose::Customers) || (k.key && k.told) || a_customers(k.id));
    match (ours, theirs) {
        // a customer's word in its id, or a customer key, and it is never pointed at as the business's own
        (true, false) if !k.key && !lower(k.id).iter().any(|w| ["client", "clients", "customer", "customers"].contains(&w.as_str())) => Whose::Ours,
        (false, true) => Whose::Customers,
        _ => Whose::Unknown,
    }
}

/// Another space of the workspace this caller opens.
#[derive(Clone, Default)]
pub struct Place {
    pub id: String,
    pub loaded: Option<Arc<crate::spaces::Loaded>>,
    /// Marked internal in the workspace's list: used and said only for the owner.
    pub marked: bool,
    /// A customer key reads it: never the business's own, and said only to the owner.
    pub customer_key: bool,
    /// Whose somebody who decides said it is.
    pub said: Option<Whose>,
    /// Others build on it, or the space the caller is in does: what is moved there is read by all of them.
    pub base: bool,
}

impl Place {
    fn name(&self) -> &str {
        self.loaded.as_ref().map(|l| l.ont.manifest.name.as_str()).unwrap_or("")
    }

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
    /// What people said about it, as this caller reads it (`Said::seen_by`).
    pub said: Said,
    /// Who is asking.
    pub me: Voice,
    /// This space is marked internal.
    pub marked: bool,
    /// A customer key reads this space.
    pub customer_key: bool,
    /// Some space here builds on it: a shape with no table is what a base is for.
    pub is_base: bool,
    pub others: Vec<Place>,
    /// The caller may make a space at once.
    pub may_make: bool,
    /// Answers and Not nows can't be kept here (a server without `--allow-edit`): nothing is asked for them.
    pub keeps_none: bool,
    /// The caller's own branch, whose saves nobody published count as said too: where the spaces are, and its id.
    pub draft: Option<(PathBuf, String)>,
}

impl Around {
    /// Whose this space is; `name`: what its manifest calls it, when that is known.
    pub fn here(&self, name: &str) -> Whose {
        whose(&Known { id: &self.id, name, marked: self.marked, key: self.customer_key, said: self.said.whose(), base: self.base(), told: self.me.owner })
    }

    /// Others build on it, or somebody who decides said it is for that.
    fn base(&self) -> bool {
        self.is_base || self.said.base()
    }

    fn whose(&self, p: &Place) -> Whose {
        whose(&Known { id: &p.id, name: p.name(), marked: p.marked, key: p.customer_key, said: p.said, base: p.base, told: self.me.owner })
    }

    /// `p` is marked internal, and this caller may be told so.
    fn told_marked(&self, p: &Place) -> bool {
        p.marked && self.me.owner
    }

    /// The space of the business's own where what stays with the team goes: a marked one before any other, for who is told
    /// marks, then the one that `fits` best. One that others build on is read by all of them, so never that.
    fn ours(&self, fits: &dyn Fn(&Place) -> usize) -> Option<&Place> {
        let all: Vec<&Place> = self.others.iter().filter(|p| !p.base && self.whose(p) == Whose::Ours).collect();
        let marked = all.iter().any(|p| self.told_marked(p));
        all.into_iter().filter(|p| !marked || self.told_marked(p)).max_by_key(|p| (fits(p), std::cmp::Reverse(p.id.clone())))
    }

    /// Whether the customer is known to read this space.
    fn customer_reads(&self) -> bool {
        self.said.customer_reads() || (self.customer_key && self.me.owner)
    }

    /// Who said an answer, as an AI reads it, and as the page does: its own words are quoted to nobody else.
    fn who(&self, x: &Answer) -> (String, String) {
        if self.said.mine(x) { ("The user".into(), "You".into()) } else { (x.who_said(), x.who_said()) }
    }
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
    /// Every definition it is about, also past the ones its `id` names.
    about: Vec<String>,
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

/// Words a space's id or a table may hold that say nothing of whose it is.
const PLAIN: &[&str] = &[
    "client", "customer", "brand", "account", "space", "ontology", "data", "base", "shared", "common", "core", "own", "our", "the", "and", "main", "new", "test", "demo", "internal", "ops", "operation", "team", "company", "business", "agency", "group", "inc", "llc", "ltd", "co", "hq", "marketing", "sale", "finance", "store", "shop", "app", "web", "us", "uk", "eu", "prod", "dev", "staging", "north", "south", "east", "west", "central", "global", "local", "region",
    "target", "order", "plan", "total", "product", "report", "event", "user", "people", "person", "service", "market", "digital", "media", "direct", "retail", "wholesale", "online", "first", "best", "one", "all", "pro", "plus", "daily", "weekly", "monthly", "day", "week", "month", "year", "raw", "stage", "mart", "fact", "dim", "model", "source", "table", "view", "list", "number", "stock", "price", "cost", "budget", "campaign", "ad", "spend", "revenue", "invoice", "payment",
    "booking", "visit", "claim", "case", "project", "site", "location",
];
/// After `client` or `customer`, words that make a department's space of it, never one customer's.
const NOT_A_NAME: &[&str] = &["support", "success", "care", "experience", "portal", "journey", "insight", "analytics", "feedback", "relation", "acquisition", "retention", "loyalty", "segment", "master", "crm", "template", "onboarding", "research", "health", "satisfaction", "facing", "work", "delivery", "management", "engagement", "contact", "record", "file", "profile", "info", "information", "id", "facts", "hub", "lifecycle", "value", "voice", "cx", "cs", "advocacy", "communication", "training", "education", "example", "sample"];

/// Fields every kind of thing has: two entities that share only these are not one shape.
const EVERYDAY: &[&str] = &[
    "id", "key", "name", "title", "label", "code", "number", "status", "state", "stage", "type", "kind", "category", "description", "summary", "note", "notes", "comment", "comments", "remarks", "owner", "email", "phone", "address", "date", "day", "time", "start", "end", "start_date", "end_date", "created", "updated", "created_at", "updated_at", "created_on", "updated_on", "created_by", "updated_by", "modified_at", "deleted_at", "last_updated", "url", "link", "tags", "active",
    "is_active", "source", "external_id", "currency", "country", "city", "region",
];

/// The last word of an entity that is the business's own notes and work, and words that say so anywhere in a name.
const CONTEXT_LAST: &[&str] = &["contact", "note", "message", "email", "call", "meeting", "conversation", "thread", "correspondence", "approval", "roadblock", "blocker", "renewal", "stakeholder", "escalation", "kickoff", "handover", "handoff", "onboarding"];
const CONTEXT_ANY: &[&str] = &["onboarding", "approval", "roadblock", "renewal", "stakeholder", "escalation"];

fn words(s: &str) -> Vec<String> {
    crate::source_notes::words(s)
}

/// A name's words as they are written, so one can be cut off whole ("Williams", never "William").
fn written(name: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut low) = (None::<usize>, false);
    for (i, c) in name.char_indices() {
        let part = c.is_alphanumeric();
        if let Some(f) = from.filter(|_| !part || (c.is_uppercase() && low)) {
            out.push(&name[f..i]);
            from = None;
        }
        if part && from.is_none() {
            from = Some(i);
        }
        low = c.is_lowercase() || c.is_ascii_digit();
    }
    if let Some(f) = from {
        out.push(&name[f..]);
    }
    out
}

fn lower(name: &str) -> Vec<String> {
    written(name).iter().map(|w| w.to_lowercase()).collect()
}

/// The words of a space's id and name that say whose it is, as they are written.
fn its_name(id: &str, name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in lower(id).into_iter().chain(lower(name)) {
        let plain = |w: &str| PLAIN.contains(&w) || NOT_A_NAME.contains(&w);
        if w.chars().any(char::is_alphabetic) && !plain(&w) && !words(&w).first().is_some_and(|x| plain(x)) && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The whole name in a space's id, `north wind` in `client-north-wind`: what a name or a table must start with to be of
/// it. None when it holds no word that is a name.
fn whole_name(id: &str) -> Vec<String> {
    if its_name(id, "").is_empty() {
        return Vec::new();
    }
    lower(id).into_iter().filter(|w| !["client", "clients", "customer", "customers", "brand", "account", "space", "ontology", "data"].contains(&w.as_str())).collect()
}

/// Whether an id is a customer's by its words: `client` or `customer`, and a name beside it.
fn a_customers(id: &str) -> bool {
    lower(id).iter().any(|w| w == "client" || w == "customer") && !its_name(id, "").is_empty()
}

/// The words of a space's id and name that say whose it is, each in the singular: to look for it in a text.
fn own_words(id: &str, name: &str) -> BTreeSet<String> {
    its_name(id, name).iter().flat_map(|w| words(w)).filter(|w| w.chars().count() >= 3).collect()
}

/// `add_source` for a system somebody named; an MCP's own name is theirs to say, and the op needs one.
fn add_source(owner: &str, kind: &str, more: Json) -> Json {
    let mut op = json!({ "op": "add_source", "connection": format!("{}{}", owner, kind), "kind": kind });
    if kind == "mcp" {
        op["server"] = json!("<the MCP's name>");
    }
    for (k, v) in more.as_object().into_iter().flatten() {
        op[k.as_str()] = v.clone();
    }
    op
}

/// The first words of a new source's name: the customer's, or the space's.
fn source_prefix(space: &str) -> String {
    let n = whole_name(space);
    if n.is_empty() { String::new() } else { format!("{}_", n.join("_")) }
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

/// Today, as a definition's `since` keeps it.
fn today() -> String {
    crate::proposals::now().get(..10).unwrap_or_default().to_string()
}

fn is_are(n: usize) -> &'static str {
    if n == 1 {
        "is"
    } else {
        "are"
    }
}

/// The fields of an entity that say what it is: all but the everyday ones, and its own id.
fn telling(t: &TypeDef) -> HashSet<String> {
    let norm = crate::learn::normalize_header;
    let id = format!("{}_id", words(&t.name).join("_"));
    t.own_properties().map(|(n, _)| norm(n)).filter(|n| !EVERYDAY.contains(&n.as_str()) && *n != id).collect()
}

/// Whether a space is new: fewer entities of its own, in use, than `NEW_BELOW`.
pub fn is_new(ont: &Ontology) -> bool {
    ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/")).take(NEW_BELOW).count() < NEW_BELOW
}

/// Whether a space still asks its first questions: a new one, unless somebody set them aside, or its purpose and readers are
/// known: the business's own, or a base others build on (0.4.38 reviews).
pub fn asks(ont: &Ontology, a: &Around) -> bool {
    is_new(ont) && !a.keeps_none && !a.said.aside("ask_first", "") && !a.base() && a.here(&ont.manifest.name) != Whose::Ours
}

/// The questions nobody answered, as `summary` says them; `None` when all are.
pub fn ask_lines(a: &Around) -> Option<String> {
    let left = unanswered_in(a);
    let left = left.as_array().filter(|l| !l.is_empty())?;
    if a.said.aside("ask_first", "") {
        return None;
    }
    let lines: Vec<String> = left.iter().map(|q| format!("- `{}`: {} ({})", q["id"].as_str().unwrap_or(""), q["ask"].as_str().unwrap_or(""), q["options"].as_array().into_iter().flatten().filter_map(|o| o.as_str()).collect::<Vec<_>>().join(" · "))).collect();
    Some(format!("Next to nothing is saved here yet. If the user wants this space set up, ask them these first, in one message (say what you know already and let them correct it), then keep what they say with propose_patch {{op: \"setup_answers\", answers: {{…}}}}:\n{}", lines.join("\n")))
}

/// The steps in words, for an AI that reads an answer's note and not its lists: the first one first, whatever it needs, then
/// the ones it can do without an answer. Nothing left to do is `None`.
pub fn next_words(steps: &[Json]) -> Option<String> {
    let title = |s: &Json| {
        let mut low = s["title"].as_str().unwrap_or("").chars();
        low.next().map(|c| c.to_lowercase().collect::<String>() + low.as_str())
    };
    let first = title(steps.first()?)?;
    let asks = |s: &Json| s["ask"].as_str().is_some();
    let now: Vec<String> = steps.iter().filter(|s| !asks(s)).filter_map(title).collect();
    let them = |n: usize| if n == 1 { "Send its call in `next_steps`" } else { "Send their calls in `next_steps`, one after the other" };
    Some(match (asks(&steps[0]), now.as_slice()) {
        (true, []) => format!("next, ask the user what `next_steps` says ({})", first),
        (true, more) => format!("next, ask the user what the first of `next_steps` says ({}), and wait for the answer. No answer is needed for: {}. {}", first, more.join("; "), them(more.len())),
        (false, more) => format!("not done yet, and {} no answer from the user: {}. {} now", if more.len() == 1 { "it needs" } else { "they need" }, more.join("; "), them(more.len())),
    })
}

/// What is around `space` for `me` (also one that isn't made yet): the spaces `opens` says the caller may open, as they are loaded. One that is the
/// business's own is loaded when it isn't yet (two at most), so a name that is already there is found.
pub fn around(reg: &std::sync::Mutex<crate::spaces::Registry>, space: &str, opens: &dyn Fn(&str) -> bool, me: Voice) -> Option<Around> {
    let lock = || reg.lock().unwrap_or_else(|e| e.into_inner());
    let (root, dirs) = {
        let r = lock();
        if r.info(space).is_some_and(|s| s.builtin) {
            return None;
        }
        let dirs: Vec<(String, PathBuf)> = if r.single { Vec::new() } else { r.user_spaces().iter().map(|s| (s.id.clone(), s.dir.clone())).collect() };
        (r.root.clone(), dirs)
    };
    let everything = all_said(&root);
    let here = everything.get(space).cloned().unwrap_or_default().seen_by(&me);
    #[cfg(feature = "serve")]
    let (marks, archived): (HashSet<String>, HashSet<String>) = match crate::space_list::read(&root) {
        Ok(l) => (l.internal().cloned().collect(), l.archived().map(|(id, _)| id.clone()).collect()),
        // the list can't be read: nothing is said of any other space
        Err(_) => return Some(Around { id: space.to_string(), said: here, me, ..Default::default() }),
    };
    #[cfg(not(feature = "serve"))]
    let (marks, archived): (HashSet<String>, HashSet<String>) = Default::default();
    // the spaces a customer key reads: `None`, every one of them, as the list of keys can't be read
    #[cfg(feature = "serve")]
    let keyed: Option<HashSet<String>> = crate::tokens::list(&root).ok().map(|t| t.into_iter().filter(|t| t.kind == Some("customer")).flat_map(|t| t.spaces.unwrap_or_default()).collect());
    #[cfg(not(feature = "serve"))]
    let keyed: Option<HashSet<String>> = Some(HashSet::new());
    let reads = |id: &str| keyed.as_ref().is_none_or(|k| k.contains(id));
    // what builds on what, by the spaces' own files, loaded or not: a space another one builds on is a base
    let mut bases: HashSet<String> = HashSet::new();
    for (id, dir) in dirs.iter().filter(|(id, _)| !archived.contains(id)) {
        for b in crate::compose::base_dirs(dir) {
            if let Some((b, _)) = dirs.iter().find(|(x, d)| x != id && *d == b) {
                bases.insert(b.clone());
            }
        }
    }
    let mut others: Vec<Place> = Vec::new();
    for (id, _) in dirs.iter().filter(|(id, _)| id != space && !archived.contains(id) && opens(id)) {
        let loaded = lock().kept(id);
        others.push(Place { id: id.clone(), loaded, marked: marks.contains(id), customer_key: reads(id), said: everything.get(id).and_then(Said::whose), base: bases.contains(id) });
    }
    let mut a = Around { id: space.to_string(), said: here, me, marked: marks.contains(space), customer_key: keyed.as_ref().is_some_and(|k| k.contains(space)), is_base: bases.contains(space), others, ..Default::default() };
    let load: Vec<usize> = (0..a.others.len()).filter(|i| a.others[*i].loaded.is_none() && a.whose(&a.others[*i]) == Whose::Ours).take(2).collect();
    for i in load {
        a.others[i].loaded = lock().get(&a.others[i].id).ok();
    }
    Some(a)
}

/// What a save wrote, for the steps after it: the entities it changed, and whether it changed anything else too.
#[derive(Debug, Clone, Default)]
pub struct Wrote {
    pub entities: Vec<String>,
    pub more: bool,
}

/// What a caller may be told to do next in a space, best first; the ones set aside are left out. `diags`: the check of the
/// space as it is after the save. `wrote`: what the save wrote, which comes first.
pub fn steps(ont: &Ontology, diags: &[Diag], around: &Around, wrote: &Wrote) -> Vec<Step> {
    let set = PrivateSet::of(ont);
    // only the space's own, in use and never private: a step names nothing its caller may not read
    let own: Vec<&TypeDef> = ont.types.values().filter(|t| live(t) && !t.file.starts_with("uses/") && !set.is_private(Kind::Entity, &t.name)).collect();
    let touched = &wrote.entities;
    let names = own.iter().map(|t| t.name.as_str()).collect();
    let mut s = Steps { ont, around, touched, more: wrote.more, here: around.here(&ont.manifest.name), hidden: set, own, names, out: Vec::new() };
    s.where_it_belongs();
    s.rows_of_another();
    s.keep_inside();
    s.ask_first();
    let notes = crate::source_notes::all(ont);
    s.notes(&notes, diags);
    s.tables(&notes);
    s.keys(diags);
    s.stand_ins();
    s.twice(diags);
    s.shapes();
    s.typed_in();
    s.answers_wanted();
    s.names();
    let mut out = s.out;
    for x in out.iter_mut() {
        if x.about.iter().any(|n| touched.contains(n)) {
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
    /// The save changed something beside entities.
    more: bool,
    /// Whose this space is, as far as the caller may know.
    here: Whose,
    /// What is private here.
    hidden: PrivateSet,
    own: Vec<&'a TypeDef>,
    /// The names of `own`, to look one up at once.
    names: HashSet<&'a str>,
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
        // about more than its id can name: set aside, the whole kind is (0.4.38 reviews: it came back with the next forty)
        let ids = if names.len() > IN_CALL { ALL.to_string() } else { names.join(",") };
        self.out.push(Step { id: format!("{}:{}", kind, ids), kind, rank, title, why, ask, call, act, about: names.iter().map(|n| n.to_string()).collect() });
    }

    /// Item 7: the business's own notes in a customer's space, and one customer's tables in somebody else's.
    fn where_it_belongs(&mut self) {
        if self.here == Whose::Customers {
            // more words when somebody said what must stay inside, in a ready answer
            let also: Vec<String> = self.around.said.answer("internal").map(|x| ready_in("internal", &x.text).iter().filter(|r| !says_none(r)).flat_map(|r| words(r)).filter(|w| w.len() > 4).collect()).unwrap_or_default();
            let notes: Vec<&TypeDef> = self.own.iter().copied().filter(|t| t.source.is_none() && t.sample.is_none()).filter(|t| context_name(&t.name) || words(&t.name).last().is_some_and(|w| also.contains(w))).collect();
            self.point_to_our_space(&notes);
        }
        self.point_to_its_customer();
    }

    /// In the business's own space, one customer's notes made an entity of their own beside the entity that keeps such
    /// notes: they are rows of that one. Said of what the save itself added, while it can still be sent again.
    fn rows_of_another(&mut self) {
        if self.here != Whose::Ours {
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
        let kept: Vec<&str> = into.iter().map(|t| t.name.as_str()).collect();
        let mut ops: Vec<Json> = into.iter().map(|t| row_to_fill(t, "", &self.hidden)).collect();
        // the whole save may be sent again only when it holds nothing else: else what it also saved would go with it
        let alone = !self.more && self.touched.iter().all(|t| names.contains(&t.as_str()));
        let (ask, call) = if alone {
            (None, json!({ "tool": "propose_patch", "args": { "space": self.space(), "replaces": "<this save's id>", "whole": true, "ops": ops } }))
        } else {
            ops.extend(names.iter().take(IN_CALL).map(|n| json!({ "op": "set_retired", "kind": "entity", "name": n, "since": today(), "use": to.name, "why": format!("Kept as rows of {}", to.name) })));
            (Some(format!("Shall I write what {} say{} as rows of {}, and take {} out of use?", ticked(&names), if names.len() == 1 { "s" } else { "" }, ticked(&kept), if names.len() == 1 { "it" } else { "them" })), patch(self.space(), ops))
        };
        self.add(
            "rows_of_another",
            &names,
            93,
            format!("Put what {} say{} in rows of {}", ticked(&names), if names.len() == 1 { "s" } else { "" }, ticked(&kept)),
            format!("{} {} here for this already, one row each time: an entity of its own for each customer can't be searched or listed with the others", ticked(&kept), is_are(kept.len())),
            ask,
            call,
            go("Look at it", entity_page(names[0])),
        );
    }

    /// Somebody said what must stay with the team, and the team's own space says nothing about this customer yet: an AI
    /// keeps it out of here, and then it is nowhere. Quiet once a row, a decision or a save of theirs there names the
    /// customer, and while something here is to go there first. Always asked: it writes in another space.
    fn keep_inside(&mut self) {
        let a = self.around;
        let Some(inside) = a.said.answer("internal").filter(|x| !says_none(&x.text)) else { return };
        if self.here != Whose::Customers || self.quiet("keep_inside") || self.out.iter().any(|s| s.kind == "belongs_elsewhere" || s.kind == "make_internal") {
            return;
        }
        let keeps = |p: &Place| -> Vec<TypeDef> {
            let Some(l) = p.loaded.as_ref() else { return Vec::new() };
            l.ont.types.values().filter(|t| live(t) && t.source.is_none() && context_name(&t.name) && t.key_property().is_some() && !l.private_set().is_private(Kind::Entity, &t.name)).cloned().collect()
        };
        let Some(to) = a.ours(&|p| keeps(p).len()) else { return };
        let (kept, about) = (keeps(to), own_words(&a.id, ""));
        if kept.is_empty() || about.is_empty() || to.names(&about, a.draft.as_ref()) {
            return;
        }
        let who = whole_name(&a.id).join(" ");
        let shown: Vec<&str> = kept.iter().map(|t| t.name.as_str()).take(NAMED).collect();
        let title = format!("Save in {} what stays with your team", to.id);
        let (said, page) = a.who(inside);
        // the question and the answer, never what the answer amounts to: it may say, in words nothing here reads, that all
        // of it may be read. Quoted to who wrote it; to anybody else, who answered and where that is (never to one who may
        // not read it)
        let what = |by: &str| {
            if a.said.mine(inside) {
                let t = &inside.text;
                format!("Asked what must stay with the team, {} said \"{}\"", if by == "You" { "you" } else { "the user" }, if t.chars().count() > 160 { format!("{}…", t.chars().take(160).collect::<String>().trim_end()) } else { t.trim_end_matches('.').to_string() })
            } else if a.me.opens_all {
                format!("{} answered \"{}\"", by, QUESTIONS[4].1)
            } else {
                "Some things about a customer stay with the team".to_string()
            }
        };
        let gap = format!("{} says nothing about {} yet, and what isn't saved is gone when this chat ends", to.id, who);
        let ops: Vec<Json> = kept.iter().take(NAMED).map(|t| to.loaded.as_ref().map(|l| row_to_fill(t, &who, l.private_set())).unwrap_or(Json::Null)).collect();
        let act = json!({ "label": format!("Open {}", to.id), "space": to.id, "why": format!("{}. {} says nothing about {} yet", what(&page), to.id, who) });
        self.add("keep_inside", &[], 78, title, format!("{}. {}. Write there only what the user told you, as rows of {}", what(&said), gap, ticked(&shown)), Some(format!("{} says nothing about {} yet. Shall I save there, for your team only, what stays inside of what you told me?", to.id, who)), patch(&to.id, ops), act);
    }

    fn point_to_our_space(&mut self, notes: &[&TypeDef]) {
        let a = self.around;
        let names = self.left("belongs_elsewhere", notes.iter().map(|t| t.name.as_str()).collect());
        if names.is_empty() {
            return;
        }
        let holds = |p: &Place, n: &str| p.loaded.as_ref().is_some_and(|l| l.ont.types.get(n).is_some_and(|t| live(t) && !t.file.starts_with("uses/") && !l.private_set().is_private(Kind::Entity, n)));
        let (readers, rank) = if a.customer_reads() { ("The customer reads this space, so they would read these too", 110) } else { ("Once the customer reads this space, they read these too", 96) };
        let Some(to) = a.ours(&|p| names.iter().filter(|n| holds(p, n)).count()) else {
            // nowhere to put them yet: said only to who may make one, and asked, as one of the spaces may be the team's already
            if a.me.owner && a.may_make && !self.quiet("make_internal") {
                let call = json!({ "tool": "make_space", "args": { "name": "internal", "description": "Our own notes and work: contacts, call notes, approvals. No customer reads it.", "internal": true } });
                let act = go("Make an internal space", "#new-space".into());
                self.add("make_internal", &[], rank - 4, format!("Make a space of your own for {}", ticked(&names)), format!("{}, and no space here is marked internal", readers), Some(format!("{} look{} like your team's own notes. Shall I make an internal space for them, which no customer key ever reads, or do you keep them in one of your spaces already?", ticked(&names), if names.len() == 1 { "s" } else { "" })), call, act);
            }
            return;
        };
        let (there, moves): (Vec<&str>, Vec<&str>) = names.iter().copied().partition(|n| holds(to, n));
        let id = to.id.clone();
        // that no customer reads it is the mark's word, and the mark is the owner's
        let (is, reason) = if a.told_marked(to) { (format!("{} is internal: no customer key ever reads it", id), "Our own notes, kept where no customer reads them") } else { (format!("{} is your team's own space", id), "Our own notes, kept in our own space") };
        if !there.is_empty() {
            let n = there.len();
            // one move does it when every row fits what is there and nothing here would be lost; else what to settle, and
            // the rows written out, for the caller to fit
            let stops: Vec<(&str, String)> = to.loaded.as_ref().map(|l| there.iter().filter_map(|x| crate::join_rows::rows_may_join(self.ont, &l.ont, x, false).err().map(|e| (*x, e))).collect()).unwrap_or_default();
            let empty = |x: &str| self.ont.types.get(x).is_none_or(|t| t.instances.is_empty());
            let list: Vec<Json> = there.iter().take(IN_CALL).map(|n| json!({ "kind": "entity", "name": n })).collect();
            let (call, act, ask, settle) = if stops.is_empty() {
                let call = patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": format!("{} already keeps {}", id, ticked(&there)) })]);
                let act = json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } });
                (call, act, format!("{} already {} {}. Shall I put {} there, and take {} out of {}?", id, if n == 1 { "has" } else { "have" }, ticked(&there), if n == 1 { "this" } else { "these" }, if n == 1 { "it" } else { "them" }, a.id), String::new())
            } else {
                let (ops, missing) = self.rows_for(&there, to);
                let first = if missing.is_empty() { String::new() } else { format!("{} has no {} yet: shall I add {} there first, and then the rows?", id, ticked(&missing.iter().map(|s| s.as_str()).collect::<Vec<_>>()), if missing.len() == 1 { "it" } else { "them" }) };
                let ask = if first.is_empty() { format!("{} already has {}. Shall I write {} rows there? What is here stays until that is settled.", id, ticked(&there), if n == 1 { "its" } else { "their" }) } else { format!("{} already has {}. {}", id, ticked(&there), first) };
                let why: Vec<String> = stops.iter().filter(|(x, _)| !empty(x)).take(NAMED).map(|(x, e)| format!("{}: {}", x, e.trim_end_matches('.'))).collect();
                let ask = if why.is_empty() { format!("{} already has {}. Shall I keep them there, and take {} out of {}?", id, ticked(&there), if n == 1 { "it" } else { "them" }, a.id) } else { ask };
                let settle = if why.is_empty() { String::new() } else { format!(". One move can't do it yet: {}", why.join("; ")) };
                (patch(&id, ops), go("Look at it", entity_page(there[0])), ask, settle)
            };
            self.add("belongs_elsewhere", &there, rank + 2, format!("Add {} to {}, not here", ticked(&there), id), format!("{} already exist{} in {}: add the rows there. {}{}", ticked(&there), if n == 1 { "s" } else { "" }, id, readers, settle), Some(ask), call, act);
        }
        if !moves.is_empty() {
            let list: Vec<Json> = moves.iter().take(IN_CALL).map(|n| json!({ "kind": "entity", "name": n })).collect();
            self.add(
                "belongs_elsewhere",
                &moves,
                rank,
                format!("Move {} to {}", ticked(&moves), id),
                format!("{}. {}", readers, is),
                Some(format!("{} look{} like your team's own notes. Shall I move {} to {}?", ticked(&moves), if moves.len() == 1 { "s" } else { "" }, if moves.len() == 1 { "it" } else { "them" }, id)),
                patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": reason })]),
                json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } }),
            );
        }
    }

    /// The rows of entities that already exist in `to`, as the calls that add them there: first the fields it lacks, then
    /// the rows, and which fields those are (`Contact.warning`). A value whose field means something else there (a unit, a
    /// type, a list of values) is left to fill in, never written as it is, and so is a masked or private one. A few rows
    /// are written out; more are the caller's to copy.
    fn rows_for(&self, names: &[&str], to: &Place) -> (Vec<Json>, Vec<String>) {
        let (mut ops, mut lacks) = (Vec::new(), Vec::new());
        for n in names.iter().take(NAMED) {
            let (Some(t), Some(l)) = (self.ont.types.get(*n), to.loaded.as_ref()) else { continue };
            let Some(there) = l.ont.types.get(*n) else { continue };
            let private = |f: &str| self.hidden.is_private(Kind::Field, &format!("{}.{}", n, f));
            let missing: Vec<String> = crate::join_rows::missing_there(self.ont, &l.ont, n, false).into_iter().filter(|f| !private(f)).collect();
            for f in &missing {
                let p = t.properties.iter().find(|(x, _)| *x == f).map(|(_, p)| p.normalize()).unwrap_or_default();
                let mut op = json!({ "op": "add_property", "type": n, "property": f });
                for (k, v) in [("datatype", json!(p.kind)), ("description", json!(p.description)), ("unit", json!(p.unit)), ("values", json!(p.values)), ("sensitivity", json!(p.sensitivity))] {
                    if !v.is_null() && v != json!("") && v != json!([]) {
                        op[k] = v;
                    }
                }
                ops.push(op);
                lacks.push(format!("{}.{}", n, f));
            }
            let masked: HashSet<String> = t.masked_fields().iter().chain(there.masked_fields().iter()).map(|f| f.to_lowercase()).collect();
            let key = there.key_property();
            let kept_from = t.instances.iter().flat_map(|r| r.keys()).any(|f| private(f));
            if t.instances.is_empty() || t.instances.len() > 5 || key.is_none() || !masked.is_empty() || kept_from {
                ops.push(json!({ "op": "set_row", "type": n, "key": "<the row's key>", "set": { "<field>": "<each row's own values>" } }));
                continue;
            }
            let key = key.unwrap_or_default();
            for row in &t.instances {
                let mut fields = Map::new();
                for (f, v) in row.iter().filter(|(f, _)| f.as_str() != "decided" && !f.eq_ignore_ascii_case(&key)) {
                    let mine = t.properties.iter().find(|(p, _)| p.eq_ignore_ascii_case(f)).map(|(_, p)| p.normalize()).unwrap_or_default();
                    let same = |p: &crate::schema::Property| p.kind == mine.kind && p.unit == mine.unit && p.values == mine.values;
                    let theirs = there.properties.iter().find(|(p, _)| p.eq_ignore_ascii_case(f)).map(|(p, d)| (p.clone(), d.normalize()));
                    match theirs {
                        Some((as_there, p)) if !missing.contains(f) && !same(&p) => {
                            let form = |p: &crate::schema::Property| p.unit.clone().unwrap_or_else(|| if p.values.is_empty() { p.kind.clone() } else { format!("one of {}", p.values.iter().map(crate::ontology::yaml_words).collect::<Vec<_>>().join(", ")) });
                            fields.insert(as_there, json!(format!("<{} here, in {}: write it as {}>", blank(&crate::ontology::yaml_words(v), f), form(&mine), form(&p))));
                        }
                        Some((as_there, _)) => {
                            fields.insert(as_there, serde_json::to_value(v).unwrap_or(Json::Null));
                        }
                        None => {
                            fields.insert(f.clone(), serde_json::to_value(v).unwrap_or(Json::Null));
                        }
                    }
                }
                let k = row.iter().find(|(f, _)| f.eq_ignore_ascii_case(&key)).map(|(_, v)| crate::ontology::yaml_words(v)).unwrap_or_else(|| "<the row's key>".into());
                ops.push(json!({ "op": "set_row", "type": n, "key": k, "set": fields }));
            }
        }
        (ops, lacks)
    }

    /// One customer's table in somebody else's space: its name starts a part of the table's path. Only a space known to be
    /// a customer's, that nothing is built on, whose name is no other space's word; and never a table that carries this
    /// space's own name too, which is at home.
    fn point_to_its_customer(&mut self) {
        let a = self.around;
        let here = its_name(&a.id, &self.ont.manifest.name);
        // every space the caller opens counts, the business's own and the internal ones too
        let all: Vec<(&Place, Vec<String>)> = a.others.iter().map(|p| (p, whole_name(&p.id).into_iter().chain(whole_name(p.name())).collect())).collect();
        for p in a.others.iter().filter(|p| !p.base && a.whose(p) == Whose::Customers) {
            let mut name = whole_name(&p.id);
            if name.is_empty() {
                name = whole_name(p.name());
            }
            let within = |ws: &[String]| name.iter().all(|w| ws.contains(w));
            if name.is_empty() || (name.len() == 1 && name[0].chars().count() < 3) || within(&here) || all.iter().any(|(q, ws)| q.id != p.id && within(ws)) {
                continue;
            }
            let theirs = |table: &str| {
                let parts: Vec<Vec<String>> = table.split(['.', '/', ':']).map(lower).collect();
                let starts = |ws: &Vec<String>| ws.starts_with(&name) || (name.len() > 1 && ws.first() == Some(&name.concat()));
                parts.iter().any(starts) && !parts.iter().flatten().any(|w| here.contains(w))
            };
            let found: Vec<&str> = self.own.iter().filter(|t| t.source.as_ref().is_some_and(|s| theirs(&s.table))).map(|t| t.name.as_str()).collect();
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
                format!("{} named after {}, which has a space of its own here", if one { "It reads a table" } else { "They read tables" }, name.join(" ")),
                Some(format!("{} look{} like {}'s own. Shall I move {} to {}?", ticked(&found), if one { "s" } else { "" }, id, if one { "it" } else { "them" }, id)),
                patch(self.space(), vec![json!({ "op": "move", "names": list, "to": id, "reason": format!("These are {}'s own tables", id) })]),
                json!({ "label": "Move", "post": { "path": "/api/structure/move", "body": { "names": list, "to": id } } }),
            );
        }
    }

    /// Nobody said what a new space is for: the questions first.
    fn ask_first(&mut self) {
        let a = self.around;
        // somebody said it is our own, and nothing marks it: a customer key could still be let in
        if let Some(x) = a.said.answers.get("purpose").filter(|_| a.me.owner && a.said.whose() == Some(Whose::Ours) && self.here == Whose::Ours && !a.marked && !self.quiet("mark_internal")) {
            let (said, page) = a.who(x);
            let why = |by: &str| format!("{} said it is for your team only, and nothing stops somebody giving a customer key to it yet", by);
            let act = json!({ "label": "Mark it internal", "why": why(&page), "post": { "path": format!("/api/workspace/spaces/{}/internal", encoded(&a.id)), "body": { "on": true } } });
            self.add("mark_internal", &[], 84, format!("Mark {} internal", a.id), why(&said), Some(format!("Shall {} be marked internal, so no customer key can ever read it? You do it on the page: Settings › Workspace › Spaces", a.id)), json!({ "on_the_page": "Settings › Workspace › Spaces › Mark internal" }), act);
        }
        // the business's own space, or a base others build on: what it is for and who reads it is known
        if a.keeps_none || QUESTIONS.iter().any(|q| a.said.answer(q.0).is_some()) || self.quiet("ask_first") || self.own.len() > 12 || a.base() || self.here == Whose::Ours {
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

    /// Where data lives, saved as a note (W199, W173); once a source or a binding holds every system and every table it
    /// names, the note can go.
    fn notes(&mut self, notes: &[crate::source_notes::Note], diags: &[Diag]) {
        let owner = source_prefix(self.space());
        for n in notes.iter().filter(|n| !n.in_words && !self.around.said.aside("notes_as_sources", &n.entity)) {
            let missing = &n.missing;
            let name = [n.entity.as_str()];
            if n.covered {
                if self.around.said.aside("leftover_audit", &n.entity) {
                    continue;
                }
                // a dataset, a folder or an app it names besides: taking it out would lose those, so they are said first
                let left: Vec<&str> = n.left.iter().map(|s| s.as_str()).collect();
                let (why, ask) = if left.is_empty() {
                    (format!("Every system and table {} names is in your sources and on your entities now, so it says them a second time, and the two can drift apart", n.entity), format!("Is there anything in {} that the sources don't say yet? If not, shall I take it out?", n.entity))
                } else {
                    let them = if left.len() == 1 { "it" } else { "them" };
                    (format!("Every system and table {} names is in your sources and on your entities now. It also names {}, and no source says {}", n.entity, ticked(&left), them), format!("{} {} only in {}. Shall I say {} on a source first, or can {} go as it is?", ticked(&left), is_are(left.len()), n.entity, them, n.entity))
                };
                self.add(
                    "leftover_audit",
                    &name,
                    62,
                    format!("Take {} out", n.entity),
                    why,
                    Some(ask),
                    patch(self.space(), vec![json!({ "op": "set_retired", "kind": "entity", "name": n.entity, "since": today(), "why": "The sources say where the data is" })]),
                    go("Look at it", entity_page(&n.entity)),
                );
                continue;
            }
            let tables = n.tables_left();
            let ops: Vec<Json> = if missing.is_empty() && !self.ont.sources.is_empty() {
                // the systems are here, and tables it writes out are on no entity
                let from = if self.ont.sources.len() == 1 { self.ont.sources.keys().next().cloned().unwrap_or_default() } else { "<its source>".into() };
                tables.iter().take(IN_CALL).map(|t| json!({ "op": "set_source", "type": "<the entity its rows are>", "connection": from, "table": t })).collect()
            } else if missing.is_empty() {
                vec![json!({ "op": "add_source", "connection": "<a short name>", "kind": "<bigquery, google_sheets, …>", "status": "proposed" })]
            } else {
                missing.iter().map(|k| add_source(&owner, k, json!({ "status": "proposed" }))).collect()
            };
            let left: Vec<&str> = tables.iter().map(|s| s.as_str()).collect();
            // the sources it needs are here: what is still only in the note, by name
            if missing.is_empty() && !self.ont.sources.is_empty() {
                let one = left.len() == 1;
                self.add("notes_as_sources", &name, 90, format!("Connect what {} still holds", n.entity), format!("{} {} only in {} so far: no source or entity here holds {}", ticked(&left), is_are(left.len()), n.entity, if one { "it" } else { "them" }), Some(format!("Which entity's rows {} {}?", if one { "are in" } else { "are in each of" }, ticked(&left))), patch(self.space(), ops), go("Look at it", entity_page(&n.entity)));
                continue;
            }
            let said = if missing.is_empty() { None } else { Some(missing.iter().map(|k| crate::changelist::system_words(k)).collect::<Vec<_>>().join(" and ")) };
            self.add(
                "notes_as_sources",
                &name,
                90,
                format!("Make sources of what {} says", n.entity),
                format!("{} keeps {} as text, which nothing reads: with real sources, every entity can say which table it is", n.entity, said.as_deref().unwrap_or("where the data is")),
                Some(match &said {
                    Some(s) => format!("Which tables or sheets {} {} hold, and what is in each?", if missing.len() > 1 { "do" } else { "does" }, s),
                    None => "Which system holds the data, and which tables or sheets of it?".to_string(),
                }),
                patch(self.space(), ops),
                go("Add sources", "#sources".into()),
            );
        }
        let words_of: Vec<&str> = notes.iter().filter(|n| n.in_words).map(|n| n.entity.as_str()).collect();
        let other: Vec<&str> = diags.iter().filter(|d| d.code == "W173").filter_map(|d| d.subject.as_ref()).map(|s| s.name.as_str()).filter(|n| self.names.contains(n)).collect();
        let written: HashMap<&str, &crate::source_notes::Note> = notes.iter().map(|n| (n.entity.as_str(), n)).collect();
        for e in self.left("connect_tables", words_of.into_iter().chain(other).collect()) {
            let named = written.get(e).and_then(|n| n.tables.first().cloned());
            let table = named.clone().unwrap_or_else(|| "<the table>".into());
            let connection = if self.ont.sources.len() == 1 { self.ont.sources.keys().next().cloned().unwrap_or_default() } else { "<its source>".into() };
            // read out of words, so a person says it is the one
            let ask = match &named {
                Some(t) => format!("Are the rows of {} in {}?", e, t),
                None => format!("Which table or sheet holds {}?", e),
            };
            self.add("connect_tables", &[e], 82, format!("Connect {} to its table", e), format!("{} says where its rows are in words, and nothing reads words", e), Some(ask), patch(self.space(), vec![json!({ "op": "set_source", "type": e, "connection": connection, "table": table })]), go("Connect it", entity_page(e)));
        }
    }

    /// Entities with no table, and sources nothing reads.
    fn tables(&mut self, notes: &[crate::source_notes::Note]) {
        if self.around.is_base {
            return;
        }
        let parents: HashSet<&str> = self.ont.types.values().filter_map(|t| t.parent.as_deref()).collect();
        let notes: HashSet<&str> = notes.iter().map(|n| n.entity.as_str()).collect();
        let bare: Vec<&str> = self.own.iter().filter(|t| t.source.is_none() && t.sample.is_none() && t.rows_of.is_none() && !t.rows_are_kinds() && t.instances.is_empty() && !parents.contains(t.name.as_str()) && !notes.contains(t.name.as_str()) && !context_name(&t.name) && t.own_properties().count() >= 1).map(|t| t.name.as_str()).collect();
        let bare = self.in_hand(self.left("connect_tables", bare));
        let read: HashSet<&str> = self.ont.types.values().filter_map(|t| t.source.as_ref()).map(|s| s.connection.as_str()).chain(self.ont.types.values().flat_map(|t| t.copies.iter().map(|c| c.connection.as_str()))).chain(self.ont.metrics.values().filter_map(|m| m.source.as_ref()).map(|s| s.connection.as_str())).collect();
        let idle: Vec<&str> = self.ont.sources.iter().filter(|(k, s)| !s.file.starts_with("uses/") && !read.contains(k.as_str()) && !crate::mcp_source::is_mcp(s) && !s.kind.eq_ignore_ascii_case("website")).map(|(k, _)| k.as_str()).collect();
        let idle = self.left("connect_tables", idle);
        if self.systems_said(&bare) || self.named_in_words() {
            return;
        }
        let connection = idle.first().map(|s| s.to_string()).or_else(|| (self.ont.sources.len() == 1).then(|| self.ont.sources.keys().next().cloned()).flatten()).unwrap_or_else(|| "<its source>".into());
        let named_systems = self.around.said.answer("systems").is_some_and(|a| !says_none(&a.text) && !is_ready(&a.text, &["Nothing yet"]));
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

    /// Somebody said which systems hold the data, and the space has no source at all: each one first. Their own words to
    /// their own AI need no second answer; anybody else's, or a "no longer", are asked about.
    fn systems_said(&mut self, bare: &[&str]) -> bool {
        let Some(x) = self.around.said.answer("systems").filter(|_| self.ont.sources.is_empty() && !self.quiet("connect_tables")) else { return false };
        // the ready answers name three warehouses as examples, and say none
        let ready = ready_in("systems", &x.text);
        let said: String = x.text.split(';').filter(|p| !ready.iter().any(|r| plain(r) == plain(p))).collect::<Vec<_>>().join("; ");
        let mut found = crate::source_notes::systems_in(&said);
        let mut seen: HashSet<String> = HashSet::new();
        found.retain(|(_, k)| seen.insert(k.clone()));
        if found.is_empty() || says_none(&said) {
            return false;
        }
        let owner = source_prefix(self.space());
        let mut ops: Vec<Json> = found.iter().map(|(_, k)| add_source(&owner, k, json!({ "description": "<what it holds, in the user's words>" }))).collect();
        ops.extend(bare.iter().take(TO_FILL).map(|n| json!({ "op": "set_source", "type": n, "connection": "<its source>", "table": "<its table or tab>" })));
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        let doubt = words(&said).iter().any(|w| ["not", "no", "longer", "moved", "was", "used", "old", "instead", "without", "except", "maybe", "or", "leaving", "stopped"].contains(&w.as_str()));
        let ask = (!self.around.said.mine(x) || doubt).then(|| format!("Is the data in {}? What does each hold?", ticked(&names)));
        let (by, page) = self.around.who(x);
        let why = |by: &str| format!("{} said the data is there, and this space has no source: until it has, no entity can say which table it is", by);
        let mut act = go("Add sources", "#sources".into());
        act["why"] = json!(why(&page));
        self.add("connect_tables", &[], 86, format!("Add {} as {}", ticked(&names), if names.len() == 1 { "a source" } else { "sources" }), format!("{}. A source can be added while access still waits (`status: planned`)", why(&by)), ask, patch(self.space(), ops), act);
        true
    }

    /// Tables a source's description (or the caller's own answer about systems) names and no entity reads: an AI that knew
    /// them wrote them down as words. A table's name is enough to connect it, once a person says it is one: words are
    /// read, so they can be read wrong.
    fn named_in_words(&mut self) -> bool {
        let bound: HashSet<String> = self.ont.types.values().flat_map(|t| t.source.iter().map(|s| &s.table).chain(t.copies.iter().map(|c| &c.table))).map(|s| s.trim().to_lowercase()).chain(self.ont.metrics.values().filter_map(|m| m.source.as_ref()).map(|s| s.table.trim().to_lowercase())).collect();
        // each by its whole name and by every part after a dot, so one look finds it
        let tails: HashSet<&str> = bound.iter().flat_map(|b| b.match_indices('.').map(|(i, _)| &b[i + 1..]).chain([b.as_str()])).collect();
        let free = |t: &String| !tails.contains(t.to_lowercase().as_str());
        let read: HashSet<&str> = self.ont.types.values().flat_map(|t| t.source.iter().map(|s| s.connection.as_str()).chain(t.copies.iter().map(|c| c.connection.as_str()))).collect();
        let mut found: Vec<(String, String)> = Vec::new();
        for (name, s) in self.ont.sources.iter().filter(|(_, s)| !s.file.starts_with("uses/") && !crate::mcp_source::is_mcp(s) && !s.kind.eq_ignore_ascii_case("website")) {
            // a spreadsheet something reads already: a quoted name left over is the file's own, not one more tab
            let database = crate::warehouse::DATABASES.contains(&s.kind.to_lowercase().as_str());
            if !database && read.contains(name.as_str()) {
                continue;
            }
            found.extend(crate::source_notes::tables_named(&s.description).into_iter().filter(|t| database || !crate::source_notes::the_file_itself(&s.description, t)).filter(free).map(|t| (name.clone(), t)));
        }
        let databases: Vec<&String> = self.ont.sources.iter().filter(|(_, s)| crate::warehouse::DATABASES.contains(&s.kind.to_lowercase().as_str())).map(|(k, _)| k).collect();
        if let ([one], Some(a)) = (databases.as_slice(), self.around.said.answer("systems").filter(|a| self.around.said.mine(a))) {
            for t in crate::source_notes::tables_named(&a.text).into_iter().filter(|t| t.contains('.')).filter(free) {
                if !found.iter().any(|(_, x)| *x == t) {
                    found.push(((*one).clone(), t));
                }
            }
        }
        // an entity with no table whose description writes one out by the entity's own name (`BOOKINGS.APPOINTMENTS` on
        // Appointment), when one database here can hold it
        if let [one] = databases.as_slice() {
            let mut seen: HashSet<String> = found.iter().map(|(_, t)| t.to_lowercase()).collect();
            for t in self.own.iter().filter(|t| t.source.is_none() && t.sample.is_none() && t.instances.is_empty()) {
                if let Some(x) = crate::source_notes::own_table_in(&t.description, &t.name).filter(free).filter(|x| seen.insert(x.to_lowercase())) {
                    found.push(((*one).clone(), x));
                }
            }
        }
        found.retain(|(s, _)| !self.around.said.aside("connect_tables", s));
        let Some((first, _)) = found.first().cloned() else { return false };
        let mut ops: Vec<Json> = Vec::new();
        // the entity a table was made for: by its name, by its own words about the table, else the only one that ends alike
        let open: Vec<&TypeDef> = self.own.iter().copied().filter(|t| t.source.is_none() && t.sample.is_none()).collect();
        let said: Vec<(&str, Vec<String>)> = open.iter().map(|t| (t.name.as_str(), crate::source_notes::tables_named(&t.description).into_iter().chain(crate::source_notes::own_table_in(&t.description, &t.name)).collect())).collect();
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
        let why = format!("{} {} written down as words, and nothing reads words. A table's name is enough to connect it: its key and columns can come later, also while access waits. Fill in each description", ticked(&shown), is_are(shown.len()));
        let mut call = patch(self.space(), ops);
        if shown.len() > TO_FILL {
            call["and"] = json!(format!("the same two ops for {}", shown.iter().skip(TO_FILL).take(IN_CALL).copied().collect::<Vec<_>>().join(", ")));
        }
        let ask = if shown.len() == 1 { format!("Is {} the table to connect, and what is one row of it?", shown[0]) } else { format!("Are {} the tables to connect, and what is one row of each?", ticked(&shown)) };
        self.add("connect_tables", &sources, 86, title, why, Some(ask), call, go("Look at sources", format!("#sources/{}", encoded(&first))));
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
        let these: HashSet<&str> = names.iter().copied().collect();
        let tables: Vec<&str> = found.iter().filter(|(n, _)| these.contains(n)).map(|(_, t)| t.as_str()).collect();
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
        let named: Vec<&str> = diags.iter().filter(|d| d.code == "W103" || d.code == "W171").filter_map(|d| d.subject.as_ref()).filter_map(|s| self.names.get(s.name.as_str()).copied()).collect();
        let mut seen: HashSet<&str> = HashSet::new();
        let names: Vec<&str> = named.into_iter().filter(|n| seen.insert(n)).collect();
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
        let named: Vec<(&str, &str)> = diags.iter().filter(|d| d.code == "W116").filter_map(|d| d.pair.as_ref()).filter_map(|p| Some((p[0].strip_prefix("entity:")?, p[1].strip_prefix("entity:")?))).filter(|(x, y)| self.names.contains(x) && self.names.contains(y)).collect();
        // each one's own fields once: an entity can be in as many pairs as there are entities
        let mut own: HashMap<&str, HashSet<String>> = HashMap::new();
        for n in named.iter().flat_map(|(x, y)| [*x, *y]) {
            if let Some(t) = self.ont.types.get(n) {
                own.entry(n).or_insert_with(|| telling(t));
            }
        }
        let pairs: Vec<(String, String)> = named.into_iter().filter(|(x, y)| self.alike(x, y, &own)).map(|(x, y)| (x.to_string(), y.to_string())).collect();
        let more = pairs.len();
        for (b, a) in pairs.into_iter().filter(|(b, a)| !(self.around.said.aside("maybe_one", b) && self.around.said.aside("maybe_one", a))).take(1) {
            let call = patch(self.space(), vec![json!({ "op": "set_retired", "kind": "entity", "name": b, "since": today(), "use": a, "why": format!("The same as {}", a) })]);
            let why = if more > 1 { format!("They share most of their fields or read the same rows; {} pairs here do", more) } else { "They share most of their fields, or read the same rows, so an answer may come from either".to_string() };
            self.add("maybe_one", &[a.as_str(), b.as_str()], 54, format!("Decide whether {} and {} are one", a, b), why, Some(format!("Are {} and {} the same thing? If so, which name do you keep?", a, b)), call, go("Look at both", entity_page(&b)));
        }
    }

    /// Whether two entities share more than what everything has: the same table, or most of the fields that are their own.
    fn alike(&self, x: &str, y: &str, own: &HashMap<&str, HashSet<String>>) -> bool {
        let (Some(a), Some(b)) = (self.ont.types.get(x), self.ont.types.get(y)) else { return false };
        let table = |t: &TypeDef| t.source.as_ref().map(|s| (s.connection.to_lowercase(), s.table.trim().to_lowercase())).filter(|(_, t)| !t.is_empty());
        if table(a).is_some() && table(a) == table(b) {
            return true;
        }
        let (Some(fa), Some(fb)) = (own.get(x), own.get(y)) else { return false };
        let both = fa.intersection(fb).count();
        both >= 2 && both * 2 >= fa.len().min(fb.len())
    }

    /// A shape of the shared base that an entity here fits, and nothing links them.
    fn shapes(&mut self) {
        let shapes: Vec<&TypeDef> = self.ont.types.values().filter(|t| live(t) && t.file.starts_with("uses/") && t.parent.is_none() && t.own_properties().count() >= 2).take(300).collect();
        if shapes.is_empty() {
            return;
        }
        let norm = crate::learn::normalize_header;
        let fields = |t: &TypeDef| -> HashSet<String> { t.own_properties().map(|(n, _)| norm(n)).collect() };
        // each shape's fields, the ones that tell it apart, and the words of its name
        type Shape<'t> = (&'t TypeDef, HashSet<String>, HashSet<String>, Vec<String>);
        let theirs: Vec<Shape> = shapes.iter().map(|t| (*t, fields(t), telling(t), words(&t.name))).collect();
        let mine = own_words(self.space(), &self.ont.manifest.name);
        let mut found: Vec<(&str, &str, usize, usize)> = Vec::new();
        for t in self.own.iter().filter(|t| t.parent.is_none() && t.extends.is_none()).take(400) {
            if self.around.said.aside("shared_shape", &t.name) {
                continue;
            }
            let (f, own, w) = (fields(t), telling(t), words(&t.name));
            let bare: Vec<&String> = w.iter().filter(|x| !mine.contains(*x)).collect();
            let best = theirs
                .iter()
                .filter(|(s, ..)| s.name != t.name)
                // by the shape's own name, one shared field is enough; else most of the fields only such a thing has, never
                // the ones everything has (an Employee is no kind of Product for its id, name and status)
                .map(|(s, sf, st, sw)| (*s, sf.len(), sf.iter().filter(|x| f.contains(*x)).count(), bare.iter().copied().eq(sw.iter()), st.len(), st.iter().filter(|x| own.contains(*x)).count()))
                .filter(|(_, _, same, named, n, tell)| (*named && *same >= 1) || (*tell >= 3 && tell * 3 >= n * 2))
                .max_by_key(|(_, _, same, named, _, tell)| (*named, *tell, *same));
            if let Some((s, n, same, ..)) = best {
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
            // what somebody sets (a target, a budget) is typed in by nature
            if t.source.is_some() || t.rows_of.is_some() || t.instances.len() < 3 || words(&t.name).iter().any(|w| ["target", "goal", "budget", "plan", "quota", "forecast", "price", "rate"].contains(&w.as_str())) {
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
        self.add("typed_results", &names, 46, format!("Read {} from where {} from", ticked(&names), if names.len() == 1 { "it comes" } else { "they come" }), format!("The numbers were typed in, so each new one has to be typed too; if they come from {}, it can say where to read them each time", from), Some(format!("Where do the numbers in {} come from: {}, or somewhere else?", ticked(&names), from)), patch_like(self.space(), ops, &names), go("Look at it", entity_page(names[0])));
    }

    /// Tables are connected and nothing is defined to answer with.
    fn answers_wanted(&mut self) {
        let bound = self.own.iter().filter(|t| t.source.is_some()).count();
        if self.around.is_base || bound < 2 || !self.ont.metrics.is_empty() || !self.ont.questions.is_empty() || self.quiet("questions") {
            return;
        }
        let metric = json!({ "op": "add_metric", "metric": "<the number they ask for>", "description": "<what it counts, in their words>", "connection": "<its source>", "table": "<its table>", "measure": "<sum(spend)>" });
        let wanted = self.around.said.answer("questions").filter(|x| !says_none(&x.text));
        let mut act = go("Add a metric", "#logic".into());
        let (why, ask, call) = match wanted {
            None => (format!("{} tables are connected and no number is defined, so each AI would work one out its own way", bound), Some("Which three questions do you want answered every week?".to_string()), patch(self.space(), vec![metric])),
            Some(x) => {
                let (by, page) = self.around.who(x);
                let rest = "No number is defined yet, so each AI would work it out its own way";
                if ready_in("questions", &x.text).contains(&SUGGEST_THREE) {
                    act["why"] = json!(format!("{} asked for three to be suggested from the data. {}", page, rest));
                    (format!("{} asked for three to be suggested from the data. {}", by, rest), Some("From the tables here, these three look worth asking every week: <three questions>. Which shall I define?".to_string()), patch(self.space(), vec![metric]))
                } else if self.around.said.mine(x) {
                    let q = x.text.trim();
                    let first = q.split(['?', ';']).next().unwrap_or(q).trim().to_string();
                    let why = |by: &str| format!("{} said it must answer: {} {}", by, if q.ends_with(['?', '.', '!']) { q.to_string() } else { format!("{}.", q) }, rest);
                    act["why"] = json!(why(&page));
                    (why(&by), None, json!({ "tool": "can_answer", "args": { "space": self.space(), "question": format!("{}?", first) } }))
                } else {
                    // somebody else's words are read where they are, never passed on as this user's
                    (format!("{} said which questions it must answer (`answered` in needs_you). {}", by, rest), Some(format!("{} wrote down what this space must answer. Shall I define the numbers for it?", by)), patch(self.space(), vec![metric]))
                }
            }
        };
        if wanted.is_some_and(|x| !self.around.said.mine(x)) {
            act["why"] = json!(why.replace(" (`answered` in needs_you)", ""));
        }
        self.add("questions", &[], if wanted.is_some() { 60 } else { 40 }, "Define the numbers people ask for".into(), why, ask, call, act);
    }

    /// The customer's name on every entity of the customer's own space.
    fn names(&mut self) {
        let mine = whole_name(self.space());
        if self.here != Whose::Customers || mine.is_empty() || self.quiet("name_repeated") {
            return;
        }
        // cut at the end of the last of its words as written: `WilliamsOrder` is Order, `sOrder` never
        let short = |n: &'a str| -> Option<&'a str> {
            let ws = written(n);
            let many = if mine.iter().enumerate().all(|(i, w)| ws.get(i).is_some_and(|x| x.to_lowercase() == *w)) { mine.len() } else { usize::from(ws.first().is_some_and(|x| x.to_lowercase() == mine.concat())) };
            let next = ws.get(many).filter(|_| many > 0)?;
            // both are slices of the name
            Some(&n[next.as_ptr() as usize - n.as_ptr() as usize..])
        };
        let named: Vec<(&str, &str)> = self.own.iter().filter_map(|t| short(t.name.as_str()).map(|s| (t.name.as_str(), s))).collect();
        if named.len() < 3 || named.len() * 4 < self.own.len() * 3 {
            return;
        }
        let (long, short) = named[0];
        let cut = long[..long.len() - short.len()].trim_end_matches(['_', '-', ' ']);
        // nothing here renames an entity in one call: the rule is for what comes next, here and in the next customer's space
        self.add("name_repeated", &[], 20, format!("Leave \"{}\" out of the names", cut), format!("This whole space is {}'s, and {} of its {} entities say so again: {} reads better, and matches the other spaces", self.space(), named.len(), self.own.len(), short), Some(format!("Shall new entities here be called {} rather than {}?", short, long)), patch(self.space(), vec![json!({ "op": "suggest_house_rule", "rule": "In a customer's own space, leave the customer's name out of entity names", "reason": format!("{} of {} entities in {} start with it", named.len(), self.own.len(), self.space()) })]), go("Look at the names", "#entities".into()));
    }
}

#[cfg(test)]
#[path = "advice_tests.rs"]
mod tests;
