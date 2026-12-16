//! People: who owns and decides things in a space (specs/2026-11-27-people-areas-graph.md, Part 1).
//!
//! Names only: no emails, no logins, no roles. The list is worked out on every call from what the
//! space already says (owner fields, `trust.yaml`'s `by`, the activity log, git authors), plus
//! `people.yaml` for what can't be worked out: other spellings, team or person, "left", and pairs
//! that are not the same person. Agents are never people.

use crate::ontology::Ontology;
use crate::schema::{PeopleFile, Person};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use serde_json::{json, Value as Json};

/// The people file, at the root of the space. Written by Lorefile only.
pub const FILE: &str = "people.yaml";

/// The kinds of thing that have an owner, in the order the page lists them.
pub const OWNED: [&str; 4] = ["metric", "guardrail", "entity", "function"];

/// An area's owner and its reviewer (screen-gaps batch 4) also count as owning: kinds of their own
/// in `owners`, `One::owns` and a rename's counts, and keys of `owns` only when someone has one.
pub const AREA_OWNER: &str = "area";
pub const AREA_REVIEWER: &str = "reviews";

/// The owner name rule (decision 13 and Part 1): the page's name rule plus `&` and `/`, up to 60
/// characters, never "agent" or the word "via", and no `@` (addresses keep working where they are
/// written, but a new owner is a name). Returns the trimmed name.
pub fn owner_ok(name: &str) -> Result<String, String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return Err("type a name: a person (\"Priya\") or a team (\"Growth team\")".into());
    }
    if n.chars().count() > 60 {
        return Err("a name is at most 60 characters".into());
    }
    if n.contains('@') {
        return Err("owners are names, not addresses: write \"Finance team\", not finance@…".into());
    }
    if !n.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\'' | '_' | '&' | '/')) {
        return Err(format!("`{}`: a name uses letters, digits, spaces and . - ' _ & / only", n));
    }
    let low = n.to_lowercase();
    if low.contains("agent") || low.split_whitespace().any(|w| w == "via") {
        return Err("an owner is a person or a team, never an agent".into());
    }
    Ok(n)
}

fn deaccent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' | 'ţ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'ß' => 's',
        other => other,
    }
}

/// The key two spellings of one person share: trimmed, spaces folded, lower case, no accents.
/// "Vinay ", "vinay" and "Vínay" are one person.
pub fn fold(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().chars().map(deaccent).collect()
}

/// `fold` with spaces and punctuation gone: "vinaykarode" (a machine's git name) and "Vinay Karode".
fn squash(name: &str) -> String {
    fold(name).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// `squash(name) == squashed`, without making the squashed name when `name` is plain ASCII (0.4.24): what a sign-in
/// is matched against every name with. ASCII folds to its lower case, letter by letter, and keeps no accent.
fn squashes_to(name: &str, squashed: &str) -> bool {
    if !name.is_ascii() {
        return squash(name) == squashed;
    }
    name.bytes().filter(u8::is_ascii_alphanumeric).map(|b| b.to_ascii_lowercase()).eq(squashed.bytes())
}

/// The `people.yaml` entry that holds the names that are not people (0.4.19): a document, an archive, a form or a
/// company someone wrote in a decision's `by`. Its `also` lists them; the People page leaves them out and says them
/// in one line. Format 5 is frozen, so it is an ordinary entry: an older 0.4 copy shows one row, "Not a person",
/// with those names as its other spellings, which reads right.
pub const NOT_PEOPLE: &str = "Not a person";

/// Whether a `people.yaml` entry is the one for names that are not people.
pub fn holds_not_people(p: &Person) -> bool {
    fold(&p.name) == fold(NOT_PEOPLE)
}

/// "priyashah at harborpine.example", the name a sign-in gives (an address, its `@` said " at "): its first
/// part, "priyashah". `None` for any other name.
pub fn signin_local(name: &str) -> Option<&str> {
    let (local, domain) = name.trim().split_once(" at ")?;
    let domain_ok = domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let local_ok = !local.is_empty() && !local.contains(char::is_whitespace);
    (domain_ok && local_ok).then_some(local)
}

/// The person a sign-in name is (0.4.21), as People folds one in (`fold_signins`): of `names`, the one full name
/// (two words or more, not a sign-in itself) that spells its first part, "priyashah at harborpine.example" → "Priya
/// Shah". `None` when no name, or more than one, spells it: Lorefile guesses nothing more.
pub fn signin_person(names: &[String], signin: &str) -> Option<String> {
    let local = squash(signin_local(signin)?);
    // another sign-in that spells the same name ("priya.shah at evil.example" beside "priyashah at
    // harborpine.example"): neither is anyone's, as People folds neither in (0.4.21 review)
    if names.iter().any(|n| signin_local(n).is_some_and(|l| squash(l) == local) && fold(n) != fold(signin)) {
        return None;
    }
    // the squashed form first: it rules out almost every name without making a new string
    let mut found: Vec<&String> = names.iter().filter(|n| !local.is_empty() && signin_local(n).is_none() && squashes_to(n, &local) && fold(n).split_whitespace().count() >= 2).collect();
    found.dedup_by(|a, b| fold(a) == fold(b));
    match found.as_slice() {
        [one] => Some(one.trim().to_string()),
        _ => None,
    }
}

/// Everyone People names who is a person, not a team, by their main name, and every sign-in it has seen (0.4.21):
/// what `signin_person` looks in. The sign-ins only tell it when two of them spell one name.
pub fn named(ont: &Ontology) -> Vec<String> {
    let book = Book::of(ont);
    let mut out: Vec<String> = ont.people_seen().people.iter().filter(|p| !p.team).flat_map(|p| std::iter::once(p.name.clone()).chain(p.signins.iter().cloned())).collect();
    if let Some(f) = ont.people.as_ref() {
        out.extend(f.people.iter().filter(|p| !holds_not_people(p) && !book.is_team(&p.name)).map(|p| p.name.trim().to_string()));
    }
    // each name folded once, not at every comparison (a stable sort, as `sort_by_key` is)
    out.sort_by_cached_key(|n| fold(n));
    out.dedup_by(|a, b| fold(a) == fold(b));
    out
}

/// "finance@northstar.example" → "Finance team", as the page has always shown addresses.
pub fn shown(name: &str) -> String {
    match name.split_once('@') {
        Some((local, _)) => {
            let w = local.replace('_', " ");
            let mut c = w.chars();
            let first: String = c.next().map(|f| f.to_uppercase().collect()).unwrap_or_default();
            format!("{}{} team", first, c.as_str())
        }
        None => name.trim().to_string(),
    }
}

/// The `people.yaml` entry a name belongs to: by its name or one of its other spellings. It reads the whole file:
/// for many names, look them up in a `Book` (`entry_in` for a loaded space).
pub fn entry_for<'a>(file: Option<&'a PeopleFile>, name: &str) -> Option<&'a Person> {
    let k = fold(name);
    file?.people.iter().find(|p| fold(&p.name) == k || p.also.iter().any(|a| fold(a) == k))
}

/// `entry_for` in a loaded space, looked up in its `people.yaml` index (0.4.24).
pub fn entry_in<'a>(ont: &'a Ontology, name: &str) -> Option<&'a Person> {
    Book::of(ont).entry(name)
}

/// `people.yaml` by name (0.4.24): each entry under the fold of its name and of each other spelling, worked out once,
/// so a name is looked up, never found by reading the whole list. A space that named 10,000 people read the list
/// for every name it met, and its first answer took over two minutes.
#[derive(Debug, Default)]
pub struct Index {
    /// The first entry, in the file's order, whose name or other spelling has this fold: what `entry_for` finds.
    first: HashMap<String, usize>,
    /// Each entry's name, folded.
    names: Vec<String>,
    /// The first entry whose own name has this fold.
    by_name: HashMap<String, usize>,
    /// The entries, in order, that list this fold as another spelling; never the one for names that are not people.
    also_of: HashMap<String, Vec<usize>>,
    /// Every name and other spelling of the entries that are people: all but the one for names that are not people.
    people: HashSet<String>,
    /// The other spellings of the entry for names that are not people.
    not_people: HashSet<String>,
}

impl Index {
    pub fn new(file: Option<&PeopleFile>) -> Index {
        let mut ix = Index::default();
        let not = fold(NOT_PEOPLE);
        for (i, p) in file.map(|f| f.people.as_slice()).unwrap_or_default().iter().enumerate() {
            let name = fold(&p.name);
            // `holds_not_people`, with the name folded once
            let held = name == not;
            ix.first.entry(name.clone()).or_insert(i);
            ix.by_name.entry(name.clone()).or_insert(i);
            if !held {
                ix.people.insert(name.clone());
            }
            for a in &p.also {
                let a = fold(a);
                ix.first.entry(a.clone()).or_insert(i);
                if held {
                    ix.not_people.insert(a);
                } else {
                    let v = ix.also_of.entry(a.clone()).or_default();
                    if v.last() != Some(&i) {
                        v.push(i);
                    }
                    ix.people.insert(a);
                }
            }
            ix.names.push(name);
        }
        ix
    }
}

/// A `people.yaml` and its `Index`: what People looks names up in.
#[derive(Clone, Copy)]
pub struct Book<'a> {
    file: Option<&'a PeopleFile>,
    index: &'a Index,
}

impl<'a> Book<'a> {
    /// A loaded space's, its index built once (`Ontology::people_lookups`).
    pub fn of(ont: &'a Ontology) -> Book<'a> {
        Book { file: ont.people.as_ref(), index: &ont.people_lookups().index }
    }

    /// A file's, with the index built from that same file.
    pub fn new(file: Option<&'a PeopleFile>, index: &'a Index) -> Book<'a> {
        Book { file, index }
    }

    /// `entry_for`, looked up.
    pub fn entry(&self, name: &str) -> Option<&'a Person> {
        self.entry_folded(&fold(name))
    }

    fn entry_folded(&self, k: &str) -> Option<&'a Person> {
        let i = *self.index.first.get(k)?;
        self.file?.people.get(i)
    }

    /// Who People counts a name as: the fold of its entry's name when it has one, else its own fold.
    fn key_of(&self, name: &str) -> String {
        let k = fold(name);
        match self.index.first.get(&k) {
            Some(i) => self.index.names[*i].clone(),
            None => k,
        }
    }

    /// Team or person, in order: `people.yaml` says so; an address; the whole word "team"; else a person.
    pub fn is_team(&self, name: &str) -> bool {
        let k = fold(name);
        if let Some(t) = self.entry_folded(&k).and_then(|p| p.team) {
            return t;
        }
        name.contains('@') || k.split(|c: char| !c.is_alphanumeric()).any(|w| w == "team")
    }
}

/// What People looks names up in for one loaded space (0.4.24), worked out the first time it is asked
/// (`Ontology::people_lookups`): `people.yaml` by name, and every owner spelling by its fold.
#[derive(Debug, Default)]
pub struct Lookups {
    index: Index,
    spellings: Spellings,
}

impl Lookups {
    pub fn of(ont: &Ontology) -> Lookups {
        Lookups { index: Index::new(ont.people.as_ref()), spellings: spellings_by_fold(&owners(ont)) }
    }
}

/// Whether People already has a name, by its fold: an owner or a reviewer, or an entry of `people.yaml` by its name
/// or another spelling, never the entry for names that are not people (W181's question, looked up).
pub fn knows(ont: &Ontology, folded: &str) -> bool {
    let l = ont.people_lookups();
    l.spellings.contains_key(folded) || l.index.people.contains(folded)
}

/// Whether a name, by its fold, is one someone marked "Not a person" (W181).
pub fn marked_not_person(ont: &Ontology, folded: &str) -> bool {
    ont.people_lookups().index.not_people.contains(folded)
}

/// A `by` from trust.yaml, history or the activity log, as a person's name: `None` for agents,
/// connections, anyone said "via MCP" or "via API", the anonymous "person via page", and the
/// machine author "Lorefile".
pub fn person_from_by(by: &str) -> Option<String> {
    let low = by.to_lowercase();
    if low.contains("agent") || low.contains("via mcp") || low.contains("via api") || low.contains("connection") {
        return None;
    }
    let who = crate::trust::who_said(by);
    if who == "a person" || who == "an agent" || who.eq_ignore_ascii_case("lorefile") || who.trim().is_empty() {
        return None;
    }
    Some(who)
}

/// Every owner field the space has: (kind, item name, owner as written, file).
pub fn owners(ont: &Ontology) -> Vec<(&'static str, String, String, String)> {
    let mut out = Vec::new();
    for m in ont.metrics.values().filter(|m| !m.owner.trim().is_empty()) {
        out.push(("metric", m.name.clone(), m.owner.trim().to_string(), m.file.clone()));
    }
    for c in ont.constraints.values().filter(|c| !c.owner.trim().is_empty()) {
        out.push(("guardrail", c.id.clone(), c.owner.trim().to_string(), c.file.clone()));
    }
    for t in ont.types.values().filter(|t| !t.owner.trim().is_empty()) {
        out.push(("entity", t.name.clone(), t.owner.trim().to_string(), t.file.clone()));
    }
    for f in ont.functions.values().filter(|f| !f.owner.trim().is_empty()) {
        out.push(("function", f.name.clone(), f.owner.trim().to_string(), f.file.clone()));
    }
    // each area's own owner and reviewer, as ontology.yaml writes them (a sub-area's, by its path)
    for (area, owner, reviewer) in crate::areas::written(ont) {
        if let Some(o) = owner {
            out.push((AREA_OWNER, area.clone(), o, "ontology.yaml".to_string()));
        }
        if let Some(r) = reviewer {
            out.push((AREA_REVIEWER, area, r, "ontology.yaml".to_string()));
        }
    }
    out
}

/// The names an action's `requires_approval_from` gives, as a person reads them: each clause
/// (split at `;`) up to its condition ("Deal Desk above $250k" → Deal Desk, "the VP Sales for
/// strategic accounts" → VP Sales). Only what reads as a name counts: at most six words, and no
/// sentence ("the tower decides", "Sales is notified when…", "with the data protection officer").
/// A clause that says nobody names nobody.
pub fn approver_names(text: &str) -> Vec<String> {
    const CUT: [&str; 22] = [" above ", " below ", " over ", " under ", " if ", " for ", " up to ", " when ", " unless ", " except ", " otherwise ", " within ", " in its ", " in their ", " (", ",", ". ", " beyond ", " out of hours", " outside ", " at night", " instead "];
    const NOT_A_NAME: [&str; 52] = [
        "is", "are", "was", "be", "may", "must", "can", "does", "do", "it", "them", "as", "only", "first", "whose", "who", "which", "that", "then", "answers",
        "decides", "records", "confirms", "told", "notified", "publishes", "cancels", "applies", "grants", "refuses", "issues", "agrees", "closes", "takes",
        "asks", "sends", "signs", "accepts", "plans", "raises", "declares", "gives", "sets", "opens", "starts", "hands", "logs", "reports", "scans", "proposes", "overrides", "approves",
    ];
    let mut out: Vec<String> = Vec::new();
    // "the operating airline or its ground handler" is two who may approve: each its own clause
    for part in text.split(';').flat_map(|c| c.split(" or ")) {
        // a space after it, so a condition at the very end ("Support Lead below") is cut too
        let p = format!("{} ", part.split_whitespace().collect::<Vec<_>>().join(" "));
        let low = p.to_lowercase();
        if low.trim().is_empty() || ["nobody", "none", "no one", "n/a", "-"].iter().any(|w| low.trim() == *w || low.starts_with(&format!("{} ", w)) || low.starts_with(&format!("{}:", w))) {
            continue;
        }
        // found in `p` itself: lowercasing changes some letters' length (ẞ, the Kelvin sign)
        let mut end = p.len();
        for c in CUT {
            if let Some((i, _)) = crate::ontology::find_ci(&p, c, 0) {
                end = end.min(i);
            }
        }
        let mut name = p[..end].trim().trim_end_matches('.').trim().to_string();
        for article in ["the ", "The "] {
            if let Some(rest) = name.strip_prefix(article) {
                name = rest.to_string();
            }
        }
        let words: Vec<String> = name.split_whitespace().map(|w| w.to_lowercase()).collect();
        let opens = |w: &str| ["on", "at", "in", "by", "for", "with", "out", "its", "their", "whoever", "anyone", "both", "if", "when", "otherwise"].contains(&w);
        // a possessive alone ("the airline's, through its own system") names no one
        let possessive = words.last().map(|w| w.ends_with("'s") || w.ends_with("’s")).unwrap_or(false);
        if words.is_empty() || words.len() > 6 || possessive || opens(&words[0]) || words.iter().any(|w| NOT_A_NAME.contains(&w.as_str())) {
            continue;
        }
        if let Ok(n) = owner_ok(&name) {
            if !out.iter().any(|x| fold(x) == fold(&n)) {
                out.push(n);
            }
        }
    }
    out
}

/// The names that approve one action, once each in the order written: each entry's `by` names
/// exactly as written (format 5, spec A8), and a `by` that still reads as a sentence read the old way
/// (`approver_names`). "none", "no one" and the like name nobody, as `nobody` does.
pub fn action_approvers(a: &crate::schema::ActionDef) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for e in &a.approvals {
        for n in e.names() {
            let got = if crate::migrate::reads_as_sentence(&n) {
                approver_names(&n)
            } else if ["none", "no one", "n/a", "-"].iter().any(|w| n.trim().eq_ignore_ascii_case(w)) {
                Vec::new()
            } else {
                vec![n.split_whitespace().collect::<Vec<_>>().join(" ")]
            };
            for f in got {
                if !names.iter().any(|x| fold(x) == fold(&f)) {
                    names.push(f);
                }
            }
        }
    }
    names
}

/// Every action and the names that approve it, in the order of the files (`action_approvers`).
pub fn approvals(ont: &Ontology) -> Vec<(String, Vec<String>)> {
    ont.actions.values().map(|a| (a.name.clone(), action_approvers(a))).filter(|(_, n)| !n.is_empty()).collect()
}

/// One person (or team) as the page and `describe` show them.
#[derive(Debug, Clone, Default)]
pub struct One {
    pub name: String,
    pub team: bool,
    /// Other spellings: from `people.yaml` and every spelling seen that isn't the main one.
    pub also: Vec<String>,
    pub left: Option<String>,
    pub owns: IndexMap<&'static str, Vec<String>>,
    /// The actions whose `requires_approval_from` names them (People #3).
    pub approves: Vec<String>,
    /// The definitions whose `decided:` names them as who decided (format 4): "metric revenue".
    pub made: Vec<String>,
    pub decided: usize,
    pub last_seen: Option<String>,
    pub seen_in: Vec<&'static str>,
    /// How often each spelling was seen, for the main name.
    spellings: IndexMap<String, (usize, bool)>,
    /// The sign-in names folded into this person (0.4.19): shown, never written to `people.yaml` by a rename, a
    /// merge or "Not a person", so a person decides what is kept.
    pub signins: Vec<String>,
    pub notes: Vec<String>,
}

impl One {
    pub fn owns_count(&self) -> usize {
        self.owns.values().map(|v| v.len()).sum()
    }

    /// "1 metric · 2 guardrails · 1 area", or "nothing" (the areas they review are said apart).
    pub fn owns_words(&self) -> String {
        let parts: Vec<String> = OWNED.iter().chain(std::iter::once(&AREA_OWNER)).filter_map(|k| self.owns.get(k).filter(|v| !v.is_empty()).map(|v| plural(v.len(), k))).collect();
        if parts.is_empty() { "nothing".into() } else { parts.join(" · ") }
    }

    /// Everything they answer for, with its verbs: "owns 1 metric · reviews 2 areas · approves
    /// 14 actions"; `None` when nothing.
    pub fn does_words(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let owns = self.owns_words();
        if owns != "nothing" {
            parts.push(format!("owns {}", owns));
        }
        if let Some(r) = self.owns.get(AREA_REVIEWER).filter(|v| !v.is_empty()) {
            parts.push(format!("reviews {}", plural(r.len(), "area")));
        }
        if !self.approves.is_empty() {
            parts.push(format!("approves {}", plural(self.approves.len(), "action")));
        }
        if !self.made.is_empty() {
            parts.push(format!("decided {}", plural(self.made.len(), "definition")));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub fn to_json(&self) -> Json {
        let mut owns: serde_json::Map<String, Json> = OWNED.iter().map(|k| (k.to_string(), json!(self.owns.get(k).cloned().unwrap_or_default()))).collect();
        // an area they own or review: only when there is one, so a space without stewards reads as before
        for k in [AREA_OWNER, AREA_REVIEWER] {
            if let Some(v) = self.owns.get(k).filter(|v| !v.is_empty()) {
                owns.insert(k.to_string(), json!(v));
            }
        }
        let mut j = json!({
            "name": self.name, "kind": if self.team { "team" } else { "person" }, "also": self.also, "left": self.left,
            "owns": owns, "owns_words": self.owns_words(), "owns_count": self.owns_count(), "decided": self.decided,
            "last_seen": self.last_seen, "seen_in": self.seen_in, "notes": self.notes, "shown": shown(&self.name),
        });
        if !self.approves.is_empty() {
            j["approves"] = json!(self.approves);
        }
        if !self.made.is_empty() {
            j["made_decisions"] = json!(self.made);
        }
        if let Some(w) = self.does_words() {
            j["does_words"] = json!(w);
        }
        if !self.signins.is_empty() {
            j["signs_in_as"] = json!(self.signins);
        }
        j
    }
}

pub fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {}", word)
    } else if let Some(stem) = word.strip_suffix('y') {
        format!("{} {}ies", n, stem)
    } else {
        format!("{} {}s", n, word)
    }
}

/// Everything the People screen shows, worked out from the space.
#[derive(Debug, Clone, Default)]
pub struct Derived {
    pub people: Vec<One>,
    pub unowned: IndexMap<&'static str, Vec<String>>,
    pub same_person: Vec<[String; 2]>,
    /// Names someone marked "Not a person" (0.4.19): kept in `people.yaml`, left out of `people`.
    pub not_people: Vec<String>,
    /// `find`'s lookup (0.4.24): the first of `people` each spelling's fold belongs to, built the first time it asks.
    found: std::sync::OnceLock<HashMap<String, usize>>,
}

impl Derived {
    /// The person a written name is: their entry, by any of their spellings.
    pub fn find(&self, name: &str) -> Option<&One> {
        let found = self.found.get_or_init(|| {
            let mut m: HashMap<String, usize> = HashMap::new();
            for (i, p) in self.people.iter().enumerate() {
                for n in std::iter::once(&p.name).chain(p.also.iter()).chain(p.signins.iter()) {
                    m.entry(fold(n)).or_insert(i);
                }
            }
            m
        });
        found.get(&fold(name)).and_then(|i| self.people.get(*i))
    }

    pub fn to_json(&self) -> Json {
        let unowned: serde_json::Map<String, Json> = self.unowned.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        json!({ "people": self.people.iter().map(|p| p.to_json()).collect::<Vec<_>>(), "unowned": unowned, "same_person": self.same_person, "not_people": self.not_people })
    }
}

/// Where else a name was seen than in owner fields, for `derive`: (name as written, where, date).
pub struct Seen {
    pub name: String,
    pub source: &'static str,
    pub at: Option<String>,
}

/// The list for one space. `extra` holds the names from the activity log and git history, each
/// already turned into a person's name (see `person_from_by`); trust.yaml is read here.
pub fn derive(ont: &Ontology, extra: &[Seen]) -> Derived {
    let (people, unowned) = everyone(ont, extra);
    let same_person = same_person(&people, ont.people.as_ref());
    let not_people = ont.people.as_ref().and_then(|f| f.people.iter().find(|p| holds_not_people(p))).map(|p| p.also.clone()).unwrap_or_default();
    Derived { people, unowned, same_person, not_people, ..Default::default() }
}

/// Everyone who owns, reviews or approves something, as `derive` names them, without the "same
/// person?" pairs: what `search` finds owners in (screen-gaps batch 5).
pub fn answering(ont: &Ontology) -> Vec<One> {
    everyone(ont, &[]).0.into_iter().filter(|p| p.does_words().is_some()).collect()
}

/// `derive`'s list and what nobody owns.
fn everyone(ont: &Ontology, extra: &[Seen]) -> (Vec<One>, IndexMap<&'static str, Vec<String>>) {
    let file = ont.people.as_ref();
    // names are looked up in people.yaml's index, each once (0.4.24): never by reading the file for every name
    let book = Book::of(ont);
    // key → person; the key is the people.yaml entry's fold when there is one, else the name's fold. `see` returns
    // where the person is in the map, so its caller adds to the same person without looking the name up again
    let mut map: IndexMap<String, One> = IndexMap::new();
    let see = |map: &mut IndexMap<String, One>, name: &str, source: &'static str, is_owner: bool, at: Option<&str>| -> usize {
        let e = map.entry(book.key_of(name));
        let i = e.index();
        let e = e.or_default();
        let s = e.spellings.entry(name.trim().to_string()).or_insert((0, false));
        s.0 += 1;
        s.1 |= is_owner;
        if !e.seen_in.contains(&source) {
            e.seen_in.push(source);
        }
        if let Some(at) = at.map(|a| a.get(..10).unwrap_or(a).to_string()) {
            if e.last_seen.as_deref().map(|l| at.as_str() > l).unwrap_or(true) {
                e.last_seen = Some(at);
            }
        }
        i
    };
    // people.yaml first, so someone nobody mentions is still listed ("owns nothing")
    if let Some(f) = file {
        for p in &f.people {
            let e = map.entry(fold(&p.name)).or_default();
            e.spellings.entry(p.name.trim().to_string()).or_insert((0, false));
            if !e.seen_in.contains(&"people.yaml") {
                e.seen_in.push("people.yaml");
            }
        }
    }
    let mut unowned: IndexMap<&'static str, Vec<String>> = IndexMap::new();
    let all_owners = owners(ont);
    for (kind, item, who, _) in &all_owners {
        let i = see(&mut map, who, "owner", true, None);
        map[i].owns.entry(kind).or_default().push(item.clone());
    }
    for m in ont.metrics.values().filter(|m| m.owner.trim().is_empty()) {
        unowned.entry("metric").or_default().push(m.name.clone());
    }
    for c in ont.constraints.values().filter(|c| c.owner.trim().is_empty()) {
        unowned.entry("guardrail").or_default().push(c.id.clone());
    }
    // trust.yaml: who stands behind each grade, and who said a pair differs on purpose
    if let Some(book) = &ont.trust {
        for k in crate::trust::Kind::ALL {
            for r in crate::trust::entries(book, k).values() {
                if let Some(n) = person_from_by(&r.by) {
                    let i = see(&mut map, &n, "trust", false, Some(&r.at));
                    map[i].decided += 1;
                }
            }
        }
        for d in &book.distinct {
            if let Some(n) = person_from_by(&d.by) {
                let i = see(&mut map, &n, "trust", false, Some(&d.at));
                map[i].decided += 1;
            }
        }
    }
    for s in extra {
        see(&mut map, &s.name, s.source, false, s.at.as_deref());
    }
    // who approves which actions (People #3): named in `requires_approval_from`
    for (action, names) in approvals(ont) {
        for n in names {
            let i = see(&mut map, &n, "approval", false, None);
            let e = &mut map[i];
            if !e.approves.contains(&action) {
                e.approves.push(action.clone());
            }
        }
    }
    // who decided which definitions (format 4): `decided:` names them, as owners are named
    for d in crate::decisions::all(ont) {
        if d.by.trim().is_empty() || owner_ok(d.by.trim()).is_err() {
            continue;
        }
        let i = see(&mut map, d.by.trim(), "decision", false, if d.at.is_empty() { None } else { Some(d.at.as_str()) });
        let e = &mut map[i];
        let what = format!("{} {}", d.on, d.name);
        if !e.made.contains(&what) {
            e.made.push(what);
        }
    }
    fold_signins(&mut map, &book);
    let mut people: Vec<One> = map
        .into_values()
        // the names someone said are not people (0.4.19): in people.yaml, never in the list, unless one owns,
        // reviews or approves something (an owner written since), which is listed and said
        .filter(|e| !(e.spellings.keys().any(|s| book.entry(s).is_some_and(holds_not_people)) && e.owns_count() == 0 && e.approves.is_empty()))
        .map(|mut e| {
            let entry = e.spellings.keys().find_map(|s| book.entry(s)).cloned();
            e.name = match &entry {
                Some(p) => p.name.trim().to_string(),
                // a name over a sign-in's (0.4.19), then the spelling used most, then one written in an owner field,
                // then alphabetical
                None => {
                    let mut sp: Vec<(&String, &(usize, bool))> = e.spellings.iter().collect();
                    sp.sort_by(|a, b| signin_local(a.0).is_some().cmp(&signin_local(b.0).is_some()).then(b.1 .0.cmp(&a.1 .0)).then(b.1 .1.cmp(&a.1 .1)).then(a.0.cmp(b.0)));
                    sp.first().map(|(s, _)| s.to_string()).unwrap_or_default()
                }
            };
            let mut also: Vec<String> = entry.as_ref().map(|p| p.also.clone()).unwrap_or_default();
            for s in e.spellings.keys() {
                if s != &e.name && !also.iter().any(|a| a == s) && !e.signins.contains(s) {
                    also.push(s.clone());
                }
            }
            e.also = also;
            if entry.as_ref().is_some_and(holds_not_people) {
                e.notes.push("marked Not a person, but owns or approves something: give that a person or a team".into());
            }
            e.left = entry.as_ref().and_then(|p| p.left.clone());
            e.team = book.is_team(&e.name);
            let f = fold(&e.name);
            if matches!(f.as_str(), "tbd" | "none" | "?" | "n/a" | "nobody" | "todo" | "-") {
                e.notes.push("this isn't a person: name a real owner".into());
            } else if e.name.contains(',') || fold(&e.name).split_whitespace().any(|w| w == "and") && !e.team {
                e.notes.push("looks like two names: owners are one person or one team".into());
            }
            e
        })
        .filter(|e| !e.name.is_empty())
        .collect();
    // most owned first, then most approved, then by name: each name lower-cased once (a stable sort, as before)
    people.sort_by_cached_key(|p| (std::cmp::Reverse(p.owns_count()), std::cmp::Reverse(p.approves.len()), p.name.to_lowercase()));
    (people, unowned)
}

/// One person, not two (0.4.19): a name seen only as a sign-in ("priyashah at harborpine.example") joins the one
/// person whose name is its first part once spaces and punctuation go ("Priya Shah"). Nothing is guessed: only an
/// exact match, a person's full name (two words or more, never a team), one person who has it, and one sign-in
/// that spells it (two accounts spelling one name stay apart, for a person to say). The sign-in is kept apart
/// (`signins`): shown, and never written to `people.yaml` by a rename, a merge or "Not a person".
fn fold_signins(map: &mut IndexMap<String, One>, book: &Book) {
    let local_of = |e: &One| -> Option<String> {
        let locals: Vec<String> = e.spellings.keys().filter_map(|s| signin_local(s)).map(squash).collect();
        (!locals.is_empty() && locals.len() == e.spellings.len() && locals.iter().all(|l| l == &locals[0] && !l.is_empty())).then(|| locals[0].clone())
    };
    let locals: Vec<(String, String)> = map.iter().filter_map(|(k, e)| local_of(e).map(|l| (k.clone(), l))).collect();
    if locals.is_empty() {
        return;
    }
    // how many sign-ins spell each name, and who has each full name (two words or more, not a sign-in, never a
    // team) by its squashed form, each worked out once (0.4.24), not for every sign-in again. Joining never changes
    // them: what leaves the map is a sign-in alone, and what a person gains is sign-ins
    let mut spelled: HashMap<&str, usize> = HashMap::new();
    for (_, l) in &locals {
        *spelled.entry(l.as_str()).or_default() += 1;
    }
    let mut full: HashMap<String, Vec<String>> = HashMap::new();
    for (k, o) in map.iter() {
        let mut mine: Vec<String> = o.spellings.keys().filter(|s| signin_local(s).is_none() && fold(s).split_whitespace().count() >= 2 && !book.is_team(s)).map(|s| squash(s)).collect();
        mine.sort();
        mine.dedup();
        for q in mine {
            full.entry(q).or_default().push(k.clone());
        }
    }
    for (k, local) in &locals {
        if spelled.get(local.as_str()) != Some(&1) {
            continue;
        }
        let into: Vec<&String> = full.get(local).map(|v| v.iter().filter(|k2| *k2 != k).collect()).unwrap_or_default();
        let [to] = into.as_slice() else { continue };
        let Some(e) = map.shift_remove(k) else { continue };
        let t = map.get_mut(*to).expect("found above");
        for s in e.spellings.keys() {
            if !t.signins.contains(s) {
                t.signins.push(s.clone());
            }
        }
        for (s, (n, owner)) in e.spellings {
            let x = t.spellings.entry(s).or_insert((0, false));
            x.0 += n;
            x.1 |= owner;
        }
        for (kind, items) in e.owns {
            let v = t.owns.entry(kind).or_default();
            for i in items {
                if !v.contains(&i) {
                    v.push(i);
                }
            }
        }
        for a in e.approves {
            if !t.approves.contains(&a) {
                t.approves.push(a);
            }
        }
        for m in e.made {
            if !t.made.contains(&m) {
                t.made.push(m);
            }
        }
        t.decided += e.decided;
        if e.last_seen.as_deref() > t.last_seen.as_deref() {
            t.last_seen = e.last_seen;
        }
        for s in e.seen_in {
            if !t.seen_in.contains(&s) {
                t.seen_in.push(s);
            }
        }
    }
}

/// "Same person?" pairs (decision 12): one name is the first word(s) of the other, the two match
/// once spaces and punctuation go, or two names of 5+ letters differ by one letter. Never a team
/// with a person, never a pair `people.yaml` says are two people.
fn same_person(people: &[One], file: Option<&PeopleFile>) -> Vec<[String; 2]> {
    // each name's forms worked out once, and the pairs `people.yaml` keeps apart as a set
    let apart: HashSet<(String, String)> = file.map(|f| f.not_same.iter().flat_map(|p| [(fold(&p[0]), fold(&p[1])), (fold(&p[1]), fold(&p[0]))]).collect()).unwrap_or_default();
    let forms: Vec<Form> = people.iter().map(|p| Form::of(&p.name)).collect();
    let mut out = Vec::new();
    // only the pairs that share something are compared (0.4.24), in the order every two were before: the same
    // pairs, in the same order
    for (i, j) in alike_candidates(&forms) {
        let (a, b, fa, fb) = (&people[i], &people[j], &forms[i], &forms[j]);
        if a.team != b.team {
            continue;
        }
        if fa.alike(fb) && !apart.contains(&(fa.folded.clone(), fb.folded.clone())) {
            // the shorter name first: "Priya" and "Priya Shah"
            if a.name.len() <= b.name.len() {
                out.push([a.name.clone(), b.name.clone()]);
            } else {
                out.push([b.name.clone(), a.name.clone()]);
            }
        }
    }
    out
}

/// A name's forms for "Same person?", worked out once.
struct Form {
    folded: String,
    /// How the page shows it, folded: "finance@x" is "finance team".
    shown: String,
    words: Vec<String>,
    squashed: String,
    letters: usize,
    chars: usize,
}

impl Form {
    fn of(name: &str) -> Form {
        let shown = fold(&shown(name));
        Form { folded: fold(name), words: shown.split_whitespace().map(str::to_string).collect(), squashed: squash(name), letters: shown.chars().filter(|c| c.is_alphabetic()).count(), chars: shown.chars().count(), shown }
    }

    /// One name is the first word(s) of the other, the two match once spaces and punctuation go, or both have 5+
    /// letters and they are one letter apart.
    fn alike(&self, b: &Form) -> bool {
        let prefix = |s: &[String], l: &[String]| s.len() < l.len() && l[..s.len()] == *s;
        // one letter apart needs lengths at most one apart: the distance is worked out only then
        let one_off = self.letters >= 5 && b.letters >= 5 && self.chars.abs_diff(b.chars) <= 1 && edit_distance(&self.shown, &b.shown) == 1;
        prefix(&self.words, &b.words) || prefix(&b.words, &self.words) || self.squashed == b.squashed || one_off
    }
}

/// Every two names (`i < j`, sorted, once each) that may be `alike`, found by what they share, not by trying every
/// two (0.4.24: 10,000 names were 50 million comparisons). It finds every alike pair, and a few that are not:
/// - one name's words are the first words of the other's: the other's first words are looked up;
/// - the same squashed form: the names that have it;
/// - one letter apart: two such names share the name itself or the name with one letter left out ("priya shah",
///   "priya shaw" both give "priya sha"; "sam lee" is "sam leee" with one letter left out).
fn alike_candidates(forms: &[Form]) -> Vec<(usize, usize)> {
    fn within(group: &[usize], out: &mut Vec<(usize, usize)>) {
        for (x, &i) in group.iter().enumerate() {
            out.extend(group[x + 1..].iter().map(|&j| (i, j)));
        }
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut by_words: HashMap<&[String], Vec<usize>> = HashMap::new();
    for (i, f) in forms.iter().enumerate() {
        by_words.entry(f.words.as_slice()).or_default().push(i);
    }
    for (j, f) in forms.iter().enumerate() {
        for n in 0..f.words.len() {
            if let Some(v) = by_words.get(&f.words[..n]) {
                out.extend(v.iter().map(|&i| (i.min(j), i.max(j))));
            }
        }
    }
    let mut by_squash: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in forms.iter().enumerate() {
        by_squash.entry(f.squashed.as_str()).or_default().push(i);
    }
    for g in by_squash.values() {
        within(g, &mut out);
    }
    let mut by_near: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, f) in forms.iter().enumerate().filter(|(_, f)| f.letters >= 5) {
        let cs: Vec<char> = f.shown.chars().collect();
        // with each letter left out in turn, then whole (`skip` past the end)
        let mut keys: Vec<u64> = (0..=cs.len()).map(|skip| near_key(&cs, skip)).collect();
        keys.sort_unstable();
        keys.dedup();
        for k in keys {
            by_near.entry(k).or_default().push(i);
        }
    }
    for g in by_near.values() {
        within(g, &mut out);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// A hash of the letters of `cs` with the one at `skip` left out: equal letters give equal hashes. Two different
/// ones that hash alike only make one more pair to compare.
fn near_key(cs: &[char], skip: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (n, c) in cs.iter().enumerate() {
        if n != skip {
            h = (h ^ u64::from(*c)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The main name and kind of a written owner, from the owner fields and `people.yaml` only (what
/// `describe` uses): `(main, team)`. The main name is the people.yaml entry, else the spelling the
/// owner fields use most for that person.
pub fn person_of(ont: &Ontology, name: &str) -> (String, bool) {
    person_with(ont, name, &ont.people_lookups().spellings)
}

/// Every owner spelling under its `fold`, with how often it is written, in the order `owners`
/// lists them: what `person_of` counts, worked out once for all names.
type Spellings = HashMap<String, IndexMap<String, usize>>;

/// `Spellings` from the list `owners` gives.
fn spellings_by_fold(all: &[(&'static str, String, String, String)]) -> Spellings {
    let mut out: Spellings = HashMap::new();
    for (_, _, who, _) in all {
        *out.entry(fold(who)).or_default().entry(who.clone()).or_default() += 1;
    }
    out
}

/// `person_of`, with the spellings already counted.
fn person_with(ont: &Ontology, name: &str, spellings: &Spellings) -> (String, bool) {
    let book = Book::of(ont);
    if let Some(p) = book.entry(name).filter(|p| !holds_not_people(p)) {
        return (p.name.trim().to_string(), book.is_team(&p.name));
    }
    let mut v: Vec<(String, usize)> = spellings.get(&fold(name)).map(|m| m.iter().map(|(s, n)| (s.clone(), *n)).collect()).unwrap_or_default();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let main = v.first().map(|(s, _)| s.clone()).unwrap_or_else(|| name.trim().to_string());
    let team = book.is_team(&main);
    (main, team)
}

/// `owner_kind` and, when the written name is another spelling, `owner_is`, for `describe`.
pub fn describe_owner(ont: &Ontology, j: &mut Json, owner: &str) {
    if owner.trim().is_empty() {
        return;
    }
    let (main, team) = person_of(ont, owner);
    j["owner_kind"] = json!(if team { "team" } else { "person" });
    if main != owner.trim() {
        j["owner_is"] = json!(main);
    }
}

/// The one "Owners" line of `summary`: up to 12 names, then "and N more".
pub fn owners_line(ont: &Ontology) -> Option<String> {
    let mut by: IndexMap<String, (bool, IndexMap<&'static str, usize>)> = IndexMap::new();
    // each spelling's person worked out once (not by counting every owner again for each owner)
    let all = owners(ont);
    let spellings = &ont.people_lookups().spellings;
    let mut person: HashMap<&str, (String, bool)> = HashMap::new();
    for (kind, _, who, _) in &all {
        let (main, team) = person.entry(who.as_str()).or_insert_with(|| person_with(ont, who, spellings)).clone();
        let e = by.entry(main).or_insert((team, IndexMap::new()));
        *e.1.entry(*kind).or_default() += 1;
    }
    if by.is_empty() {
        return None;
    }
    let mut v: Vec<(String, usize, String)> = by
        .into_iter()
        .map(|(name, (_, kinds))| {
            let n: usize = kinds.values().sum();
            let mut words: Vec<String> = OWNED.iter().chain(std::iter::once(&AREA_OWNER)).filter_map(|k| kinds.get(k).map(|c| plural(*c, k))).collect();
            if let Some(c) = kinds.get(AREA_REVIEWER) {
                words.push(format!("reviews {}", plural(*c, "area")));
            }
            (shown(&name), n, words.join(", "))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let more = v.len().saturating_sub(12);
    let mut line = format!("Owners: {}", v.iter().take(12).map(|(n, _, w)| format!("{} ({})", n, w)).collect::<Vec<_>>().join(", "));
    if more > 0 {
        line.push_str(&format!(", and {} more", more));
    }
    Some(line)
}

/// The text of `people.yaml` for a file: the header comment, then the entries, in the house style.
pub fn render(f: &PeopleFile) -> String {
    render_over("", f)
}

/// `render` in the style of the `people.yaml` it replaces (`before`, "" when there is none): its
/// indent and its lists, kept (#63).
pub fn render_over(before: &str, f: &PeopleFile) -> String {
    let mut out = String::from("# people.yaml: who is who in this space. Written by Lorefile from the People screen.\n# Names only: no emails, no logins.\n");
    let body = serde_yaml::to_value(f).ok().and_then(|v| crate::patch::write_yaml(before, &v).ok()).unwrap_or_else(|| serde_yaml::to_string(f).unwrap_or_default());
    out.push_str(&body);
    out
}

/// What a People-screen action does to `people.yaml`, as the new file (or `None` when nothing
/// changes). `op` is team, person, left, back or not_same.
pub fn edit_file(ont: &Ontology, op: &str, name: &str, other: &str) -> Result<(PeopleFile, String), String> {
    let mut f = ont.people.clone().unwrap_or_default();
    let d = derive(ont, &[]);
    let main = d.find(name).map(|p| p.name.clone()).unwrap_or_else(|| name.trim().to_string());
    if main.is_empty() {
        return Err("say whose entry to change".into());
    }
    let entry = |f: &mut PeopleFile| -> usize {
        let k = fold(&main);
        match f.people.iter().position(|p| !holds_not_people(p) && (fold(&p.name) == k || p.also.iter().any(|a| fold(a) == k))) {
            Some(i) => i,
            None => {
                f.people.push(Person { name: main.clone(), ..Default::default() });
                f.people.len() - 1
            }
        }
    };
    if matches!(op, "team" | "person" | "left" | "back") && (fold(&main) == fold(NOT_PEOPLE) || entry_for(Some(&f), &main).is_some_and(holds_not_people)) {
        return Err(format!("{} is marked Not a person: say it is a person first", main));
    }
    let what = match op {
        "team" => {
            let i = entry(&mut f);
            f.people[i].team = Some(true);
            format!("marked {} as a team", shown(&main))
        }
        "person" => {
            let i = entry(&mut f);
            f.people[i].team = Some(false);
            format!("marked {} as a person", shown(&main))
        }
        "left" => {
            let i = entry(&mut f);
            f.people[i].left = Some(crate::trust::today());
            format!("marked {} as having left", shown(&main))
        }
        "back" => {
            let i = entry(&mut f);
            f.people[i].left = None;
            format!("marked {} as back", shown(&main))
        }
        // a document, an archive, a form or a company someone wrote in a `by` (0.4.19): kept in people.yaml, hidden
        // from the list. Never one that owns, reviews or approves something: an owner is a person or a team
        "not_person" => {
            if fold(name) == fold(NOT_PEOPLE) {
                return Err(format!("\"{}\" is the entry that holds names that are not people", NOT_PEOPLE));
            }
            if let Some(p) = d.find(name).filter(|p| p.owns_count() > 0 || !p.approves.is_empty()) {
                let w = p.does_words().unwrap_or_default();
                let w = w.split(" · ").filter(|x| !x.starts_with("decided ")).collect::<Vec<_>>().join(" · ");
                return Err(format!("{} {}: name a person or a team for that first, then mark it", shown(&p.name), w));
            }
            let mut names: Vec<String> = vec![main.clone()];
            if let Some(p) = d.find(name) {
                names.extend(p.also.iter().filter(|a| fold(a) != fold(&main)).cloned());
            }
            // its own entry, if it had one, goes: the not-people entry holds every spelling
            f.people.retain(|p| holds_not_people(p) || !names.iter().any(|n| fold(&p.name) == fold(n)));
            for p in f.people.iter_mut().filter(|p| !holds_not_people(p)) {
                p.also.retain(|a| !names.iter().any(|n| fold(a) == fold(n)));
            }
            let i = match f.people.iter().position(holds_not_people) {
                Some(i) => i,
                None => {
                    f.people.push(Person { name: NOT_PEOPLE.to_string(), ..Default::default() });
                    f.people.len() - 1
                }
            };
            for n in names {
                if !f.people[i].also.iter().any(|a| fold(a) == fold(&n)) {
                    f.people[i].also.push(n);
                }
            }
            format!("said {} is not a person", shown(&main))
        }
        "is_person" => {
            let n = name.trim();
            let Some(i) = f.people.iter().position(holds_not_people) else { return Err(format!("{} isn't marked as not a person", n)) };
            let before = f.people[i].also.len();
            f.people[i].also.retain(|a| fold(a) != fold(n));
            if f.people[i].also.len() == before {
                return Err(format!("{} isn't marked as not a person", n));
            }
            format!("said {} is a person after all", n)
        }
        "not_same" => {
            let o = d.find(other).map(|p| p.name.clone()).unwrap_or_else(|| other.trim().to_string());
            if o.is_empty() || fold(&o) == fold(&main) {
                return Err("not_same names two different people".into());
            }
            if !f.not_same.iter().any(|p| (fold(&p[0]) == fold(&main) && fold(&p[1]) == fold(&o)) || (fold(&p[0]) == fold(&o) && fold(&p[1]) == fold(&main))) {
                f.not_same.push([main.clone(), o.clone()]);
            }
            format!("said {} and {} are two people", shown(&main), shown(&o))
        }
        other => return Err(format!("op is rename, team, person, left, back, not_same, not_person or is_person, not `{}`", other)),
    };
    // an entry that says nothing beyond its name is dropped: the file holds only what can't be worked out
    f.people.retain(|p| !p.also.is_empty() || p.team.is_some() || p.left.is_some());
    Ok((f, what))
}

/// What a rename or merge writes (Part 1, "Rename and merge").
#[derive(Debug, Default)]
pub struct RenamePlan {
    /// Every file with its new text, `people.yaml` last.
    pub files: Vec<(String, String)>,
    /// Files rewritten through the mapping (flow-style owners): they lose their comments.
    pub lossy: Vec<String>,
    /// How many owner fields of each kind change.
    pub counts: IndexMap<&'static str, usize>,
    /// `to` was already someone: this is a merge.
    pub merge: bool,
    pub from: String,
    pub to: String,
}

impl RenamePlan {
    /// "1 metric, 2 guardrails", or "no owner fields".
    pub fn counts_words(&self) -> String {
        let mut parts: Vec<String> = OWNED.iter().filter_map(|k| self.counts.get(k).filter(|n| **n > 0).map(|n| plural(*n, k))).collect();
        for (k, word) in [(AREA_OWNER, "area owner"), (AREA_REVIEWER, "area reviewer")] {
            if let Some(n) = self.counts.get(k).filter(|n| **n > 0) {
                parts.push(plural(*n, word));
            }
        }
        if parts.is_empty() { "no owner fields".into() } else { parts.join(", ") }
    }
}

/// The value of an `owner:` line (or `reviewer:`, an area's, for `key`), unquoted, or `None` when
/// the line isn't a plain one.
fn owner_line_value(line: &str, key: &str) -> Option<(usize, String)> {
    let indent = line.len() - line.trim_start().len();
    let rest = line.trim_start();
    let rest = rest.strip_prefix("- ").unwrap_or(rest);
    let v = rest.strip_prefix(key)?.strip_prefix(':')?;
    let v = match v.find(" #") {
        Some(i) => &v[..i],
        None => v,
    };
    let v = v.trim();
    if v.is_empty() || v.starts_with('{') || v.starts_with('[') || v.starts_with('|') || v.starts_with('>') {
        return None;
    }
    let v = v.trim_matches('"').trim_matches('\'');
    Some((indent, v.to_string()))
}

/// A name as a YAML scalar: plain when it is safe, quoted otherwise.
pub fn yaml_scalar(s: &str) -> String {
    let plain = s.chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false)
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.ends_with(':')
        && !matches!(s.to_ascii_lowercase().as_str(), "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n" | "~")
        && s.parse::<f64>().is_err();
    if plain { s.to_string() } else { serde_json::to_string(s).unwrap_or_default() }
}

/// The keys a file's owner lines use: an area has an owner and a reviewer (`ontology.yaml`).
fn owner_keys(file: &str) -> &'static [&'static str] {
    if file == "ontology.yaml" { &["owner", "reviewer"] } else { &["owner"] }
}

/// Set every owner line of `text` whose value is one of `names` (by `fold`) to `to`, keeping the
/// rest of each line. Returns the new text and how many lines changed.
fn rewrite_owner_lines(text: &str, names: &[String], to: &str, fields: &[&str]) -> (String, usize) {
    let keys: Vec<String> = names.iter().map(|n| fold(n)).collect();
    let mut n = 0;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        match fields.iter().find_map(|f| owner_line_value(line, f).map(|v| (*f, v))) {
            Some((field, (_, v))) if keys.contains(&fold(&v)) => {
                let tag = format!("{}:", field);
                let head_len = line.find(&tag).unwrap_or(0) + tag.len();
                let comment = line.find(" #").filter(|i| *i > head_len).map(|i| line[line[..i].trim_end().len()..].to_string()).unwrap_or_default();
                out.push(format!("{} {}{}", &line[..head_len], yaml_scalar(to), comment));
                n += 1;
            }
            _ => out.push(line.to_string()),
        }
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    (s, n)
}

/// Set `owner` on every item of a parsed file whose owner is one of `names`: the fallback for
/// flow-style items (`{ id: X, owner: Y }`), which loses the file's comments.
fn rewrite_owner_mapping(text: &str, names: &[String], to: &str) -> Result<(String, usize), String> {
    let keys: Vec<String> = names.iter().map(|n| fold(n)).collect();
    let mut doc: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    let mut n = 0;
    let mut fix = |m: &mut serde_yaml::Mapping, fields: &[&str]| {
        for k in fields {
            let key = serde_yaml::Value::String((*k).into());
            if let Some(serde_yaml::Value::String(v)) = m.get(&key) {
                if keys.contains(&fold(v)) {
                    m.insert(key, serde_yaml::Value::String(to.to_string()));
                    n += 1;
                }
            }
        }
    };
    if let Some(root) = doc.as_mapping_mut() {
        let single = ["entity", "metric", "function"].iter().any(|k| root.contains_key(serde_yaml::Value::String((*k).into())));
        if single {
            fix(root, &["owner"]);
        }
        // ontology.yaml: each area's and sub-area's owner and reviewer
        if let Some(serde_yaml::Value::Sequence(ds)) = root.get_mut(serde_yaml::Value::String("areas".into())) {
            for d in ds.iter_mut().filter_map(|d| d.as_mapping_mut()) {
                fix(d, &["owner", "reviewer"]);
                if let Some(serde_yaml::Value::Sequence(subs)) = d.get_mut(serde_yaml::Value::String("areas".into())) {
                    for a in subs.iter_mut().filter_map(|a| a.as_mapping_mut()) {
                        fix(a, &["owner", "reviewer"]);
                    }
                }
            }
        }
        for list in ["entities", "metrics", "functions", "constraints"] {
            if let Some(serde_yaml::Value::Sequence(items)) = root.get_mut(serde_yaml::Value::String(list.into())) {
                for it in items.iter_mut().filter_map(|i| i.as_mapping_mut()) {
                    fix(it, &["owner"]);
                }
            }
        }
    }
    Ok((crate::patch::write_yaml(text, &doc)?, n))
}

/// Plan a rename or merge: every owner field that says `from` or one of its spellings becomes
/// `to`, by line edits where they can be made, `people.yaml` gains the old spellings under `to`.
pub fn rename_plan(ont: &Ontology, from: &str, to: &str) -> Result<RenamePlan, String> {
    let d = derive(ont, &[]);
    let person = d.find(from).ok_or_else(|| format!("nobody here is called {}", from))?;
    let to = owner_ok(to)?;
    if to == person.name {
        return Err(format!("{} is already called that", person.name));
    }
    // a name marked Not a person (0.4.19) is no one to rename or merge into: say it is a person first
    if fold(&to) == fold(NOT_PEOPLE) || entry_for(ont.people.as_ref(), &to).is_some_and(holds_not_people) {
        return Err(format!("{} is marked Not a person: say it is a person first (People, under the list)", to.trim()));
    }
    let target = d.find(&to).filter(|p| fold(&p.name) != fold(&person.name)).cloned();
    let merge = target.is_some();
    let mut names: Vec<String> = vec![person.name.clone()];
    names.extend(person.also.iter().cloned());
    if let Some(e) = entry_for(ont.people.as_ref(), &person.name) {
        names.extend(e.also.iter().cloned());
    }
    let keys: Vec<String> = names.iter().map(|n| fold(n)).collect();
    // which items change, by file
    let mut by_file: IndexMap<String, usize> = IndexMap::new();
    let mut counts: IndexMap<&'static str, usize> = IndexMap::new();
    for (kind, _, who, file) in owners(ont) {
        if keys.contains(&fold(&who)) {
            *by_file.entry(file).or_default() += 1;
            *counts.entry(kind).or_default() += 1;
        }
    }
    let mut files = Vec::new();
    let mut lossy = Vec::new();
    for (file, want) in &by_file {
        let text = crate::store::read(&ont.root, file).map_err(|e| format!("reading {}: {}", file, e))?;
        if serde_yaml::from_str::<serde_yaml::Value>(&text).is_err() {
            return Err(format!("{} doesn't parse; fix it first, then rename", file));
        }
        let (new, n) = rewrite_owner_lines(&text, &names, &to, owner_keys(file));
        // the line edit has to have changed exactly the owner fields, and nothing else
        let lines_ok = n == *want && owners_after(&new, &keys) == 0;
        if lines_ok {
            files.push((file.clone(), new));
        } else {
            let (new, _) = rewrite_owner_mapping(&text, &names, &to).map_err(|e| format!("{}: {}", file, e))?;
            lossy.push(file.clone());
            files.push((file.clone(), new));
        }
    }
    // people.yaml: `to` gains `from` and its spellings; `from`'s own entry goes
    let mut f = ont.people.clone().unwrap_or_default();
    let fk = fold(&person.name);
    let old = f.people.iter().position(|p| !holds_not_people(p) && (fold(&p.name) == fk || p.also.iter().any(|a| fold(a) == fk))).map(|i| f.people.remove(i));
    let tk = fold(&to);
    let idx = match f.people.iter().position(|p| !holds_not_people(p) && (fold(&p.name) == tk || p.also.iter().any(|a| fold(a) == tk))) {
        Some(i) => i,
        None => {
            f.people.push(Person { name: target.as_ref().map(|t| t.name.clone()).unwrap_or_else(|| to.clone()), ..Default::default() });
            f.people.len() - 1
        }
    };
    let mut also: Vec<String> = f.people[idx].also.clone();
    for n in names.iter().chain(old.iter().flat_map(|o| o.also.iter())) {
        if fold(n) != fold(&f.people[idx].name) && !also.iter().any(|a| fold(a) == fold(n)) {
            also.push(n.clone());
        }
    }
    f.people[idx].also = also;
    if let Some(o) = &old {
        if f.people[idx].team.is_none() {
            f.people[idx].team = o.team;
        }
    }
    files.push((FILE.to_string(), render(&f)));
    Ok(RenamePlan { files, lossy, counts, merge, from: person.name.clone(), to: f.people[idx].name.clone() })
}

/// How many owner fields of a file's text still say one of `keys`, by parsing it.
fn owners_after(text: &str, keys: &[String]) -> usize {
    let Ok(doc) = serde_yaml::from_str::<serde_yaml::Value>(text) else { return usize::MAX };
    let mut n = 0;
    let mut count = |v: &serde_yaml::Value| {
        if let Some(o) = v.get("owner").and_then(|o| o.as_str()) {
            if keys.contains(&fold(o)) {
                n += 1;
            }
        }
    };
    if ["entity", "metric", "function"].iter().any(|k| doc.get(*k).is_some()) {
        count(&doc);
    }
    for list in ["entities", "metrics", "functions", "constraints"] {
        for it in doc.get(list).and_then(|l| l.as_sequence()).into_iter().flatten() {
            count(it);
        }
    }
    // ontology.yaml: an area's and a sub-area's owner and reviewer
    for d in doc.get("areas").and_then(|l| l.as_sequence()).into_iter().flatten() {
        for a in std::iter::once(d).chain(d.get("areas").and_then(|l| l.as_sequence()).into_iter().flatten()) {
            for k in ["owner", "reviewer"] {
                if a.get(k).and_then(|o| o.as_str()).map(|o| keys.contains(&fold(o))).unwrap_or(false) {
                    n += 1;
                }
            }
        }
    }
    n
}

/// W121: contradictions inside `people.yaml` itself.
pub fn problems(f: &PeopleFile) -> Vec<String> {
    // each name looked up, not the file read again for each spelling (0.4.24)
    let index = Index::new(Some(f));
    let book = Book::new(Some(f), &index);
    let mut out = Vec::new();
    let mut owner_of: IndexMap<String, String> = IndexMap::new();
    for p in &f.people {
        for a in &p.also {
            match owner_of.get(&fold(a)) {
                Some(first) if fold(first) != fold(&p.name) => out.push(format!("people.yaml: {} is a spelling of both {} and {}", a, first, p.name)),
                _ => {
                    owner_of.insert(fold(a), p.name.clone());
                }
            }
            // the first entry whose own name is this spelling, unless it is this entry's name
            if let Some(other) = Some(fold(a)).filter(|k| *k != fold(&p.name)).and_then(|k| index.by_name.get(&k)).map(|i| &f.people[*i]) {
                out.push(format!("people.yaml: {} is listed as another spelling of {}, but also has its own entry", other.name, p.name));
            }
        }
        if let Some(l) = &p.left {
            if chrono::NaiveDate::parse_from_str(l.trim(), "%Y-%m-%d").is_err() {
                out.push(format!("people.yaml: {}'s left `{}` isn't a date like 2026-11-27", p.name, l));
            }
        }
    }
    for pair in &f.not_same {
        let a = book.key_of(&pair[0]);
        let b = book.key_of(&pair[1]);
        if a == b {
            out.push(format!("people.yaml: not_same names {} twice (\"{}\" and \"{}\" are one entry)", pair[0], pair[0], pair[1]));
        }
    }
    out
}

/// W119: owner fields written as another spelling of someone in `people.yaml`:
/// (kind, item, written, main, file).
pub fn other_spellings(ont: &Ontology) -> Vec<(&'static str, String, String, String, String)> {
    let Some(f) = ont.people.as_ref() else { return vec![] };
    let index = &ont.people_lookups().index;
    owners(ont)
        .into_iter()
        .filter_map(|(kind, item, who, file)| {
            // the first entry (never the one for names that are not people) that lists it as another spelling and
            // is not called it: looked up, not read through for each owner (0.4.24)
            let k = fold(&who);
            let i = *index.also_of.get(&k)?.iter().find(|i| index.names[**i] != k)?;
            Some((kind, item, who, f.people[i].name.clone(), file))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sign-in is the one full name that spells it, as People folds it in; never a guess (0.4.21).
    #[test]
    fn a_signin_is_the_one_full_name_that_spells_it() {
        let names: Vec<String> = ["Priya Shah", "Sam Lee", "Sam L.", "priya"].iter().map(|s| s.to_string()).collect();
        assert_eq!(signin_person(&names, "priyashah at harborpine.example").as_deref(), Some("Priya Shah"));
        assert_eq!(signin_person(&names, "samlee at harborpine.example").as_deref(), Some("Sam Lee"));
        // nobody spells it, or it is not a sign-in name: nothing guessed
        assert_eq!(signin_person(&names, "pshah at harborpine.example"), None);
        assert_eq!(signin_person(&names, "Priya Shah"), None);
        // two people spell it: nobody
        let two: Vec<String> = ["Priya Shah", "Priyas Hah"].iter().map(|s| s.to_string()).collect();
        assert_eq!(signin_person(&two, "priyashah at harborpine.example"), None);
        // a second sign-in that spells the same name: neither is tied (0.4.21 review)
        let both = vec!["Priya Shah".to_string(), "priyashah at harborpine.example".to_string()];
        assert_eq!(signin_person(&both, "priyashah at harborpine.example").as_deref(), Some("Priya Shah"), "its own sign-in is no other");
        assert_eq!(signin_person(&both, "priya.shah at evil.example"), None);
    }

    fn space(tag: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lorefile-people-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    const ONT: &str = "name: shop\n";
    const ORDER: &str = "entity: Order\ndescription: One checkout.\nowner: Vinay\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n";
    const METRICS: &str = "metrics:\n  - metric: revenue\n    description: Money in. # what we run on\n    sql: select 1\n    owner: vinay   # set in the trial\n  - metric: refunds\n    description: Money back.\n    sql: select 2\n  - { metric: orders, description: Orders., sql: select 3, owner: Vinay Karode }\n";
    const RULES: &str = "constraints:\n  - id: OR-001\n    name: No negative totals\n    applies_to: Order\n    rule: \"true\"\n    owner: finance@shop.example\n  - id: OR-002\n    name: Growth rule\n    applies_to: Order\n    rule: \"true\"\n    owner: Growth team\n";

    #[test]
    fn names_come_from_owners_and_grades_and_spellings_are_one_person() {
        let dir = space("derive", &[("ontology.yaml", ONT), ("types/order.yaml", ORDER), ("logic/metrics.yaml", METRICS), ("constraints/order.yaml", RULES),
            ("trust.yaml", "trust:\n  metrics:\n    revenue: { grade: accepted, by: Priya via page, at: 2026-11-03, of: abc }\n    refunds: { grade: proposed, by: agent via MCP, at: 2026-11-04, of: abc }\n  guardrails:\n    OR-001: { grade: accepted, by: person via page, at: 2026-11-05, of: abc }\n")]);
        let ont = crate::load_ontology(&dir).unwrap().0;
        let d = derive(&ont, &[Seen { name: "vinaykarode".into(), source: "history", at: Some("2026-11-27T10:00:00Z".into()) }]);
        let names: Vec<&str> = d.people.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"Vinay") && names.contains(&"Vinay Karode") && names.contains(&"Priya"), "{:?}", names);
        assert!(!names.iter().any(|n| n.contains("agent") || *n == "a person"), "agents and anonymous saves are never people: {:?}", names);
        let v = d.find("vinay").unwrap();
        assert_eq!(v.name, "Vinay", "Vinay and vinay are one person, shown in a spelling an owner field uses");
        assert_eq!(v.owns["metric"], vec!["revenue"]);
        assert_eq!(v.owns["entity"], vec!["Order"]);
        assert_eq!(d.find("Priya").unwrap().decided, 1);
        assert_eq!(d.find("Priya").unwrap().last_seen.as_deref(), Some("2026-11-03"));
        assert!(d.find("finance@shop.example").unwrap().team, "an address is a team");
        assert!(d.find("Growth team").unwrap().team, "the word team makes a team");
        assert!(!d.find("Priya").unwrap().team);
        assert_eq!(d.unowned["metric"], vec!["refunds"]);
        assert!(d.same_person.iter().any(|p| p[0] == "Vinay" && p[1] == "Vinay Karode"), "a first word: {:?}", d.same_person);
        assert!(d.same_person.iter().any(|p| p.contains(&"vinaykarode".to_string()) && p.contains(&"Vinay Karode".to_string())), "spaces gone: {:?}", d.same_person);
        assert_eq!(shown("finance@shop.example"), "Finance team");
        // people.yaml: other spellings, teams, left, and pairs that are two people
        std::fs::write(dir.join("people.yaml"), "people:\n  - name: Vinay Karode\n    also: [Vinay, vinaykarode]\n  - name: Priya\n    left: 2026-11-27\nnot_same:\n  - [Growth team, finance@shop.example]\n").unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let d = derive(&ont, &[]);
        let v = d.find("vinay").unwrap();
        assert_eq!(v.name, "Vinay Karode", "people.yaml's name is the main one");
        assert_eq!(v.owns["metric"], vec!["revenue", "orders"]);
        assert!(d.same_person.is_empty(), "{:?}", d.same_person);
        assert_eq!(d.find("Priya").unwrap().left.as_deref(), Some("2026-11-27"));
        let (main, team) = person_of(&ont, "vinay");
        assert_eq!((main.as_str(), team), ("Vinay Karode", false));
        let w = other_spellings(&ont);
        assert!(w.iter().any(|x| x.0 == "entity" && x.2 == "Vinay"), "W119 for Order: {:?}", w);
        assert!(owners_line(&ont).unwrap().starts_with("Owners: Vinay Karode (2 metrics, 1 entity)"), "{}", owners_line(&ont).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sign_in_name_is_its_person_and_what_is_not_a_person_leaves_the_list() {
        // 0.4.19: Priya was listed twice ("Priya Shah" and "priyashah at harborpine.example"), and an archive, a form
        // and a partner company named in decisions' `by` were listed as people
        let client = "entity: Client\nowner: Priya Shah\nproperties:\n  client_id: { type: string, key: true }\ninstances:\n  - client_id: harbor-pine\n    decided:\n      - { by: Fennel public ad archive, at: 2026-12-14, statement: The archive lists Harbor & Pine's ads., status: decided }\n      - { by: Harbor intake form, at: 2026-12-14, statement: Harbor & Pine wants a pilot., status: open }\n";
        let trust = "trust:\n  entities:\n    Client: { grade: accepted, by: priyashah at harborpine.example via page, at: 2026-12-15, of: abc }\n";
        let dir = space("signin", &[("ontology.yaml", ONT), ("types/client.yaml", client), ("trust.yaml", trust)]);
        let ont = crate::load_ontology(&dir).unwrap().0;
        let d = derive(&ont, &[]);
        let names: Vec<&str> = d.people.iter().map(|p| p.name.as_str()).collect();
        assert!(!names.iter().any(|n| n.contains(" at ")), "the sign-in joins its person: {:?}", names);
        let p = d.find("priyashah at harborpine.example").unwrap();
        assert_eq!(p.name, "Priya Shah", "the name over the sign-in");
        assert_eq!((p.decided, p.owns["entity"].clone()), (1, vec!["Client".to_string()]));
        assert_eq!(p.signins, vec!["priyashah at harborpine.example".to_string()], "kept apart, never written by a rename");
        assert!(!p.also.iter().any(|a| a.contains(" at ")));
        assert_eq!(signin_local("sam at fennel.example"), Some("sam"));
        assert_eq!(signin_local("Meet at Harbor Pine"), None, "a name with \"at\" in it is not a sign-in");
        // never into a team or a first name alone, and two accounts spelling one name stay apart
        let teams = "entity: Team\nowner: Sales team\nproperties:\n  team_id: { type: string, key: true }\n";
        let dir2 = space("signin2", &[("ontology.yaml", ONT), ("types/team.yaml", teams), ("types/client.yaml", client), ("trust.yaml", "trust:\n  entities:\n    Team: { grade: accepted, by: salesteam at vendor.example via page, at: 2026-12-15, of: abc }\n    Client: { grade: accepted, by: priyashah at other.example via page, at: 2026-12-15, of: abc }\n")]);
        let d2 = derive(&crate::load_ontology(&dir2).unwrap().0, &[Seen { name: "priyashah at harborpine.example".into(), source: "history", at: None }]);
        assert!(d2.find("salesteam at vendor.example").is_some_and(|p| p.name == "salesteam at vendor.example"), "never into a team");
        assert_eq!(d2.people.iter().filter(|p| p.name.contains(" at ")).count(), 3, "two accounts spelling Priya Shah stay apart: {:?}", d2.people.iter().map(|p| &p.name).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir2);
        assert!(edit_file(&ont, "not_person", "Not a person", "").is_err(), "the entry itself is no name to mark");
        assert!(d.find("Fennel public ad archive").is_some());
        // Not a person: kept in people.yaml, gone from the list, said apart; an owner can't be marked
        assert!(edit_file(&ont, "not_person", "Priya Shah", "").unwrap_err().contains("owns 1 entity"));
        let (f, said) = edit_file(&ont, "not_person", "Fennel public ad archive", "").unwrap();
        assert_eq!(said, "said Fennel public ad archive is not a person");
        std::fs::write(dir.join("people.yaml"), render(&f)).unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        let (f, _) = edit_file(&ont, "not_person", "Harbor intake form", "").unwrap();
        let text = render(&f);
        assert!(text.contains("name: Not a person") && text.contains("Fennel public ad archive") && text.contains("Harbor intake form"), "{}", text);
        std::fs::write(dir.join("people.yaml"), &text).unwrap();
        let ont = crate::load_ontology(&dir).unwrap().0;
        assert!(problems(ont.people.as_ref().unwrap()).is_empty(), "no W121: {:?}", problems(ont.people.as_ref().unwrap()));
        let d = derive(&ont, &[]);
        let names: Vec<&str> = d.people.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["Priya Shah"], "{:?}", names);
        assert_eq!(d.not_people, vec!["Fennel public ad archive", "Harbor intake form"]);
        assert_eq!(person_of(&ont, "Harbor intake form").0, "Harbor intake form", "never named \"Not a person\" anywhere else");
        // and back
        let (f, said) = edit_file(&ont, "is_person", "Harbor intake form", "").unwrap();
        assert_eq!(said, "said Harbor intake form is a person after all");
        assert_eq!(f.people[0].also, vec!["Fennel public ad archive"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_keeps_comments_and_falls_back_for_flow_items() {
        let dir = space("rename", &[("ontology.yaml", ONT), ("types/order.yaml", ORDER), ("logic/metrics.yaml", METRICS), ("constraints/order.yaml", RULES)]);
        let ont = crate::load_ontology(&dir).unwrap().0;
        let p = rename_plan(&ont, "Vinay", "Vinay K").unwrap();
        assert!(!p.merge);
        assert_eq!(p.counts_words(), "1 metric, 1 entity");
        let order = &p.files.iter().find(|(f, _)| f == "types/order.yaml").unwrap().1;
        assert!(order.contains("owner: Vinay K\n"), "{}", order);
        let m = &p.files.iter().find(|(f, _)| f == "logic/metrics.yaml").unwrap().1;
        assert!(m.contains("    owner: Vinay K   # set in the trial\n") && m.contains("# what we run on"), "the comment stays: {}", m);
        assert!(m.contains("owner: Vinay Karode }"), "another person is untouched: {}", m);
        assert!(p.lossy.is_empty());
        let people = &p.files.last().unwrap();
        assert_eq!(people.0, "people.yaml");
        assert!(people.1.contains("name: Vinay K") && people.1.contains("- Vinay"), "{}", people.1);
        assert!(!people.1.contains("- vinay"), "spellings differing only in capitals are one: {}", people.1);
        // a merge into an existing person, and a flow-style owner rewritten through the mapping
        let m2 = rename_plan(&ont, "Vinay Karode", "Vinay").unwrap();
        assert!(m2.merge, "Vinay is already someone");
        assert_eq!(m2.lossy, vec!["logic/metrics.yaml"], "the flow item can't be line-edited");
        let mt = &m2.files.iter().find(|(f, _)| f == "logic/metrics.yaml").unwrap().1;
        let parsed: serde_yaml::Value = serde_yaml::from_str(mt).unwrap();
        assert_eq!(parsed["metrics"][2]["owner"], "Vinay");
        assert!(rename_plan(&ont, "Vinay", "Vinay").is_err());
        assert!(rename_plan(&ont, "Vinay", "x@y.z").is_err(), "no addresses");
        assert!(rename_plan(&ont, "Vinay", "an agent").is_err());
        assert!(rename_plan(&ont, "Nobody", "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_owner_rule_and_the_people_file_problems() {
        assert_eq!(owner_ok("  R&D  ").unwrap(), "R&D");
        assert!(owner_ok("Sales/Ops").is_ok());
        assert!(owner_ok("x@y.example").is_err());
        assert!(owner_ok("Sales agent").is_err());
        assert!(owner_ok("Vinay via page").is_err());
        assert!(owner_ok(&"a".repeat(61)).is_err());
        assert!(owner_ok("Robert'); DROP").is_err());
        let f: PeopleFile = serde_yaml::from_str("people:\n  - name: Vinay Karode\n    also: [Vinay]\n  - name: Vinay Kumar\n    also: [vinay]\n  - name: Sam\n    left: soon\n  - name: Priya\n    also: [Sam]\nnot_same:\n  - [Vinay, Vinay Karode]\n").unwrap();
        let p = problems(&f);
        assert!(p.iter().any(|x| x.to_lowercase().contains("vinay is a spelling of both")), "{:?}", p);
        assert!(p.iter().any(|x| x.contains("isn't a date")), "{:?}", p);
        assert!(p.iter().any(|x| x.contains("Sam is listed as another spelling of Priya")), "{:?}", p);
        assert!(p.iter().any(|x| x.contains("not_same names Vinay twice")), "{:?}", p);
        assert!(serde_yaml::from_str::<PeopleFile>("people:\n  - name: A\n    email: a@b.c\n").is_err(), "no emails");
    }

    #[test]
    fn an_actions_approvers_are_its_by_names_exactly_and_a_sentence_the_old_way() {
        let a: crate::schema::ActionDef = serde_yaml::from_str("action: approve_deal\napprovals:\n  - when: deal.value > 250000\n    by: [Deal Desk, VP Sales for EMEA]\n  - when: deal.value > 1000\n    by: none\n  - by: Sales manager; the VP Sales for strategic accounts\n").unwrap();
        // "VP Sales for EMEA" is a name as written; "none" names nobody; the sentence is read as before
        assert_eq!(action_approvers(&a), vec!["Deal Desk", "VP Sales for EMEA", "Sales manager", "VP Sales"]);
    }

    #[test]
    fn approvers_are_read_from_requires_approval_from_up_to_their_condition() {
        let n = |t: &str| approver_names(t);
        assert_eq!(n("Deal Desk above $250k; VP Sales above 20% discount"), vec!["Deal Desk", "VP Sales"]);
        assert_eq!(n("Finance above $5,000; Support Lead below"), vec!["Finance", "Support Lead"], "a condition at the very end");
        assert_eq!(n("Sales Ops; the VP Sales for strategic accounts"), vec!["Sales Ops", "VP Sales"]);
        assert_eq!(n("Vinay above $10k; Finance otherwise"), vec!["Vinay", "Finance"]);
        assert_eq!(n("Procurement Lead (policy PR-007)"), vec!["Procurement Lead"]);
        assert_eq!(n("Engineering compliance manager."), vec!["Engineering compliance manager"]);
        assert_eq!(n("Pass office manager; the Head of security out of hours."), vec!["Pass office manager", "Head of security"]);
        assert_eq!(n("Training and competence manager"), vec!["Training and competence manager"], "\"and\" inside a role stays");
        assert_eq!(n("The operating airline or its ground handler; Airline station manager or the Terminal duty manager"), vec!["operating airline", "Airline station manager", "Terminal duty manager"], "either of two");
        assert!(n("The airline's, through its own system").is_empty(), "a possessive alone");
        // nobody, being told, a sentence, a clause that opens with a preposition: no name
        for none in ["none", "Nobody", "Nobody; Sales is notified when an account crosses 80% of its cap", "Nobody: whoever finds it records it.", "The aircraft's commander decides", "with the data protection officer", "Customs accepts the transit"] {
            assert!(n(none).is_empty(), "{} → {:?}", none, n(none));
        }
        assert_eq!(n("The aircraft's commander decides; the De-icing coordinator plans the slot; Winter operations lead"), vec!["Winter operations lead"]);
    }

    /// Lowercasing changes some letters' length (ẞ, the Kelvin sign, the Ohm sign), so a cut found in
    /// the lowercased words is not one in the name: it fell inside a letter (a panic that took MCP
    /// search down) or a letter short.
    #[test]
    fn a_name_whose_letters_change_length_when_lowercased_is_cut_in_the_right_place() {
        let n = |t: &str| approver_names(t);
        assert_eq!(n("\u{212A}\u{212A} above $5k"), vec!["\u{212A}\u{212A}"], "two Kelvin signs");
        assert_eq!(n("Straẞe Desk above $250k"), vec!["Straẞe Desk"]);
        assert_eq!(n("\u{2126}hm Desk above $1k; ẞ Ops for strategic accounts"), vec!["\u{2126}hm Desk", "ẞ Ops"], "the Ohm sign");
        assert_eq!(n("İİ Sales Lead ABOVE $5k"), vec!["İİ Sales Lead"], "a letter that grows, and a condition in capitals");
    }

    /// `same_person` as it was before 0.4.24, word for word: every two names compared. The finder that replaced it
    /// must give exactly its pairs, in its order.
    fn same_person_every_pair(people: &[One], file: Option<&PeopleFile>) -> Vec<[String; 2]> {
        let apart: std::collections::HashSet<(String, String)> = file.map(|f| f.not_same.iter().flat_map(|p| [(fold(&p[0]), fold(&p[1])), (fold(&p[1]), fold(&p[0]))]).collect()).unwrap_or_default();
        struct Form {
            folded: String,
            shown: String,
            words: Vec<String>,
            squashed: String,
            letters: usize,
            chars: usize,
        }
        let forms: Vec<Form> = people
            .iter()
            .map(|p| {
                let shown = fold(&shown(&p.name));
                Form { folded: fold(&p.name), words: shown.split_whitespace().map(str::to_string).collect(), squashed: squash(&p.name), letters: shown.chars().filter(|c| c.is_alphabetic()).count(), chars: shown.chars().count(), shown }
            })
            .collect();
        let mut out = Vec::new();
        for (i, a) in people.iter().enumerate() {
            let fa = &forms[i];
            for (j, b) in people.iter().enumerate().skip(i + 1) {
                let fb = &forms[j];
                if a.team != b.team {
                    continue;
                }
                let prefix = |s: &[String], l: &[String]| s.len() < l.len() && l[..s.len()] == *s;
                let squashed = fa.squashed == fb.squashed;
                let one_off = fa.letters >= 5 && fb.letters >= 5 && fa.chars.abs_diff(fb.chars) <= 1 && edit_distance(&fa.shown, &fb.shown) == 1;
                let alike = prefix(&fa.words, &fb.words) || prefix(&fb.words, &fa.words) || squashed || one_off;
                if alike && !apart.contains(&(fa.folded.clone(), fb.folded.clone())) {
                    if a.name.len() <= b.name.len() {
                        out.push([a.name.clone(), b.name.clone()]);
                    } else {
                        out.push([b.name.clone(), a.name.clone()]);
                    }
                }
            }
        }
        out
    }

    /// A few thousand made-up names of every shape "Same person?" reads (0.4.24): full names and first names, a
    /// suffix and an initial, one letter typed wrong, run together or with dots, addresses and teams, accents,
    /// capitals and extra spaces, short names, names with no letters, and Greek with its final sigma.
    fn made_up_people(n: usize, seed: u64) -> (Vec<One>, PeopleFile) {
        const FIRST: [&str; 24] = ["Priya", "Sam", "Ana", "Ava", "Ama", "Li", "Jordan", "Maria", "Mario", "Omar", "Grace", "Elena", "Elina", "Lea", "Leo", "Kenji", "Ravi", "Sofía", "Zoë", "Søren", "Οδυσσέας", "Dana", "Dina", "Ines"];
        const LAST: [&str; 18] = ["Shah", "Shaw", "Lee", "Leigh", "Ortiz", "Okafor", "Gonzalez", "Gonzales", "Wood", "Woods", "Nguyen", "Mensah", "Lopez", "López", "Reyes", "Reyna", "Wu", "ΠΑΠΑΣ"];
        let mut state = seed;
        let mut next = move |m: usize| -> usize {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % m.max(1)
        };
        let mut people: Vec<One> = Vec::new();
        for _ in 0..n {
            let (f, l) = (FIRST[next(FIRST.len())], LAST[next(LAST.len())]);
            let full = format!("{} {}", f, l);
            let name = match next(13) {
                0 => f.to_string(),
                1 => format!("{} {}", full, ["Jr", "II", "Sr."][next(3)]),
                2 => format!("{}{}{}", f, ["", ".", "-", "_", " . "][next(5)], l).to_lowercase(),
                3 => {
                    // one letter typed wrong: changed, added or left out
                    let mut cs: Vec<char> = full.chars().collect();
                    let at = next(cs.len());
                    match next(3) {
                        0 => cs[at] = ['a', 'e', 'o', 'x'][next(4)],
                        1 => cs.insert(at, ['a', 'h', 's'][next(3)]),
                        _ => {
                            cs.remove(at);
                        }
                    }
                    cs.into_iter().collect()
                }
                4 => format!("{}{}{}@{}.example", f, [".", "_", ""][next(3)], l, ["acme", "globex"][next(2)]).to_lowercase(),
                5 => [format!("{} team", f), "Growth team".to_string(), format!("{} Team East", l)][next(3)].clone(),
                6 => format!("  {}   {} ", f, l),
                7 => full.to_uppercase(),
                8 => format!("{} {}. {}", f, (b'A' + next(26) as u8) as char, l),
                9 => ["Li", "Al Wu", "Bo", "Li Wu"][next(4)].to_string(),
                10 => ["?", "-", "&", "TBD", "n/a"][next(5)].to_string(),
                11 => format!("{} {}", f.replace('o', "ö").replace('a', "á"), l),
                _ => full,
            };
            let team = name.contains('@') || name.to_lowercase().contains("team") || next(20) == 0;
            people.push(One { name: name.trim().to_string(), team, ..Default::default() });
        }
        // pairs people.yaml says are two people, some written in other capitals
        let mut file = PeopleFile::default();
        for _ in 0..n / 25 {
            let (a, b) = (people[next(n)].name.clone(), people[next(n)].name.clone());
            file.not_same.push(if next(2) == 0 { [a, b] } else { [b.to_uppercase(), a] });
        }
        (people, file)
    }

    /// "Same person?" finds pairs by what two names share, not by trying every two (0.4.24): exactly the pairs it
    /// found before, in the same order, on a few thousand made-up names.
    #[test]
    fn same_person_finds_the_pairs_every_two_found_in_their_order() {
        let mut total = 0;
        for (n, seed) in [(1200, 7), (1000, 2026), (800, 424)] {
            let (people, file) = made_up_people(n, seed);
            for f in [None, Some(&file)] {
                let before = same_person_every_pair(&people, f);
                let now = same_person(&people, f);
                assert_eq!(now, before, "{} names, seed {}, people.yaml {}", n, seed, f.is_some());
                total += now.len();
            }
        }
        // every way to be alike is there: a first name, one run together, one letter apart, a team
        assert!(total > 5000, "only {} pairs", total);
        let (people, _) = made_up_people(1200, 7);
        let pairs = same_person(&people, None);
        let has = |want: &dyn Fn(&str, &str) -> bool| pairs.iter().any(|[a, b]| want(a, b));
        assert!(has(&|a, b| !a.contains(' ') && b.starts_with(&format!("{} ", a))), "a first name and a full name");
        assert!(has(&|a, b| squash(a) == squash(b) && fold(a) != fold(b)), "one run together");
        assert!(has(&|a, b| squash(a) != squash(b) && edit_distance(&fold(a), &fold(b)) == 1), "one letter apart");
        let none = Index::default();
        let team = |n: &str| Book::new(None, &none).is_team(n);
        assert!(has(&|a, b| team(a) && team(b)), "two teams");
    }

    /// The index finds what reading the whole file found: the first entry by name or other spelling, a team, the
    /// entry for names that are not people (0.4.24).
    #[test]
    fn the_people_index_finds_what_reading_the_file_found() {
        let file: PeopleFile = serde_yaml::from_str(
            "people:\n  - name: Sam\n    also: [Samuel, S. Lee]\n  - name: Samuel\n    team: true\n  - name: Growth\n    team: true\n    also: [growth team]\n  - name: Not a person\n    also: [Harbor intake form, S. Lee]\n  - name: Priya Shah\n    also: [Priya, priya]\n    left: 2026-11-01\n",
        )
        .unwrap();
        let index = Index::new(Some(&file));
        let book = Book::new(Some(&file), &index);
        for name in ["Sam", "samuel", " SAMUEL ", "S. Lee", "Growth", "growth team", "Harbor intake form", "Not a person", "Priya", "Príya", "priya shah", "Dana", "Finance team", "finance@acme.example", "", "-"] {
            assert_eq!(book.entry(name), entry_for(Some(&file), name), "{:?}", name);
            // `is_team` as it was, reading the file
            let was = entry_for(Some(&file), name).and_then(|p| p.team).unwrap_or_else(|| name.contains('@') || fold(name).split(|c: char| !c.is_alphanumeric()).any(|w| w == "team"));
            assert_eq!(book.is_team(name), was, "{:?}", name);
            assert_eq!(book.key_of(name), entry_for(Some(&file), name).map(|p| fold(&p.name)).unwrap_or_else(|| fold(name)), "{:?}", name);
        }
        assert!(index.not_people.contains("harbor intake form") && !index.people.contains("harbor intake form"));
        assert!(index.people.contains("s. lee") && index.not_people.contains("s. lee"));
        assert_eq!(index.also_of.get("priya"), Some(&vec![4]));
        assert_eq!(Index::new(None).first.len(), 0);
    }

    /// `squashes_to` is `squash` and a comparison, with no new string for a plain name (0.4.24).
    #[test]
    fn squashes_to_says_what_squash_says() {
        let (people, _) = made_up_people(600, 11);
        let mut names: Vec<String> = people.into_iter().map(|p| p.name).collect();
        names.extend(["Priya Shah", "priya.shah", "PRIYA-SHAH", "  Priya   Shah ", "Prïya Shah", "ΣΟΦΙΑΣ", "Σοφιας", "", "?", "Straẞe", "\u{212A}elvin"].map(String::from));
        for a in &names {
            // the made-up names' first 80 and the hand-written ones at the end
            for b in names.iter().take(80).chain(names.iter().rev().take(11)) {
                let want = squash(b);
                assert_eq!(squashes_to(a, &want), squash(a) == want, "{:?} {:?}", a, b);
            }
        }
        assert!(squashes_to("  Priya   Shah ", "priyashah") && squashes_to("PRIYA-SHAH", "priyashah") && !squashes_to("Priya Shaw", "priyashah"));
    }
}
