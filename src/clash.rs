//! What a save might contradict (0.4.35), said in its answer beside what it stops (`stops_more`):
//!
//! - `parent_says` (Check A): a save that changes a kind's own text (`extends`), or adds a kind, quotes what the kind's
//!   parents say, nearest first, two at most, each once however many of its kinds changed: the description's first
//!   sentence and its last ones (rules come after what a thing is), then its newest decisions in force. A parent the
//!   save writes itself is not quoted: who reads a shared shape is said already (0.4.33, `Ontology::shared_words`:
//!   `propose_patch`'s "is shared" line, `describe`'s `shared`).
//! - `see_also` (Check B): a save that writes about a field of an entity that was there before (a changed description,
//!   a decision, or the entity's own words naming the field) lists up to three rules elsewhere about a field so called:
//!   in the rest of the space and the spaces it builds on, and in the other spaces of the workspace its caller may open
//!   that are loaded already. Rules come before definitions: decisions and guardrails' words, then shared shapes, then a
//!   field of the same name, then the rest.
//!
//! Neither is a warning: Lorefile can't tell whether two sentences agree, only put them side by side, and the AI asks
//! the person which is right. Both read only what the caller may read: never a private definition (`held`, the
//! caller's private set joined to the space's after the save, as `stops_more` reads it), never a space it can't open,
//! an archived one, or an internal one quoted into a space that isn't internal. What is quoted is plain text: no
//! character that shows as nothing (`ontology::invisible`). Both are bounded on every save: Check A reads the kinds in
//! the files the save writes; Check B reads the space after the save once and each other loaded space once,
//! `MAX_SPACES` at most, looking for `MAX_FIELDS` field names at most, with a cheap look at each text's words before
//! any sentence is read, and keeps the best three only.

use crate::ontology::{Ontology, Relationship};
use crate::private::{decision_name, Kind as P, PrivateSet, Scrub};
use crate::schema::{Decision, PropertySpec, TypeDef};
use indexmap::IndexMap;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How many parents `parent_says` quotes, nearest first.
pub const MAX_PARENTS: usize = 2;
/// About how long a parent's description is as quoted: its first sentence, then the last ones that fit.
pub const SAYS_MAX: usize = 400;
/// How many of a parent's decisions are quoted after it: the newest.
pub const DECIDED_MAX: usize = 3;
/// How many rules `see_also` lists.
pub const MAX_SEE_ALSO: usize = 3;
/// How long what `see_also` quotes of one text is: its sentences that name the field.
pub const QUOTE_MAX: usize = 300;
/// How many other spaces Check B reads on one save.
pub const MAX_SPACES: usize = 50;
/// How many field names Check B looks for on one save.
pub const MAX_FIELDS: usize = 100;
/// The key that carries what the note says of the two lists, from a save to the answer's last step, which takes it
/// out (`lines`): never in an answer a caller reads.
pub const NOTE_KEY: &str = "clash_note";

/// The other spaces of the workspace a save's caller may open (Check B), as the hub found them before the save.
#[derive(Default, Clone)]
pub struct Around {
    /// The space the save is in, by id.
    pub id: String,
    /// The other spaces it may open, already loaded, by id, in the workspace's order: `MAX_SPACES` at most.
    pub spaces: Vec<(String, Arc<crate::spaces::Loaded>)>,
    /// There were more such spaces than `MAX_SPACES`: the rest are not read.
    pub more: bool,
    /// The other spaces it may open that nobody has loaded since the server started: not read, and said so.
    pub unloaded: Vec<String>,
    /// The spaces some loaded space builds on, by id: every entity of one is a shared shape.
    pub bases: HashSet<String>,
    /// The caller asked for private definitions and may read them: another space's are quoted too, tagged.
    pub sees_private: bool,
    /// The spaces marked internal, by id; `None` when the workspace's list of spaces can't be read: then nothing from
    /// another space, or a space this one builds on, is quoted (fail closed).
    pub internal: Option<HashSet<String>>,
    /// Check B is not run (`learn_schema`'s draft: what it adds is new).
    pub no_fields: bool,
    /// What the same caller may be told to do next (0.4.38, `advice::steps`); `None` for a customer key.
    pub advice: Option<crate::advice::Around>,
}

impl Around {
    /// The space `id` alone, at `root` (its folder): no other space is read, and the internal marks are the
    /// workspace's beside it.
    pub fn alone(id: &str, root: &std::path::Path) -> Around {
        Around { id: id.to_string(), internal: internal_beside(root), ..Default::default() }
    }
}

/// The spaces marked internal in the workspace the space at `root` is in; `None` when its list can't be read. A build
/// with no server has no workspace list, so none.
pub fn internal_beside(root: &std::path::Path) -> Option<HashSet<String>> {
    #[cfg(feature = "serve")]
    {
        let Some(top) = root.parent().filter(|p| !p.as_os_str().is_empty()) else { return Some(HashSet::new()) };
        crate::space_list::read(top).ok().map(|l| l.internal().cloned().collect())
    }
    #[cfg(not(feature = "serve"))]
    {
        let _ = root;
        Some(HashSet::new())
    }
}

/// What a save's answer says of what it may contradict: the two lists, and what the note says of them.
#[derive(Debug, Default, Clone)]
pub struct Said {
    /// `parent_says`: `{ entity, space, lead, says }` each (and `private` for a caller who asked and may read it).
    pub parents: Vec<Json>,
    /// Parents with something to say past the `MAX_PARENTS` quoted.
    pub parents_more: usize,
    /// `see_also`: `{ space, item, says }` each (and `private`).
    pub see_also: Vec<Json>,
    /// Check B looked: the save writes about a field.
    pub looked: bool,
    /// The field names it looked for, as written, the first three.
    pub words: Vec<String>,
    /// Fields the save writes about that it didn't look for (past `MAX_FIELDS`).
    pub fields_more: usize,
    /// It stopped at `MAX_SPACES` other spaces.
    pub spaces_more: bool,
    /// Other spaces the caller may open that nobody has loaded since the server started.
    pub unloaded: Vec<String>,
}

impl Said {
    /// The answer's keys: `parent_says` and `see_also` (only when not empty), and what the note says of them
    /// (`NOTE_KEY`, which the answer's last step takes out).
    pub fn put(&self, j: &mut Json) {
        if !self.parents.is_empty() {
            j["parent_says"] = json!(self.parents);
        }
        if !self.see_also.is_empty() {
            j["see_also"] = json!(self.see_also);
        }
        if !self.parents.is_empty() || self.looked {
            j[NOTE_KEY] = json!({ "parents_more": self.parents_more, "looked": self.looked, "words": self.words, "fields_more": self.fields_more, "spaces_more": self.spaces_more, "unloaded": self.unloaded });
        }
    }
}

/// What the note says first, from an answer as its caller reads it (after the private guard: a list it took out says
/// nothing) and what the save put in `NOTE_KEY`: a line for `parent_says`, a line for `see_also` (or, with none, for the
/// spaces Check B couldn't read), each starting "Before you go on: ".
pub fn lines(answer: &Json, note: &Json) -> Vec<String> {
    let has = |k: &str| answer[k].as_array().is_some_and(|a| !a.is_empty());
    let mut out = Vec::new();
    if has("parent_says") {
        let more = match note["parents_more"].as_u64().unwrap_or(0) {
            0 => String::new(),
            1 => "; 1 more parent not quoted".to_string(),
            n => format!("; {} more parents not quoted", n),
        };
        out.push(format!("Before you go on: your kinds get the rules of what they build on (`parent_says`{}). If your change says the opposite, tell the user both and ask which is right; never change a shared shape for one kind. Until they say, add an open question on your kind that names both.", more));
    }
    if note["looked"].as_bool() != Some(true) {
        return out;
    }
    let words: Vec<String> = note["words"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).map(|w| format!("`{}`", w)).collect();
    let unloaded: Vec<&str> = note["unloaded"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
    let mut tail = String::new();
    if !unloaded.is_empty() {
        let named = if unloaded.len() <= 5 { format!(", {}", crate::validate::and_words(&unloaded)) } else { String::new() };
        let them = if unloaded.len() == 1 { "it" } else { "them" };
        tail.push_str(&format!(" ({} not looked at{}: nobody has opened {} since the server started; `search` {} for {} before you go on)", plural(unloaded.len(), "space"), named, them, them, or_words(&words)));
    }
    let fields_more = note["fields_more"].as_u64().unwrap_or(0);
    if fields_more > 0 {
        tail.push_str(&format!(" (looked for {} of the fields you wrote about, not the other {})", MAX_FIELDS, fields_more));
    }
    let capped = note["spaces_more"].as_bool() == Some(true);
    if has("see_also") {
        let stop = if capped { format!("; {} spaces looked at, the rest not", MAX_SPACES) } else { String::new() };
        out.push(format!("Before you go on: other rules name this field (`see_also`{}). If one says the opposite of your change, tell the user both and ask which is right, then fix the wrong one in its own space. Until they say, add an open question on your field that names both.{}", stop, tail));
    } else if capped || !tail.is_empty() {
        // past the stop, nothing found says only that nothing was found where it looked (the 0.4.35 re-check, N9)
        let stop = if capped { format!(" ({} spaces looked at, the rest not)", MAX_SPACES) } else { String::new() };
        out.push(format!("Before you go on: no rule elsewhere that names {} was found in the spaces looked at{}{}.", or_words(&words), stop, tail));
    }
    out
}

/// "2 spaces", "1 space".
fn plural(n: usize, word: &str) -> String {
    format!("{} {}{}", n, word, if n == 1 { "" } else { "s" })
}

/// "`region`", "`region` or `channel`".
fn or_words(words: &[String]) -> String {
    match words {
        [] => "this field".to_string(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} or {}", first.join(", "), last),
    }
}

/// The space a definition of the space at `ont` lives in when nobody said: its folder's name, as a workspace names it.
pub fn space_id(ont: &Ontology) -> String {
    ont.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| ont.manifest.name.clone())
}

/// The files a save writes, as the space names them.
fn own_files(files: &[(String, String)]) -> HashSet<String> {
    files.iter().map(|(f, _)| f.trim().trim_start_matches("./").replace('\\', "/")).collect()
}

/// What a kind says itself: its definition without its parent's fields, its binding and its rows. A save that changes
/// only those (a binding, a row) changes nothing a parent's rules are about (0.4.35 review).
fn own_text(t: &TypeDef) -> Json {
    let mut v = serde_json::to_value(t).unwrap_or(Json::Null);
    if let Some(o) = v.as_object_mut() {
        for k in ["file", "source", "sample", "copies", "instances", "row_from", "inherited", "where_all", "rows_of", "domain_follows", "extension", "added", "extra", "review_by"] {
            o.remove(k);
        }
        if let Some(Json::Object(props)) = o.get_mut("properties") {
            props.retain(|k, _| !t.inherited.contains_key(k));
        }
    }
    without_questions(&mut v);
    v
}

/// Whether a decision is a rule: decided. An open question, or a conflict a person still has to settle, is no rule: a
/// save that only adds one (as the note asks for) starts neither check again (the 0.4.35 re-check).
fn is_rule(d: &Decision) -> bool {
    d.status_word() == "decided"
}

/// A definition's value with every decision that is no rule taken out of each `decided:` list in it, its fields' too.
fn without_questions(v: &mut Json) {
    match v {
        Json::Object(m) => {
            if let Some(Json::Array(list)) = m.get_mut("decided") {
                list.retain(|d| d.get("status").and_then(|s| s.as_str()).is_none_or(|s| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("decided")));
                // an empty list reads as none, as it is written
                if list.is_empty() {
                    m.remove("decided");
                }
            }
            m.values_mut().for_each(without_questions);
        }
        Json::Array(a) => a.iter_mut().for_each(without_questions),
        _ => {}
    }
}

/// Whether the save changes this entity's own text, or adds it.
fn entity_changed(before: &Ontology, t: &TypeDef) -> bool {
    before.types.get(&t.name).is_none_or(|b| own_text(b) != own_text(t))
}

/// The space a definition of this file lives in: a base's (`uses/space-acme-base/…`), else `here`.
fn home(ont: &Ontology, file: &str, here: &str) -> String {
    match ont.layer_of(file) {
        Some(l) => l.strip_prefix("space ").map(str::to_string).unwrap_or(l),
        None => here.to_string(),
    }
}

/// A text as it is quoted: every character that shows as nothing taken out, line breaks and runs of spaces made one
/// space (before any cut, so hidden characters take none of the length).
fn plain(s: &str) -> String {
    let kept: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !crate::ontology::invisible(*c)).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A statement ending as a sentence does.
fn closed(s: &str) -> String {
    if s.ends_with(['.', '!', '?', '…']) { s.to_string() } else { format!("{}.", s) }
}

/// A plain text's sentences, in order: each ends at `.`, `!` or `?` before a space.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if matches!(c, '.' | '!' | '?') && (i + 1 >= text.len() || b[i + 1] == b' ') {
            let s = text[start..i + 1].trim();
            if !s.is_empty() {
                out.push(s);
            }
            start = i + 1;
        }
    }
    let s = text[start..].trim();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

/// At most `max` characters of a plain text, cut after a word, with "…".
fn shortened(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let short: String = t.chars().take(max.saturating_sub(1)).collect();
    let at = short.rfind(' ').filter(|&i| i > 0).unwrap_or(short.len());
    format!("{}…", short[..at].trim_end())
}

/// A parent's description as `parent_says` quotes it: whole when it fits `SAYS_MAX`; else its first sentence, " … ",
/// and the last whole sentences that fit, rules coming after what a thing is, then where to read all of it.
fn parent_quote(description: &str, entity: &str, space: &str) -> String {
    let t = plain(description);
    if t.chars().count() <= SAYS_MAX {
        return t;
    }
    let all = sentences(&t);
    let first = shortened(all.first().copied().unwrap_or(""), SAYS_MAX / 2);
    let mut room = SAYS_MAX.saturating_sub(first.chars().count() + 3);
    let mut last: Vec<String> = Vec::new();
    for s in all.iter().skip(1).rev() {
        let n = s.chars().count() + 1;
        if n > room {
            // the last sentence alone is too long: its end, where its rule is
            if last.is_empty() && room > 40 {
                let tail: Vec<char> = s.chars().collect();
                let from = tail.len().saturating_sub(room - 2);
                let end: String = tail[from..].iter().collect();
                let end = end.split_once(' ').map(|(_, r)| r.to_string()).unwrap_or(end);
                last.push(format!("…{}", end));
            }
            break;
        }
        room -= n;
        last.push(s.to_string());
    }
    last.reverse();
    let middle = if last.is_empty() { String::new() } else { format!(" … {}", last.join(" ")) };
    format!("{}{} (cut: `describe` {} in {} reads all of it)", first, middle, entity, space)
}

/// The places (from 0) of a definition's decisions still in force: decided (not an open question, not a conflict),
/// with words, and not replaced by a later one, by Lorefile's own rule (`decisions::replaced`: by `id`, or by a day only
/// when one decision with no `id` was made that day, never the one doing the replacing).
fn in_force(list: &[Decision]) -> Vec<usize> {
    let replaced = if list.iter().any(|d| d.supersedes.as_deref().is_some_and(|s| !s.trim().is_empty())) {
        let rows: Vec<crate::decisions::Row> = list
            .iter()
            .map(|d| crate::decisions::Row { on: "entity", name: String::new(), id: d.id.clone(), by: String::new(), at: d.at.clone(), status: d.status_word(), statement: String::new(), sources: Vec::new(), supersedes: d.supersedes.clone(), file: String::new(), open: String::new(), facts: None, private: false })
            .collect();
        crate::decisions::replaced(&rows)
    } else {
        HashSet::new()
    };
    (0..list.len()).filter(|i| !replaced.contains(i) && list[*i].status_word() == "decided" && !list[*i].statement.trim().is_empty()).collect()
}

/// What a parent says, as `parent_says` quotes it: its description (`parent_quote`), then its newest decisions in force
/// by their day, oldest of them first.
fn parent_words(t: &TypeDef, held: Option<&PrivateSet>, space: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let d = parent_quote(&t.description, &t.name, space);
    if !d.is_empty() {
        parts.push(d);
    }
    let hidden = |i: usize| held.is_some_and(|s| s.is_private(P::Decision, &decision_name(P::Entity, &t.name, i + 1)));
    let mut kept: Vec<usize> = in_force(&t.decided).into_iter().filter(|i| !hidden(*i)).collect();
    kept.sort_by(|a, b| t.decided[*a].at.trim().cmp(t.decided[*b].at.trim()));
    let newest: Vec<String> = kept[kept.len().saturating_sub(DECIDED_MAX)..].iter().map(|i| closed(&shortened(&plain(&t.decided[*i].statement), QUOTE_MAX))).filter(|s| s.len() > 1).collect();
    if !newest.is_empty() {
        parts.push(format!("Decided: {}", newest.join(" ")));
    }
    parts.join(" ")
}

/// Whether a space's text may be quoted into a save in `here`: always its own and a pack's it uses; another only when
/// the workspace's list was read (fail closed); then always a space `here` builds on (`bases`: its words are this
/// space's already, for whoever reads it, and no customer key reads a space built on an internal one), and any other
/// one only when it isn't internal, or `here` is internal too.
fn quotable(id: &str, ctx: &Ctx<'_>) -> bool {
    // a pack (`pack personal`) is no space: what it brings is read in this one
    if id == ctx.here || id.starts_with("pack ") {
        return true;
    }
    match ctx.internal {
        None => false,
        Some(marks) => ctx.bases.contains(id) || !marks.contains(id) || marks.contains(ctx.here),
    }
}

/// Check A: what the parents of the kinds a save changes say, nearest first, `MAX_PARENTS` at most, each once with how
/// many of its kinds the save changes (`{ entity, space, lead, says }`), and how many more had something to say.
fn parent_says(before: &Ontology, after: &Ontology, own: &HashSet<String>, ctx: &Ctx<'_>) -> (Vec<Json>, usize) {
    let hidden = |n: &str| ctx.held.is_some_and(|s| s.is_private(P::Entity, n));
    // each parent, how near it is to the nearest kind the save changes, and the kinds it changes under it
    let mut parents: IndexMap<String, (usize, Vec<&str>)> = IndexMap::new();
    for t in after.types.values().filter(|t| t.parent.is_some() && own.contains(t.file.as_str()) && entity_changed(before, t)) {
        for (depth, p) in after.ancestors(&t.name).into_iter().enumerate() {
            let e = parents.entry(p).or_insert((depth, Vec::new()));
            e.0 = e.0.min(depth);
            e.1.push(t.name.as_str());
        }
    }
    let mut list: Vec<(String, usize, Vec<&str>)> = parents.into_iter().map(|(p, (d, ks))| (p, d, ks)).collect();
    list.sort_by_key(|(_, d, _)| *d);
    let mut out = Vec::new();
    let mut more = 0;
    for (p, _, kinds) in list {
        let Some(pt) = after.types.get(&p) else { continue };
        // a parent the save writes itself: who reads it is said already (`Ontology::shared_words`)
        if (own.contains(pt.file.as_str()) && entity_changed(before, pt)) || hidden(&p) {
            continue;
        }
        let space = home(after, &pt.file, ctx.here);
        if !quotable(&space, ctx) {
            continue;
        }
        let says = parent_words(pt, ctx.held, &space);
        if says.is_empty() {
            continue;
        }
        if out.len() >= MAX_PARENTS {
            more += 1;
            continue;
        }
        let lead = match kinds.as_slice() {
            [one] if !hidden(one) => format!("{} builds on {} · {}, which says:", one, space, p),
            [_] => format!("A kind you changed builds on {} · {}, which says:", space, p),
            _ => format!("These {} build on {} · {}, which says:", kinds.len(), space, p),
        };
        let mut item = json!({ "entity": plain(&p), "space": plain(&space), "lead": plain(&lead), "says": says });
        if let Some(w) = ctx.tags.and_then(|s| crate::private::tag_words(s, P::Entity, &p)) {
            item["private"] = json!(w);
        }
        out.push(item);
    }
    (out, more)
}

/// The fields a save writes about, by entity and name, in the files it writes. Only fields of an entity that was there
/// before: one whose description it changes (a field that was there too), one on which it adds a decision, one an
/// extension in these files adds to (`added`), and, when it changes the entity's own description or adds a decision on
/// the entity, each of the entity's fields (its parent's too) that the new words name. Never the fields of an entity
/// it adds: their names are a new entity's, mostly common ones.
fn written_fields(before: &Ontology, after: &Ontology, own: &HashSet<String>, held: Option<&PrivateSet>) -> Vec<(String, String)> {
    // a field its caller may not read is never looked for, so never named back (the 0.4.35 re-check, B3): its own, a
    // copy from a private parent or field set, a field of a private entity
    let readable = |e: &str, f: &str| !held.is_some_and(|s| s.is_private(P::Field, &format!("{}.{}", e, f)));
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut push = |e: &str, f: &str, out: &mut Vec<(String, String)>| {
        if seen.insert((e.to_string(), f.to_string())) {
            out.push((e.to_string(), f.to_string()));
        }
    };
    for t in after.types.values() {
        let Some(was) = before.types.get(&t.name) else { continue };
        for (f, spec) in t.own_properties() {
            let file = t.added.get(f).map(String::as_str).unwrap_or(&t.file);
            if !own.contains(file) {
                continue;
            }
            let PropertySpec::Full(p) = spec else { continue };
            if !readable(&t.name, f) {
                continue;
            }
            let (existed, old_text, old_said): (bool, String, HashSet<String>) = match was.properties.get(f) {
                Some(PropertySpec::Full(q)) => (true, plain(&q.description), q.decided.iter().map(|d| plain(&d.statement)).collect()),
                Some(PropertySpec::Short(_)) => (true, String::new(), HashSet::new()),
                None => (false, String::new(), HashSet::new()),
            };
            let described = existed && !p.description.trim().is_empty() && plain(&p.description) != old_text;
            let decided = p.decided.iter().filter(|d| is_rule(d)).any(|d| !d.statement.trim().is_empty() && !old_said.contains(&plain(&d.statement)));
            if described || decided {
                push(&t.name, f, &mut out);
            }
        }
        if !own.contains(t.file.as_str()) {
            continue;
        }
        // the entity's own words: each of its fields they name
        let mut new: Vec<String> = Vec::new();
        if !t.description.trim().is_empty() && plain(&t.description) != plain(&was.description) {
            new.push(plain(&t.description));
        }
        let old_said: HashSet<String> = was.decided.iter().map(|d| plain(&d.statement)).collect();
        new.extend(t.decided.iter().filter(|d| is_rule(d)).map(|d| plain(&d.statement)).filter(|s| !s.is_empty() && !old_said.contains(s)));
        if new.is_empty() {
            continue;
        }
        let names: Vec<&str> = t.properties.keys().map(String::as_str).filter(|f| readable(&t.name, f)).collect();
        let w = Words::new(&names);
        let mut found: Vec<usize> = Vec::new();
        for text in &new {
            w.all_in(text, &mut found);
        }
        found.sort_unstable();
        found.dedup();
        for n in found {
            push(&t.name, names[w.field[n]], &mut out);
        }
    }
    out
}

/// A name's words as Check B reads them: whole words of letters and digits, any case, `_` read as a space
/// (`region_code` is "region code").
fn words_of(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// A text's words: the byte ranges of its runs of letters and digits.
fn tokens(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                out.push((a, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(a) = start {
        out.push((a, s.len()));
    }
    out
}

/// `w` in lower case, in `buf`: one buffer for every word of a scan, so a word costs no new string.
fn lower_into<'b>(buf: &'b mut String, w: &str) -> &'b str {
    buf.clear();
    for c in w.chars() {
        buf.extend(c.to_lowercase());
    }
    buf.as_str()
}

/// The field names a save writes about, each as its words, indexed by its whole word sequence ("region code") and by
/// its first word with the lengths that start with it: a text is read once, word by word, and at each word only the
/// lengths a name has are tried, however many fields share that first word.
struct Words {
    names: Vec<Vec<String>>,
    /// For each name, the place of the first field so called in the list it was made from.
    field: Vec<usize>,
    keys: HashMap<String, usize>,
    lens: HashMap<String, Vec<usize>>,
    /// The byte lengths of the first words (`FIRST_LENS` and longer as the last): a word of another length is no first
    /// word, and costs no lookup.
    sizes: [bool; FIRST_LENS + 1],
    /// The first words by their byte length, up to `FIRST_LENS`: what a plain ASCII text's words are compared with.
    by_len: Vec<Vec<String>>,
}

/// How many byte lengths of first words `Words::sizes` tells apart; longer ones share its last place.
const FIRST_LENS: usize = 32;

impl Words {
    fn new(fields: &[&str]) -> Words {
        let mut w = Words { names: Vec::new(), field: Vec::new(), keys: HashMap::new(), lens: HashMap::new(), sizes: [false; FIRST_LENS + 1], by_len: vec![Vec::new(); FIRST_LENS + 1] };
        for (i, f) in fields.iter().enumerate() {
            let name = words_of(f);
            let key = name.join(" ");
            if name.is_empty() || w.keys.contains_key(&key) {
                continue;
            }
            w.keys.insert(key, w.names.len());
            w.sizes[name[0].len().min(FIRST_LENS)] = true;
            // a first word met for the first time, by the map: one lookup a name, however many share its length
            if name[0].len() <= FIRST_LENS && !w.lens.contains_key(&name[0]) {
                w.by_len[name[0].len()].push(name[0].clone());
            }
            let lens = w.lens.entry(name[0].clone()).or_default();
            if !lens.contains(&name.len()) {
                lens.push(name.len());
            }
            w.field.push(i);
            w.names.push(name);
        }
        w
    }

    /// The number of the field so called, by its words: a field of the same name as one the save writes about.
    #[cfg(test)]
    fn index_of(&self, field: &str) -> Option<usize> {
        self.index_in(field, &mut String::new())
    }

    /// `index_of`, building its key in `key`: one buffer for a whole scan, and no further for a name whose first word
    /// starts none.
    fn index_in(&self, field: &str, key: &mut String) -> Option<usize> {
        key.clear();
        for w in field.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            let first = key.is_empty();
            if !first {
                key.push(' ');
            }
            key.extend(w.chars().flat_map(char::to_lowercase));
            if first && (!self.sizes[key.len().min(FIRST_LENS)] || !self.lens.contains_key(key.as_str())) {
                return None;
            }
        }
        self.keys.get(key.as_str()).copied()
    }

    /// Whether any word of `text` starts a name: the cheap look before any sentence is read, with no new string for a
    /// word, and no lookup for a word of a length no first word has.
    fn any(&self, text: &str, buf: &mut String) -> bool {
        // most texts are plain ASCII: their words are compared byte by byte with the first words of the same length
        if text.is_ascii() {
            let b = text.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if !b[i].is_ascii_alphanumeric() {
                    i += 1;
                    continue;
                }
                let a = i;
                while i < b.len() && b[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let found = match self.by_len.get(i - a) {
                    Some(firsts) => firsts.iter().any(|f| f.as_bytes().eq_ignore_ascii_case(&b[a..i])),
                    None => self.sizes[FIRST_LENS] && self.lens.contains_key(lower_into(buf, &text[a..i])),
                };
                if found {
                    return true;
                }
            }
            return false;
        }
        let mut start: Option<usize> = None;
        for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
            if c.is_alphanumeric() {
                start.get_or_insert(i);
                continue;
            }
            let Some(a) = start.take() else { continue };
            let w = &text[a..i];
            if w.is_ascii() && !self.sizes[w.len().min(FIRST_LENS)] {
                continue;
            }
            let low = if w.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) { w } else { lower_into(buf, w) };
            if self.lens.contains_key(low) {
                return true;
            }
        }
        false
    }

    /// The names in `s`, each with the byte range it covers, in order.
    fn matches(&self, s: &str, buf: &mut String, key: &mut String) -> Vec<(usize, usize, usize)> {
        let toks = tokens(s);
        let mut out = Vec::new();
        for i in 0..toks.len() {
            let Some(lens) = self.lens.get(lower_into(buf, &s[toks[i].0..toks[i].1])) else { continue };
            for &len in lens {
                if i + len > toks.len() {
                    continue;
                }
                key.clear();
                for (k, (a, b)) in toks[i..i + len].iter().enumerate() {
                    if k > 0 {
                        key.push(' ');
                    }
                    key.extend(s[*a..*b].chars().flat_map(char::to_lowercase));
                }
                if let Some(&n) = self.keys.get(key.as_str()) {
                    out.push((n, toks[i].0, toks[i + len - 1].1));
                }
            }
        }
        out
    }

    /// Every name `text` holds, added to `found`.
    fn all_in(&self, text: &str, found: &mut Vec<usize>) {
        let (mut buf, mut key) = (String::new(), String::new());
        found.extend(self.matches(text, &mut buf, &mut key).into_iter().map(|(n, _, _)| n));
    }

    /// What `see_also` quotes of a plain text: every sentence that names one of the fields, in order, at most `max`
    /// characters, the later ones kept when they don't all fit ("… " before them); one sentence too long to fit, cut to
    /// the words around the name. `first`: with none, its first sentence (a field of the same name). `None` with none.
    fn quote(&self, text: &str, max: usize, first: bool, buf: &mut String, key: &mut String) -> Option<String> {
        let all = sentences(text);
        let hits: Vec<(&str, usize)> = all.iter().filter_map(|s| self.matches(s, buf, key).first().map(|m| (*s, m.1))).collect();
        if hits.is_empty() {
            return all.first().filter(|_| first).map(|s| shortened(s, max));
        }
        let mut picked: Vec<String> = Vec::new();
        let mut used = 0;
        for (s, at) in hits.iter().rev() {
            let n = s.chars().count() + usize::from(!picked.is_empty());
            if used + n <= max {
                used += n;
                picked.push(s.to_string());
            } else {
                if picked.is_empty() {
                    picked.push(window(s, *at, max));
                }
                break;
            }
        }
        let dropped = picked.len() < hits.len();
        picked.reverse();
        Some(format!("{}{}", if dropped { "… " } else { "" }, picked.join(" ")))
    }
}

/// At most `max` characters of a sentence around the name at byte `at`, cut at words, "…" where cut.
fn window(s: &str, at: usize, max: usize) -> String {
    let before: Vec<char> = s[..at].chars().collect();
    let lead = before.len().min(max / 3);
    let cut_front = lead < before.len();
    let mut start: String = before[before.len() - lead..].iter().collect();
    if cut_front {
        start = start.split_once(' ').map(|(_, r)| r.to_string()).unwrap_or(start);
    }
    let room = max.saturating_sub(start.chars().count() + 2);
    let tail = shortened(&s[at..], room);
    format!("{}{}{}", if cut_front { "…" } else { "" }, start, tail)
}

/// What a text of a definition is said by.
#[derive(Clone, Copy)]
enum Of<'o> {
    Entity(&'o str),
    /// A field of an entity: the entity, the field.
    Field(&'o str, &'o str),
    FieldSet(&'o str, &'o str),
    Link(&'o Relationship),
    Guardrail(&'o str),
    Action(&'o str),
    Metric(&'o str),
    Function(&'o str),
    Source(&'o str),
    Word(&'o str),
}

impl Of<'_> {
    /// As `see_also` names it: `DailyOrders`, `Mapping.region`, `guardrail SUP-002`.
    fn label(&self) -> String {
        plain(&match self {
            Of::Entity(n) => n.to_string(),
            Of::Field(e, f) | Of::FieldSet(e, f) => format!("{}.{}", e, f),
            Of::Link(r) => format!("link {}", r.qualified()),
            Of::Guardrail(n) => format!("guardrail {}", n),
            Of::Action(n) => format!("action {}", n),
            Of::Metric(n) => format!("metric {}", n),
            Of::Function(n) => format!("function {}", n),
            Of::Source(n) => format!("source {}", n),
            Of::Word(n) => format!("word {}", n),
        })
    }

    /// What it is, as the private set names it.
    fn item(&self) -> (P, String) {
        match self {
            Of::Entity(n) => (P::Entity, n.to_string()),
            Of::Field(e, f) | Of::FieldSet(e, f) => (P::Field, format!("{}.{}", e, f)),
            Of::Link(r) => (P::Link, r.qualified()),
            Of::Guardrail(n) => (P::Guardrail, n.to_string()),
            Of::Action(n) => (P::Action, n.to_string()),
            Of::Metric(n) => (P::Metric, n.to_string()),
            Of::Function(n) => (P::Function, n.to_string()),
            Of::Source(n) => (P::Source, n.to_string()),
            Of::Word(n) => (P::Word, n.to_string()),
        }
    }

    /// Whether this caller may not read it (or, with `decision`, that decision of it).
    fn hidden(&self, set: &PrivateSet, decision: Option<usize>) -> bool {
        let (kind, name) = self.item();
        if set.is_private(kind, &name) {
            return true;
        }
        if let Of::FieldSet(s, _) = self {
            if set.is_private(P::FieldSet, s) {
                return true;
            }
        }
        decision.is_some_and(|n| set.is_private(P::Decision, &decision_name(kind, &name, n)))
    }

    /// How a caller who may read private definitions is told this one is (`private` on the item), as `search` tags it.
    fn tag(&self, set: &PrivateSet, decision: Option<usize>) -> Option<String> {
        let (kind, name) = self.item();
        crate::private::tag_words(set, kind, &name).or_else(|| decision.and_then(|n| crate::private::tag_words(set, P::Decision, &decision_name(kind, &name, n))))
    }
}

/// Which text of a definition it is, for its rank.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// An entity's description: a shared shape's ranks before other descriptions.
    Entity,
    /// A field's description.
    Field,
    /// Any other description.
    Words,
    /// A decision (its place in its list, from 1), quoted "Decided: …".
    Decision(usize),
    /// A guardrail's description or rationale.
    Rule,
}

/// One text of a definition, as Check B reads it.
struct Text<'o> {
    of: Of<'o>,
    file: &'o str,
    text: &'o str,
    part: Part,
    /// The field's own name, for a field's texts.
    field: Option<&'o str>,
}

/// Every description and decision in force of a space, in order, until `f` says to stop. Retired definitions are left
/// out, and so are a kind's copies of its parent's fields.
fn each_text<'o>(o: &'o Ontology, f: &mut dyn FnMut(Text<'o>) -> bool) {
    macro_rules! emit {
        ($of:expr, $file:expr, $text:expr, $part:expr, $field:expr) => {
            if !$text.trim().is_empty() && !f(Text { of: $of, file: $file, text: $text, part: $part, field: $field }) {
                return;
            }
        };
    }
    macro_rules! decided {
        ($of:expr, $file:expr, $list:expr, $field:expr) => {
            for n in in_force($list) {
                emit!($of, $file, $list[n].statement.as_str(), Part::Decision(n + 1), $field);
            }
        };
    }
    for t in o.types.values().filter(|t| t.retired.is_none()) {
        let of = Of::Entity(&t.name);
        emit!(of, &t.file, &t.description, Part::Entity, None);
        decided!(of, &t.file, &t.decided, None);
        for (name, spec) in t.own_properties() {
            let PropertySpec::Full(p) = spec else { continue };
            if p.retired.is_some() {
                continue;
            }
            let file = t.added.get(name).map(String::as_str).unwrap_or(&t.file);
            let of = Of::Field(&t.name, name);
            emit!(of, file, &p.description, Part::Field, Some(name.as_str()));
            decided!(of, file, &p.decided, Some(name.as_str()));
        }
    }
    for s in o.field_sets.values() {
        for (name, spec) in &s.properties {
            let PropertySpec::Full(p) = spec else { continue };
            let of = Of::FieldSet(&s.name, name);
            emit!(of, &s.file, &p.description, Part::Field, Some(name.as_str()));
            decided!(of, &s.file, &p.decided, Some(name.as_str()));
        }
    }
    for r in o.relationships.iter().filter(|r| r.retired.is_none()) {
        emit!(Of::Link(r), &r.file, &r.description, Part::Words, None);
        decided!(Of::Link(r), &r.file, &r.decided, None);
    }
    for c in o.constraints.values() {
        let of = Of::Guardrail(&c.id);
        emit!(of, &c.file, &c.description, Part::Rule, None);
        emit!(of, &c.file, &c.rationale, Part::Rule, None);
        decided!(of, &c.file, &c.decided, None);
    }
    for a in o.actions.values().filter(|a| a.retired.is_none()) {
        emit!(Of::Action(&a.name), &a.file, &a.description, Part::Words, None);
        decided!(Of::Action(&a.name), &a.file, &a.decided, None);
    }
    for m in o.metrics.values().filter(|m| m.retired.is_none()) {
        emit!(Of::Metric(&m.name), &m.file, &m.description, Part::Words, None);
        decided!(Of::Metric(&m.name), &m.file, &m.decided, None);
    }
    for x in o.functions.values().filter(|x| x.retired.is_none()) {
        emit!(Of::Function(&x.name), &x.file, &x.description, Part::Words, None);
        decided!(Of::Function(&x.name), &x.file, &x.decided, None);
    }
    for s in o.sources.values().filter(|s| s.retired.is_none()) {
        emit!(Of::Source(&s.connection), &s.file, &s.description, Part::Words, None);
        decided!(Of::Source(&s.connection), &s.file, &s.decided, None);
    }
    for g in o.glossary.iter().filter(|g| g.retired.is_none()) {
        emit!(Of::Word(&g.term), g.file_or_default(), &g.description, Part::Words, None);
        decided!(Of::Word(&g.term), g.file_or_default(), &g.decided, None);
    }
}

/// Who a save's answer is for, and where: what both checks read with.
struct Ctx<'c> {
    /// The space the save is in, by id.
    here: &'c str,
    /// What its caller may not read here (`None`: it may read everything, or the space keeps nothing private).
    held: Option<&'c PrivateSet>,
    /// What the space keeps private, for a caller who asked and may read it: each such item is tagged.
    tags: Option<&'c PrivateSet>,
    /// The spaces marked internal (`None`: unknown, so nothing from another space).
    internal: Option<&'c HashSet<String>>,
    /// The spaces the saved space builds on, by id (`uses:`, its bases' too): quoted, internal or not.
    bases: &'c HashSet<String>,
}

/// One space as Check B reads it.
struct Place<'p> {
    ont: &'p Ontology,
    /// Its id: where a definition in its own files lives.
    id: &'p str,
    /// The space the save is in: the files of the spaces it builds on are read as theirs. Any other space's are left
    /// out: each is read on its own, when its caller may open it.
    saved: bool,
    /// What its caller may not read here.
    hide: Option<&'p PrivateSet>,
    /// What it keeps private, for a caller who may read it: tagged.
    tags: Option<&'p PrivateSet>,
    /// The last guard on what is quoted from another space, for a caller who may not read its private definitions.
    scrub: Option<&'p Scrub>,
    /// Other spaces build on it: each of its entities is a shared shape.
    base: bool,
    /// The files the save writes, and the texts they held before: a text the save wrote is never quoted back.
    own: Option<(&'p HashSet<String>, &'p HashSet<String>)>,
    /// What is never quoted, by space and item: the fields the save writes about, and what `parent_says` quotes.
    skip: &'p HashSet<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Hit {
    rank: u8,
    space: String,
    item: String,
    says: String,
    private: Option<String>,
}

/// The best rules found so far, `MAX_SEE_ALSO` at most, one per item at its best rank, by rank and then in the order
/// they were found. Ranks: 0 a decision on a field of the same name, 1 any other decision or a guardrail's words, 2 a
/// shared shape's description, 3 a field of the same name's description, 4 any other description.
struct Found<'w> {
    words: &'w Words,
    best: Vec<Hit>,
    buf: String,
    key: String,
}

impl Found<'_> {
    /// Nothing can come in any more: the best are all of the first rank.
    fn done(&self) -> bool {
        self.best.len() >= MAX_SEE_ALSO && self.best.iter().all(|h| h.rank == 0)
    }

    /// A rule of this rank can't come in: the best are full of ones as good.
    fn full_for(&self, rank: u8) -> bool {
        self.best.len() >= MAX_SEE_ALSO && self.best.last().is_some_and(|w| w.rank <= rank)
    }

    fn put(&mut self, hit: Hit) {
        if let Some(i) = self.best.iter().position(|h| h.space == hit.space && h.item == hit.item) {
            if self.best[i].rank <= hit.rank {
                return;
            }
            self.best.remove(i);
        }
        let at = self.best.iter().position(|h| h.rank > hit.rank).unwrap_or(self.best.len());
        self.best.insert(at, hit);
        self.best.truncate(MAX_SEE_ALSO);
    }

    fn read(&mut self, p: &Place<'_>, ctx: &Ctx<'_>) {
        let kinds: HashSet<&str> = p.ont.types.values().filter_map(|t| t.parent.as_deref()).collect();
        each_text(p.ont, &mut |x| {
            if self.done() {
                return false;
            }
            let base_file = x.file.starts_with("uses/");
            if base_file && !p.saved {
                return true;
            }
            // a field of the same name counts even when its words don't name it
            let same = x.field.and_then(|f| self.words.index_in(f, &mut self.key)).is_some();
            let rank = match (x.part, x.of) {
                (Part::Decision(_), _) if same => 0,
                (Part::Decision(_) | Part::Rule, _) => 1,
                (Part::Entity, Of::Entity(name)) if p.base || base_file || kinds.contains(name) => 2,
                (Part::Field, _) if same => 3,
                _ => 4,
            };
            if self.full_for(rank) || (!same && !self.words.any(x.text, &mut self.buf)) {
                return true;
            }
            let decision = match x.part {
                Part::Decision(n) => Some(n),
                _ => None,
            };
            if p.hide.is_some_and(|s| x.of.hidden(s, decision)) {
                return true;
            }
            let space = if base_file { home(p.ont, x.file, p.id) } else { p.id.to_string() };
            if base_file && !quotable(&space, ctx) {
                return true;
            }
            let key = (space, x.of.label());
            if p.skip.contains(&key) {
                return true;
            }
            let text = plain(x.text);
            // what the save wrote itself is its own: never said back to it
            if let Some((files, was)) = p.own {
                if files.contains(x.file) && !was.contains(&text) {
                    return true;
                }
            }
            let max = if decision.is_some() { QUOTE_MAX - 9 } else { QUOTE_MAX };
            let Some(quoted) = self.words.quote(&text, max, same, &mut self.buf, &mut self.key) else { return true };
            let quoted = if decision.is_some() { format!("Decided: {}", quoted) } else { quoted };
            let says = match p.scrub {
                Some(s) => plain(&s.text(&quoted)),
                None => quoted,
            };
            let private = p.tags.and_then(|s| x.of.tag(s, decision));
            let (space, item) = key;
            self.put(Hit { rank, space, item, says, private });
            true
        });
    }
}

/// What a save may contradict, both checks (`Said`). `before` and `after`: the space as its caller read it and with the
/// save; `files`: what the save writes; `held`: what its caller may not read; `tags`: what the space keeps private, for
/// a caller who asked and may read it; `around`: the other spaces it may open (`None` outside a hub's save: only this
/// space and the ones it builds on).
pub fn check(before: &Ontology, after: &Ontology, files: &[(String, String)], held: Option<&PrivateSet>, tags: Option<&PrivateSet>, around: Option<&Around>) -> Said {
    let own = own_files(files);
    let mut said = Said::default();
    if own.is_empty() {
        return said;
    }
    let here = around.map(|a| a.id.clone()).unwrap_or_else(|| space_id(before));
    let beside;
    let internal = match around {
        Some(a) => a.internal.as_ref(),
        None => {
            beside = internal_beside(&after.root);
            beside.as_ref()
        }
    };
    let based: HashSet<String> = after.used.iter().filter_map(|l| l.strip_prefix("space ")).map(str::to_string).collect();
    let ctx = Ctx { here: &here, held, tags, internal, bases: &based };
    let (parents, more) = parent_says(before, after, &own, &ctx);
    said.parents = parents;
    said.parents_more = more;
    if around.is_some_and(|a| a.no_fields) {
        return said;
    }
    let mut fields = written_fields(before, after, &own, held);
    if fields.is_empty() {
        return said;
    }
    if fields.len() > MAX_FIELDS {
        said.fields_more = fields.len() - MAX_FIELDS;
        fields.truncate(MAX_FIELDS);
    }
    said.looked = true;
    let names: Vec<&str> = fields.iter().map(|(_, f)| f.as_str()).collect();
    let words = Words::new(&names);
    said.words = words.field.iter().take(3).map(|i| plain(names[*i])).collect();
    let mut skip: HashSet<(String, String)> = fields.iter().map(|(e, f)| (here.clone(), format!("{}.{}", e, f))).collect();
    for p in &said.parents {
        if let (Some(s), Some(e)) = (p["space"].as_str(), p["entity"].as_str()) {
            skip.insert((s.to_string(), e.to_string()));
        }
    }
    // the texts the save's files held before: one it didn't change is not its own
    let mut was: HashSet<String> = HashSet::new();
    each_text(before, &mut |x| {
        if own.contains(x.file) {
            was.insert(plain(x.text));
        }
        true
    });
    let built = match around {
        Some(a) => a.bases.contains(&here),
        None => !crate::compose::built_on(&after.root).is_empty(),
    };
    let mut found = Found { words: &words, best: Vec::new(), buf: String::new(), key: String::new() };
    found.read(&Place { ont: after, id: &here, saved: true, hide: held, tags, scrub: None, base: built, own: Some((&own, &was)), skip: &skip }, &ctx);
    if let Some(a) = around {
        // the spaces this one builds on are read in it, as above
        let bases: HashSet<&str> = after.used.iter().filter_map(|l| l.strip_prefix("space ")).collect();
        said.spaces_more = a.more;
        said.unloaded = a.unloaded.iter().filter(|id| !bases.contains(id.as_str()) && quotable(id, &ctx)).cloned().collect();
        for (id, l) in &a.spaces {
            if found.done() {
                break;
            }
            if *id == here || bases.contains(id.as_str()) || !quotable(id, &ctx) {
                continue;
            }
            let set = l.private_set();
            let keeps = !set.is_empty();
            let hidden = keeps && !a.sees_private;
            let place = Place {
                ont: &l.ont,
                id,
                saved: false,
                hide: if hidden { Some(set) } else { None },
                tags: if keeps && a.sees_private { Some(set) } else { None },
                scrub: if hidden { Some(l.scrub()) } else { None },
                base: a.bases.contains(id),
                own: None,
                skip: &skip,
            };
            found.read(&place, &ctx);
        }
    }
    said.see_also = found
        .best
        .into_iter()
        .map(|h| {
            let mut j = json!({ "space": plain(&h.space), "item": h.item, "says": h.says });
            if let Some(p) = h.private {
                j["private"] = json!(p);
            }
            j
        })
        .collect();
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(w: &Words, text: &str, first: bool) -> Option<String> {
        w.quote(&plain(text), QUOTE_MAX, first, &mut String::new(), &mut String::new())
    }

    #[test]
    fn a_field_name_is_matched_as_whole_words_with_underscores_read_as_spaces() {
        let w = Words::new(&["region_code"]);
        assert_eq!(quote(&w, "Each table has a region code. Nothing else.", false).as_deref(), Some("Each table has a region code."));
        assert_eq!(quote(&w, "We keep region_code as sent.", false).as_deref(), Some("We keep region_code as sent."));
        assert!(quote(&w, "REGION-CODE is upper case here", false).is_some());
        assert_eq!(quote(&w, "A region, then a code.", false), None, "the words in order, side by side");
        let w = Words::new(&["region"]);
        assert_eq!(quote(&w, "The regional and national tables are kept apart.", false), None, "whole words only");
        assert_eq!(quote(&w, "Version 1.5 of the region list", false).as_deref(), Some("Version 1.5 of the region list"), "a number's point ends no sentence");
        assert!(w.index_of("Region") == Some(0) && w.index_of("region_code").is_none());
        // every sentence that names it, in order; none: a field of the same name gives its first
        assert_eq!(quote(&w, "Orders per day and region tag. Then more. Do not combine channels that share a region tag!", false).as_deref(), Some("Orders per day and region tag. Do not combine channels that share a region tag!"));
        assert_eq!(quote(&w, "Markets are never merged. Nothing else.", true).as_deref(), Some("Markets are never merged."));
        // two fields at once, each once
        let w = Words::new(&["channel", "region", "channel"]);
        assert_eq!(w.names.len(), 2, "one name once");
        assert_eq!(w.index_of("region"), Some(1));
    }

    #[test]
    fn many_names_sharing_a_first_word_stay_linear() {
        let names: Vec<String> = (0..20_000).map(|i| format!("the_{}", i)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let started = std::time::Instant::now();
        let w = Words::new(&refs);
        let text = "the ".repeat(20_000);
        let mut found = Vec::new();
        w.all_in(&text, &mut found);
        assert!(found.is_empty(), "\"the\" alone is no name here");
        assert_eq!(w.lens.get("the").map(Vec::len), Some(1), "one length to try, however many names start so");
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        // 32,000 names of one byte length, each its own first word: one lookup each, never a scan of the others
        let names: Vec<String> = (0..32_000).map(|i| format!("f{:05}", i)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let started = std::time::Instant::now();
        let w = Words::new(&refs);
        assert_eq!((w.names.len(), w.by_len[6].len()), (32_000, 32_000));
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn what_is_quoted_holds_no_character_that_shows_as_nothing() {
        let hidden: String = ['\u{E0049}', '\u{E0047}', '\u{2060}', '\u{FEFF}', '\u{202E}', '\u{200B}'].iter().collect();
        let text = format!("The region of the invoice.{} Then\nmore.", hidden);
        assert_eq!(plain(&text), "The region of the invoice. Then more.");
        let w = Words::new(&["region"]);
        assert_eq!(quote(&w, &text, false).as_deref(), Some("The region of the invoice."));
    }

    #[test]
    fn a_long_sentence_is_cut_around_the_name_and_a_long_description_keeps_its_last_rules() {
        let w = Words::new(&["region"]);
        let long = format!("Orders per day as each source table reports them {} where nothing is ever combined across a region tag.", "for every market and every week, ".repeat(10));
        let q = quote(&w, &long, false).unwrap();
        assert!(q.starts_with('…') && q.contains("region tag.") && q.chars().count() <= QUOTE_MAX, "{}", q);
        let many: String = (0..12).map(|i| format!("Sentence {} says the region is kept as sent.", i)).collect::<Vec<_>>().join(" ");
        let q = quote(&w, &many, false).unwrap();
        assert!(q.starts_with("… ") && q.ends_with("Sentence 11 says the region is kept as sent.") && q.chars().count() <= QUOTE_MAX + 2, "{}", q);
        // a parent's rules come last: its first sentence, then the last ones that fit, and where to read the rest
        let desc = format!("Orders per day as each table reports them. {} Do not combine distinct channels merely because they share a region tag.", "The tables overlap in ways a reader should know about before adding them up. ".repeat(6));
        let q = parent_quote(&desc, "DailyOrders", "acme-base");
        assert!(q.starts_with("Orders per day as each table reports them. … ") && q.contains("Do not combine distinct channels merely because they share a region tag. (cut: `describe` DailyOrders in acme-base reads all of it)"), "{}", q);
        assert_eq!(parent_quote("Short and whole.", "X", "s"), "Short and whole.");
        // multi-byte text near the limit is cut at a character
        let wide = "Ünïcødé régïøn ".repeat(40);
        let q = parent_quote(&wide, "X", "s");
        assert!(q.chars().count() < SAYS_MAX + 60, "{}", q);
        let q = quote(&Words::new(&["régïøn"]), &wide, false).unwrap();
        assert!(q.chars().count() <= QUOTE_MAX + 2, "{}", q);
    }

    #[test]
    fn only_decisions_in_force_are_quoted_newest_by_day() {
        let d = |id: Option<&str>, at: &str, statement: &str, status: Option<&str>, supersedes: Option<&str>| Decision { id: id.map(str::to_string), by: "Dana".into(), at: at.into(), statement: statement.into(), status: status.map(str::to_string), supersedes: supersedes.map(str::to_string), ..Default::default() };
        let list = vec![
            d(Some("D-1"), "2026-12-01", "One row a day", None, None),
            d(None, "2026-12-02", "Which region tag?", Some("open"), None),
            d(Some("D-3"), "2026-12-03", "One row a day and market", None, Some("D-1")),
            d(None, "2026-12-04", "", None, None),
        ];
        assert_eq!(in_force(&list), vec![2]);
        // a day names only the one decision with no id made that day, never the one doing the replacing (eng S5)
        let same_day = vec![d(None, "2026-12-01", "Rows are per day", None, None), d(None, "2026-12-01", "Rows are per day and market", None, Some("2026-12-01"))];
        assert_eq!(in_force(&same_day), vec![1]);
        // the newest by day, whatever the list's order
        let mut t = TypeDef { name: "DailyOrders".into(), description: "Orders per day.".into(), ..Default::default() };
        t.decided = vec![d(None, "2026-12-09", "Newest", None, None), d(None, "2026-12-01", "Oldest", None, None), d(None, "2026-12-05", "Middle", None, None), d(None, "2026-12-03", "Second", None, None)];
        assert_eq!(parent_words(&t, None, "acme-base"), "Orders per day. Decided: Second. Middle. Newest.");
    }
}
