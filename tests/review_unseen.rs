//! What a review says against what the files say. Three reviews in a row each found another change that a
//! review left out, so these two tests take nothing from the review's own code: they make random changes
//! to the YAML of a space that uses every key of the format, work out from the YAML alone which values go
//! and which come, and look for each one in what the server sends.
//!
//! `LOREFILE_ROUNDS` and `LOREFILE_SEED` run more of them, or others; `LOREFILE_BIN` tries another build.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// What the files say
// ---------------------------------------------------------------------------

type Files = BTreeMap<String, Yaml>;
/// A definition: its kind as the files write it, and its name.
type Def = (&'static str, String);

/// Each kind: its list, the key that names one, and its folder.
const KINDS: [(&str, &str, &str, &str); 9] = [
    ("entity", "entities", "entity", "types"),
    ("link", "relationships", "relationship", "relationships"),
    ("rule", "constraints", "id", "constraints"),
    ("action", "actions", "action", "actions"),
    ("source", "sources", "connection", "sources"),
    ("metric", "metrics", "metric", "metrics"),
    ("function", "functions", "function", "functions"),
    ("field_set", "field_sets", "field_set", "fields"),
    ("word", "terms", "term", "glossary"),
];

fn text(v: &Yaml) -> String {
    match v {
        Yaml::String(s) => s.trim().to_string(),
        Yaml::Null => String::new(),
        other => serde_yaml::to_string(other).unwrap().trim().to_string(),
    }
}

fn get(v: &Yaml, k: &str) -> String {
    v.get(k).map(text).unwrap_or_default()
}

/// The space's files as values. Grades, and people, whom neither a draft nor a bundle changes this way, aside.
fn read_files(dir: &Path) -> Files {
    fn walk(dir: &Path, at: &str, out: &mut Files) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let name = format!("{}{}", at, e.file_name().to_string_lossy());
            if e.path().is_dir() && !name.starts_with('.') {
                walk(&e.path(), &format!("{}/", name), out);
            } else if name.ends_with(".yaml") && name != "trust.yaml" && name != "people.yaml" {
                out.insert(name, serde_yaml::from_str(&fs::read_to_string(e.path()).unwrap()).unwrap());
            }
        }
    }
    let mut out = Files::new();
    walk(dir, "", &mut out);
    out
}

/// Where each definition of a file is: the kind, and its place in the kind's list (`None`: the file is it).
fn places(files: &Files) -> Vec<(&'static str, String, Option<usize>)> {
    let mut out = Vec::new();
    for (f, v) in files.iter().filter(|(f, _)| *f != "ontology.yaml") {
        for (kind, list, key, _) in KINDS {
            if kind != "rule" && kind != "word" && v.get(key).is_some() {
                out.push((kind, f.clone(), None));
            }
            for i in 0..v.get(list).and_then(|l| l.as_sequence()).map_or(0, |l| if v.get("entity").is_some() { 0 } else { l.len() }) {
                out.push((kind, f.clone(), Some(i)));
            }
        }
    }
    out
}

fn list_of(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).unwrap().1
}

fn key_of(kind: &str) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).unwrap().2
}

fn def_at<'a>(files: &'a Files, (kind, f, i): &(&'static str, String, Option<usize>)) -> &'a Yaml {
    match i {
        Some(i) => &files[f][list_of(kind)][*i],
        None => &files[f],
    }
}

fn def_mut<'a>(files: &'a mut Files, (kind, f, i): &(&'static str, String, Option<usize>)) -> &'a mut Yaml {
    let v = files.get_mut(f).unwrap();
    match i {
        Some(i) => &mut v[list_of(kind)][*i],
        None => v,
    }
}

/// Every definition, with the keys written under it: an entity's links and the areas are their own.
fn definitions(files: &Files) -> BTreeMap<Def, Yaml> {
    fn areas(v: &Yaml, over: &str, out: &mut BTreeMap<Def, Yaml>) {
        for a in v.as_sequence().into_iter().flatten() {
            let name = format!("{}{}", over, get(a, "name"));
            let mut own = a.clone();
            areas(&a["areas"], &format!("{} / ", name), out);
            own.as_mapping_mut().unwrap().remove("areas");
            out.insert(("area", name), own);
        }
    }
    let mut out = BTreeMap::new();
    for p in places(files) {
        let mut v = def_at(files, &p).clone();
        let name = get(&v, key_of(p.0));
        if p.0 == "entity" {
            if let Some(Yaml::Mapping(links)) = v.as_mapping_mut().unwrap().remove("relationships") {
                for (l, v) in links {
                    out.insert(("link", format!("{}.{}", name, text(&l))), v);
                }
            }
        }
        // a guardrail that says no severity warns
        if p.0 == "rule" && get(&v, "severity").is_empty() {
            v["severity"] = "warn".into();
        }
        let name = if p.0 == "link" { format!("{}.{}", get(&v, "from"), name) } else { name };
        assert!(out.insert((p.0, name.clone()), v).is_none(), "{} twice", name);
    }
    let mut own = files["ontology.yaml"].clone();
    if let Some(a) = own.as_mapping_mut().unwrap().remove("areas") {
        areas(&a, "", &mut out);
    }
    out.insert(("space", String::new()), own);
    out
}

/// Each value of a definition with the keys that lead to it. A list's order is no value: its items go by what
/// names one (`approvals › by`), or by nothing. Nothing is said by an empty list, an empty text or `private: false`, which is what leaving it out says.
fn values(v: &Yaml, at: &str, out: &mut BTreeMap<(String, String), usize>) {
    let one = |at: &str, v: String, out: &mut BTreeMap<(String, String), usize>| *out.entry((at.to_string(), v)).or_default() += 1;
    match v {
        Yaml::Mapping(m) => {
            for (k, v) in m {
                let k = text(k);
                // `name: string` is short for `name: { type: string }`
                match v {
                    // and a field that names no type is text
                    Yaml::Mapping(_) if at.ends_with("properties") && v.get("type").is_none() => {
                        let here = format!("{} › {}", at, k);
                        one(&format!("{} › type", here), "string".into(), out);
                        values(v, &here, out);
                    }
                    Yaml::String(s) if at.ends_with("properties") => one(&format!("{} › {} › type", at, k), s.clone(), out),
                    _ => values(v, &format!("{}{}{}", at, if at.is_empty() { "" } else { " › " }, k), out),
                }
            }
        }
        Yaml::Sequence(l) => {
            for i in l {
                let named = ["id", "rule", "connection", "when", "set", "term"].iter().map(|k| get(i, k)).find(|n| !n.is_empty()).map(|n| format!("{}[{}]", at, n)).filter(|_| i.is_mapping());
                values(i, named.as_deref().unwrap_or(at), out);
            }
        }
        Yaml::Null => {}
        Yaml::Bool(false) if ["private", "key", "required", "optional"].iter().any(|k| at.ends_with(k)) => {}
        v if text(v).is_empty() => {}
        v => one(at, text(v), out),
    }
}

/// `old` as a whole word in a text becomes `new`.
fn reword(s: &str, old: &str, new: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find(old) {
        let end = i + old.len();
        let whole = !word(rest[..i].chars().next_back().or_else(|| out.chars().next_back().filter(|_| i == 0))) && !word(rest[end..].chars().next());
        out.push_str(&rest[..i]);
        out.push_str(if whole { new } else { old });
        rest = &rest[end..];
    }
    out + rest
}

/// A name changed wherever it is a reference: in values that are names or expressions, never in a text.
fn renamed_in(v: &Yaml, at: &str, old: &str, new: &str) -> Yaml {
    const TEXTS: [&str; 11] = ["iri", "description", "statement", "reason", "rationale", "caveats", "side_effects", "term", "note", "owner", "by"];
    match v {
        Yaml::String(s) if !TEXTS.contains(&at) => Yaml::String(reword(s, old, new)),
        Yaml::Sequence(l) => Yaml::Sequence(l.iter().map(|i| renamed_in(i, at, old, new)).collect()),
        Yaml::Mapping(m) => Yaml::Mapping(m.iter().map(|(k, v)| (k.clone(), renamed_in(v, &text(k), old, new))).collect()),
        other => other.clone(),
    }
}

fn fill(v: &Yaml, param: &str, value: &str) -> Yaml {
    match v {
        Yaml::String(s) => Yaml::String(s.replace(param, value)),
        Yaml::Sequence(l) => Yaml::Sequence(l.iter().map(|i| fill(i, param, value)).collect()),
        Yaml::Mapping(m) => Yaml::Mapping(m.iter().map(|(k, v)| (k.clone(), fill(v, param, value))).collect()),
        other => other.clone(),
    }
}

/// One value that a change takes away or brings.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Moved {
    of: Def,
    /// The name it had.
    was: String,
    at: String,
    value: String,
    /// The same with the names it was written with.
    before_names: String,
    gone: bool,
}

/// What goes and what comes between two states of the files. `renames`: what the review says has another name
/// now. It may say so or not, and is held to it: what isn't said to be renamed is gone with all its values,
/// and the other one is new with all of its. A value under the old name and the same under the new one is no
/// change, nor is a reference that follows the name; the new name itself is.
fn moved(before: &Files, after: &Files, renames: &[(Def, String)]) -> Vec<Moved> {
    let (b, a) = (definitions(before), definitions(after));
    // `{{region}}` is read as the value the space gives it: a param that changes is a change of its own
    let filled = |v: &Yaml, files: &Files| -> Yaml {
        files["ontology.yaml"]["params"].as_mapping().into_iter().flatten().fold(v.clone(), |v, (k, p)| {
            let value = if p.is_mapping() { ["value", "default"].iter().map(|x| get(p, x)).find(|x| !x.is_empty()) } else { Some(text(p)) };
            let Some(value) = value else { return v };
            fill(&v, &format!("{{{{{}}}}}", text(k)), &value)
        })
    };
    let b: BTreeMap<Def, Yaml> = b.iter().map(|(d, v)| (d.clone(), filled(v, before))).collect();
    let a: BTreeMap<Def, Yaml> = a.iter().map(|(d, v)| (d.clone(), filled(v, after))).collect();
    let follow = |v: &Yaml| renames.iter().fold(v.clone(), |v, ((_, old), new)| renamed_in(&v, "", old, new));
    let new_name = |d: &Def| -> Def {
        let mut name = d.1.clone();
        for ((k, old), new) in renames {
            let within = match (d.0, *k) {
                ("area", "area") => name.starts_with(&format!("{} / ", old)),
                ("link", "entity") => name.starts_with(&format!("{}.", old)),
                _ => false,
            };
            if within || (*k == d.0 && name == *old) {
                name = format!("{}{}", new, &name[old.len()..]);
            }
        }
        (d.0, name)
    };
    let mut was: BTreeMap<Def, (String, Yaml)> = BTreeMap::new();
    for (d, v) in &b {
        was.insert(new_name(d), (d.1.clone(), follow(v)));
    }
    let mut out = Vec::new();
    let all: BTreeSet<&Def> = was.keys().chain(a.keys()).collect();
    for d in all {
        let (mut x, mut y) = (BTreeMap::new(), BTreeMap::new());
        if let Some((old, v)) = was.get(d) {
            // one that is gone is shown as it was
            values(if a.contains_key(d) { v } else { &b[&(d.0, old.clone())] }, "", &mut x);
        }
        if let Some(v) = a.get(d) {
            values(v, "", &mut y);
        }
        let name = was.get(d).map(|w| w.0.clone()).unwrap_or_else(|| d.1.clone());
        // a reference may follow a name or not: what still says the old one is no change
        if a.contains_key(d) {
            let (mut as_was, then) = (BTreeMap::new(), was.get(d).map(|(old, _)| &b[&(d.0, old.clone())]));
            then.iter().for_each(|v| values(v, "", &mut as_was));
            let apart = |x: &BTreeMap<(String, String), usize>| y.iter().filter(|(k, n)| x.get(k) != Some(n)).count();
            if then.is_some() && apart(&as_was) < apart(&x) {
                x = as_was;
            }
        }
        let back = |v: &str| renames.iter().fold(v.to_string(), |v, ((_, old), new)| reword(&v, new, old));
        let mut say = |at: &str, value: &str, gone: bool| out.push(Moved { of: d.clone(), was: name.clone(), at: at.into(), value: value.into(), before_names: if gone { back(value) } else { value.into() }, gone });
        for ((at, v), n) in &x {
            if y.get(&(at.clone(), v.clone())).copied().unwrap_or(0) < *n {
                say(at, v, true);
            }
        }
        for ((at, v), n) in &y {
            if x.get(&(at.clone(), v.clone())).copied().unwrap_or(0) < *n {
                say(at, v, false);
            }
        }
        // a link of a renamed entity, and an area in a renamed one, keep their own name: the other card says the new one
        let own = |n: &str| match d.0 {
            "link" => n.split_once('.').unwrap().1.to_string(),
            "area" => n.rsplit(" / ").next().unwrap().to_string(),
            _ => n.to_string(),
        };
        if own(&name) != own(&d.1) {
            let (name, new) = (own(&name), own(&d.1));
            say("its name", &name, true);
            say("its name", &new, false);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// What the review says
// ---------------------------------------------------------------------------

/// A text as it is compared: the screen writes `plan_shift` as "Plan shift".
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut low = false;
    for c in s.chars() {
        if c.is_uppercase() && low {
            out.push(' ');
        }
        low = c.is_lowercase() || c.is_ascii_digit();
        match c {
            '_' | '"' | '\'' | '`' | '\n' => out.push(' '),
            c => out.extend(c.to_lowercase()),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The texts a card shows on one side of the change, each with the key it is about. What else uses it, and how
/// the card is sorted, says nothing of the definition.
fn shown(v: &Json, at: &str, gone: bool, out: &mut Vec<(String, String)>) {
    match v {
        Json::Object(o) => {
            let here = o.get("at").and_then(|a| a.as_str()).map(|a| format!("{}.{}", at, a));
            let field = o.get("name").and_then(|n| n.as_str()).filter(|_| at.ends_with("fields")).map(|n| format!("{}.{}", at, n));
            let here = here.or(field).unwrap_or_else(|| at.to_string());
            let op = o.get("op").and_then(|x| x.as_str()).unwrap_or("change");
            if (op == "add" && gone) || (op == "remove" && !gone) {
                return;
            }
            for (k, v) in o {
                let skip = matches!(k.as_str(), "uses" | "depends" | "updated" | "of" | "area" | "kinds" | "structural" | "preview" | "file" | "op" | "at" | "kind");
                if skip || k == (if gone { "after" } else { "before" }) {
                    continue;
                }
                shown(v, &format!("{}.{}", here, k), gone, out);
            }
        }
        Json::Array(l) => l.iter().for_each(|v| shown(v, at, gone, out)),
        Json::Null | Json::Bool(false) => {}
        Json::String(s) if s.is_empty() => {}
        Json::String(s) => out.push((at.to_string(), s.clone())),
        other => out.push((at.to_string(), other.to_string())),
    }
}

/// Whether a card is about this definition.
fn about(c: &Json, m: &Moved) -> bool {
    let s = |k: &str| c[k].as_str().unwrap_or("");
    let names = [m.of.1.as_str(), m.was.as_str()];
    let named = names.contains(&s("name")) || (c["op"] == "rename" && names.contains(&s("from")));
    match (s("kind"), m.of.0) {
        ("space", k) => k == "space",
        ("private", _) => named,
        // an area inside another is on the outer one's card
        ("area", "area") => named || names.iter().any(|n| n.starts_with(&format!("{} / ", s("name")))),
        (k, o) if k == o => named,
        // which area an entity is in is said with the entity or with the area
        ("area", "entity") => m.at == "area",
        ("entity", "area") => m.at == "entities" && s("name") == m.value,
        _ => false,
    }
}

/// Whether the cards about a definition say this value. A word must stand there as it is; `true` and a number of
/// one or two digits stand anywhere, so those must stand under their own key.
fn says(cards: &[Json], m: &Moved) -> bool {
    let mut all = Vec::new();
    cards.iter().filter(|c| about(c, m)).for_each(|c| shown(c, "", m.gone, &mut all));
    let keys: Vec<String> = m.at.split(" › ").map(|k| plain(k.split('[').next().unwrap())).collect();
    let last = keys.last().cloned().unwrap_or_default();
    let v = plain(&m.value);
    let word = match (last.as_str(), m.value.as_str()) {
        ("type", "string") => "text".to_string(),
        ("type", "integer") => "whole number".into(),
        ("type", "boolean") => "yes / no".into(),
        ("type", "datetime") => "date and time".into(),
        ("type", "enum") => "one of".into(),
        ("type", "number") => "number".into(),
        ("severity", "block") => "stops the action".into(),
        ("severity", "warn") => "warns".into(),
        ("severity", "info") => "notes".into(),
        // a plain rule is written out: "hours must be at most 12"
        ("rule", _) => [("<=", "must be at most"), (">=", "must be at least"), ("==", "must be"), ("!=", "must not be"), ("<", "must be less than"), (">", "must be more than")].iter().fold(v.clone(), |v, (op, words)| v.replace(&format!(" {} ", op), &format!(" {} ", words))),
        _ => v.clone(),
    };
    all.iter().any(|(at, s)| {
        let (at, s) = (plain(&at.replace('.', " ")), plain(s));
        let under = at.split(' ').collect::<Vec<_>>().windows(last.split(' ').count()).any(|w| w.join(" ") == last);
        if m.value == "true" && last == "rule" {
            (under || at.ends_with("as written")) && s == "true"
        } else if m.value == "true" {
            // `Person?` is how an input that may be left out is written
            (last == "optional" && at.contains(&keys[keys.len() - 2]) && s.contains('?')) || under || s.split(|c: char| !c.is_alphanumeric()).any(|w| w == last)
        } else if v.len() <= 2 {
            s.split(|c: char| !c.is_alphanumeric()).any(|w| w == v) && (under || s.contains(&last))
        } else {
            s.contains(&v) || s.contains(&plain(&m.before_names)) || s.contains(&word) || (last == "kind" && s.replace(' ', "").contains(&v)) || (word == "number" && s.contains("money"))
        }
    })
}

/// Every value the change takes away or brings that the cards don't say.
fn unseen(cards: &[Json], before: &Files, after: &Files) -> Vec<Moved> {
    let kinds = KINDS.iter().map(|k| k.0).chain(["area"]);
    let renames: Vec<(Def, String)> = kinds.flat_map(|k| cards.iter().filter(move |c| c["kind"] == k && c["op"] == "rename").map(move |c| ((k, c["from"].as_str().unwrap().to_string()), c["name"].as_str().unwrap().to_string()))).collect();
    moved(before, after, &renames).into_iter().filter(|m| !says(cards, m)).collect()
}

// ---------------------------------------------------------------------------
// Random changes
// ---------------------------------------------------------------------------

struct Dice(u64);

impl Dice {
    fn n(&mut self, m: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % m.max(1)
    }

    fn one<'a, T>(&mut self, l: &'a [T]) -> Option<&'a T> {
        if l.is_empty() { None } else { l.get(self.n(l.len())) }
    }
}

/// The values a key may hold where only a few are read.
fn words_for(key: &str) -> &'static [&'static str] {
    match key {
        "severity" => &["block", "warn", "info"],
        "cardinality" => &["one-to-one", "one-to-many", "many-to-one", "many-to-many"],
        "sensitivity" => &["restricted", "personal", "internal", "public", "confidential"],
        "basis" => &["transactional", "attributed", "modelled", "planned", "calculated"],
        "type" => &["string", "integer", "number", "boolean", "date", "datetime"],
        "auth" => &["none", "api_key", "oauth", "session_only"],
        "authority" => &["system_of_record", "copy"],
        "status" => &["live", "planned", "open", "decided", "conflict"],
        "time_zone" | "zone" => &["Pacific/Kiritimati", "UTC", "Asia/Tokyo"],
        "method" => &["GET", "POST", "PUT"],
        "op" => &["add", "subtract", "multiply", "divide"],
        "color" => &["red", "teal", "blue", "green"],
        _ => &[],
    }
}

/// Another value for this key.
fn another(d: &mut Dice, key: &str, v: &Yaml) -> Yaml {
    let n = 100 + d.n(900);
    let words: Vec<&&str> = words_for(key).iter().filter(|w| **w != text(v)).collect();
    if let Some(w) = d.one(&words) {
        return Yaml::from(**w);
    }
    match v {
        Yaml::Bool(b) => Yaml::Bool(!b),
        Yaml::Number(_) => Yaml::from(n as i64),
        Yaml::String(s) => match key {
            "at" | "since" => Yaml::from(format!("2026-{:02}-{:02}", 1 + d.n(12), 1 + d.n(28))),
            // the same rule with another number in it, or one more condition
            "rule" | "when" => match s.find(|c: char| c.is_ascii_digit()) {
                Some(i) if d.n(2) == 0 => Yaml::from(format!("{}{}{}", &s[..i], n, s[i..].trim_start_matches(|c: char| c.is_ascii_digit()))),
                _ => Yaml::from(format!("{} || {} > {}", s, n, n + 1)),
            },
            "description" | "statement" | "reason" | "rationale" | "caveats" | "side_effects" => match s.rsplit_once(' ') {
                // a long text changes at its end, too
                Some((a, _)) if d.n(2) == 0 => Yaml::from(format!("{} thing{}.", a, n)),
                _ => Yaml::from(format!("Another thing{}.", n)),
            },
            _ => Yaml::from(format!("other{}", n)),
        },
        other => other.clone(),
    }
}

/// The paths to everything inside a value: (the keys, whether it is a value itself).
fn paths(v: &Yaml, at: &[Yaml], out: &mut Vec<(Vec<Yaml>, bool)>) {
    let deeper: Vec<(Yaml, &Yaml)> = match v {
        Yaml::Mapping(m) => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Yaml::Sequence(l) => l.iter().enumerate().map(|(i, v)| (Yaml::from(i), v)).collect(),
        _ => vec![],
    };
    for (k, v) in deeper {
        let here = [at, &[k]].concat();
        out.push((here.clone(), !v.is_mapping() && !v.is_sequence()));
        paths(v, &here, out);
    }
}

fn inner<'a>(v: &'a mut Yaml, at: &[Yaml]) -> &'a mut Yaml {
    at.iter().fold(v, |v, k| match (v, k) {
        (Yaml::Sequence(l), Yaml::Number(i)) => &mut l[i.as_u64().unwrap() as usize],
        (v, k) => v.as_mapping_mut().unwrap().get_mut(k).unwrap(),
    })
}

fn take(v: &mut Yaml, at: &[Yaml]) {
    let (last, over) = at.split_last().unwrap();
    match (inner(v, over), last) {
        (Yaml::Sequence(l), Yaml::Number(i)) => {
            l.remove(i.as_u64().unwrap() as usize);
        }
        (v, k) => {
            v.as_mapping_mut().unwrap().shift_remove(k);
        }
    }
}

/// A change somebody might send: the files after it, what has another name so far (nothing is renamed twice),
/// and what was done.
struct Change {
    files: Files,
    renames: Vec<(Def, String)>,
    did: Vec<String>,
}

/// One random step. `false`: there was nothing to do it to.
fn step(d: &mut Dice, c: &mut Change) -> bool {
    let all = places(&c.files);
    let p = d.one(&all).unwrap().clone();
    let (kind, key) = (p.0, key_of(p.0));
    let name = get(def_at(&c.files, &p), key);
    // the space's own copy of a pack's guardrail: without it the pack's is there
    if name == "GS-001" {
        return false;
    }
    let what = d.n(13);
    let did = match what {
        // a value, or a key with all it holds, of a definition or of the space itself
        0..=5 => {
            let manifest = d.n(8) == 0;
            let v = if manifest { c.files.get_mut("ontology.yaml").unwrap() } else { def_mut(&mut c.files, &p) };
            let mut at = Vec::new();
            paths(v, &[], &mut at);
            at.retain(|(a, _)| !(a.len() == 1 && (a[0] == key || (manifest && ["name", "format", "uses", "overrides", "checked_with"].iter().any(|k| a[0] == *k)))) && !a.iter().any(|k| manifest && (*k == "uses" || *k == "overrides")));
            let Some((path, leaf)) = d.one(&at).cloned() else { return false };
            let said: Vec<String> = path.iter().map(text).collect();
            let named = path.iter().rev().find_map(|k| k.as_str()).unwrap_or("").to_string();
            let of = if manifest { "the space".to_string() } else { format!("{} {}", kind, name) };
            if what < 4 && leaf {
                let old = inner(v, &path).clone();
                let new = another(d, &named, &old);
                let say = format!("{}: {} {} -> {}", of, said.join("."), text(&old), text(&new));
                // an area goes by its name, and entities say it
                if manifest && path[0] == "areas" && named == "name" {
                    let (old, new) = (text(&old), text(&new));
                    let over: Vec<String> = (1..path.len() / 2).map(|i| get(inner(v, &path[..i * 2]), "name")).map(|n| format!("{} / ", n)).collect();
                    *inner(v, &path) = Yaml::from(new.clone());
                    let (old, new) = (format!("{}{}", over.concat(), old), format!("{}{}", over.concat(), new));
                    for p in places(&c.files) {
                        let v = def_mut(&mut c.files, &p);
                        for k in ["area", "in"].iter().filter(|_| p.0 == "entity" || p.0 == "word") {
                            let now = get(v, k);
                            if now == old || now.starts_with(&format!("{} / ", old)) {
                                v[*k] = Yaml::from(format!("{}{}", new, &now[old.len()..]));
                            }
                        }
                    }
                    c.renames.push((("area", old), new));
                    c.did.push(say);
                    return true;
                }
                *inner(v, &path) = new;
                say
            } else {
                take(v, &path);
                format!("{}: {} taken out", of, said.join("."))
            }
        }
        // a key another one of its kind has, or a field another entity has
        6 | 7 => {
            let others: Vec<_> = all.iter().filter(|o| o.0 == kind && **o != p).cloned().collect();
            let Some(o) = d.one(&others) else { return false };
            let from = def_at(&c.files, o).clone();
            let inside = ["properties", "source", "inputs", "extra"].into_iter().filter(|_| d.n(2) == 0).find(|k| from.get(*k).is_some_and(|v| v.is_mapping()) && def_at(&c.files, &p).get(*k).is_some_and(|v| v.is_mapping()));
            let (from, to) = match inside {
                Some(k) => (from[k].clone(), &mut def_mut(&mut c.files, &p)[k]),
                None => (from, def_mut(&mut c.files, &p)),
            };
            let more: Vec<(Yaml, Yaml)> = from.as_mapping().unwrap().iter().filter(|(k, _)| to.get(*k).is_none()).map(|(k, v)| (k.clone(), v.clone())).collect();
            let Some((k, v)) = d.one(&more).cloned() else { return false };
            let say = format!("{} {}: {}{} = {}", kind, name, inside.map(|i| format!("{}.", i)).unwrap_or_default(), text(&k), text(&v));
            to.as_mapping_mut().unwrap().insert(k, v);
            say
        }
        // another name, and every reference with it
        8 | 9 => {
            let n = 100 + d.n(900);
            let words: Vec<String> = places(&c.files).iter().filter(|q| q.0 == "word").map(|q| def_at(&c.files, q).clone()).filter(|w| get(w, "means") == name).map(|w| get(&w, "term")).filter(|t| !t.contains(' ')).collect();
            let how = d.n(4);
            let new = match (kind, how) {
                ("word", _) => return false,
                ("entity", 0) => name.to_lowercase(),
                ("entity", 1) if !words.is_empty() => words[0].clone(),
                ("entity", _) => format!("Renamed{}", n),
                ("rule", _) => format!("ZZ-{}", n),
                _ => format!("renamed_{}", n),
            };
            if new == name || c.renames.iter().any(|((_, old), to)| [old, to].contains(&&name) || [old, to].contains(&&new)) {
                return false;
            }
            for v in c.files.values_mut() {
                *v = renamed_in(v, "", &name, &new);
            }
            if kind == "entity" && how == 3 {
                let Some(w) = c.files.get_mut("glossary.yaml").and_then(|g| g["terms"].as_sequence_mut()) else { return false };
                w.push(serde_yaml::from_str(&format!("{{ term: {}, means: {} }}", name, new)).unwrap());
            }
            let from = if kind == "link" { get(def_at(&c.files, &p), "from") + "." } else { String::new() };
            c.renames.push(((kind, format!("{}{}", from, name)), format!("{}{}", from, new)));
            format!("{} {} is called {}{}", kind, name, new, if how == 3 && kind == "entity" { ", its old name a word" } else { "" })
        }
        // to another file
        10 => {
            let v = def_at(&c.files, &p).clone();
            out_of(&mut c.files, &p);
            into(&mut c.files, kind, v, d.n(3));
            format!("{} {} moved out of {}", kind, name, p.1)
        }
        // gone
        11 => {
            out_of(&mut c.files, &p);
            format!("{} {} taken out", kind, name)
        }
        // in two: some of its fields go to a new one, with all the rest it said
        _ => {
            let entities: Vec<_> = all.iter().filter(|p| p.0 == "entity").cloned().collect();
            let p = d.one(&entities).unwrap().clone();
            let v = def_mut(&mut c.files, &p);
            let name = get(v, "entity");
            let mut other = v.clone();
            let fields: Vec<Yaml> = v["properties"].as_mapping().map(|m| m.keys().cloned().collect()).unwrap_or_default();
            let other_name = format!("Part{}", 100 + d.n(900));
            let o = other.as_mapping_mut().unwrap();
            o.insert("entity".into(), other_name.clone().into());
            o.shift_remove("relationships");
            let mut some = 0;
            for f in &fields {
                if text(&v["properties"][f]["key"]) != "true" && d.n(2) == 0 {
                    v["properties"].as_mapping_mut().unwrap().shift_remove(f);
                    some += 1;
                }
            }
            if some == 0 {
                return false;
            }
            into(&mut c.files, "entity", other, d.n(3));
            format!("entity {} split: {} of its fields are on {} only", name, some, other_name)
        }
    };
    c.did.push(did);
    true
}

/// A definition out of its file. The file stays, with an empty list: a bundle takes no file away.
fn out_of(files: &mut Files, (kind, f, i): &(&'static str, String, Option<usize>)) {
    let v = files.get_mut(f).unwrap();
    match i {
        Some(i) => {
            v[list_of(kind)].as_sequence_mut().unwrap().remove(*i);
        }
        None => {
            let mut m = Mapping::new();
            m.insert(list_of(kind).into(), Yaml::Sequence(vec![]));
            *v = Yaml::Mapping(m);
        }
    }
}

/// Into a new file of its own, a new file with a list, or a list that is there.
fn into(files: &mut Files, kind: &str, v: Yaml, how: usize) {
    let (_, list, _, folder) = *KINDS.iter().find(|k| k.0 == kind).unwrap();
    let there = files.iter().find(|(f, x)| *f != "ontology.yaml" && x.get(list).is_some_and(|l| l.is_sequence())).map(|(f, _)| f.clone());
    let fresh = (0..).map(|n| format!("{}/another{}.yaml", folder, n)).find(|f| !files.contains_key(f)).unwrap();
    match (how, there) {
        (0, _) if kind != "rule" && kind != "word" => {
            files.insert(fresh, v);
        }
        (1, Some(f)) => files.get_mut(&f).unwrap()[list].as_sequence_mut().unwrap().push(v),
        _ => {
            let mut m = Mapping::new();
            m.insert(list.into(), Yaml::Sequence(vec![v]));
            files.insert(fresh, Yaml::Mapping(m));
        }
    }
}

fn change(d: &mut Dice, base: &Files) -> Change {
    let mut c = Change { files: base.clone(), renames: vec![], did: vec![] };
    let want = [1, 1, 1, 2, 3, 5][d.n(6)];
    for _ in 0..40 {
        if c.did.len() >= want {
            break;
        }
        step(d, &mut c);
    }
    c
}

// ---------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------

const LOGIN: &str = "unseen-test-login-0123456789-abcdefghijk";

struct Server {
    child: Child,
    port: u16,
    root: PathBuf,
    cookie: String,
    agent: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(e.file_name())) } else { fs::copy(e.path(), dst.join(e.file_name())).map(|_| ()).unwrap() }
    }
}

fn git(dir: &Path, index: &Path, args: &[&str], stdin: &str) -> String {
    let mut c = Command::new("git");
    c.current_dir(dir).args(["-c", "user.name=Sam via page", "-c", "user.email=sam@lorefile.invalid"]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_INDEX_FILE", index);
    let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl Server {
    /// `spaces` copies of the fixture that uses every key, the space it is built on, and one that may read and
    /// suggest private definitions.
    fn start(tag: &str, spaces: usize, adapt: &dyn Fn(&Path)) -> Server {
        let root = std::env::temp_dir().join(format!("lorefile-unseen-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        copy_dir(&fixtures.join("format5-base"), &root.join("format5-base"));
        for i in 0..spaces {
            let to = root.join(format!("s{}", i));
            copy_dir(&fixtures.join("format5-everything"), &to);
            adapt(&to);
        }
        let bin = &std::env::var("LOREFILE_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_lorefile").to_string());
        let made = Command::new(bin).args(["--dir", root.to_str().unwrap(), "token", "add", "claude", "--level", "propose", "--private"]).output().unwrap();
        let said = String::from_utf8_lossy(&made.stdout).to_string() + &String::from_utf8_lossy(&made.stderr);
        let agent = said.split_whitespace().find(|w| w.starts_with("lft_")).unwrap_or_else(|| panic!("{}", said)).to_string();
        loop {
            let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
            let log = root.join("server.log");
            let child = Command::new(bin).args(["serve", "--dir", root.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--allow-edit", "--token", LOGIN]).env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_AGENT_TOKEN").env_remove("LOREFILE_PUBLIC_URL").stdout(Stdio::null()).stderr(fs::File::create(&log).unwrap()).spawn().unwrap();
            let mut s = Server { child, port, root: root.clone(), cookie: String::new(), agent: agent.clone() };
            let until = Instant::now() + Duration::from_secs(60);
            loop {
                let said = fs::read_to_string(&log).unwrap_or_default();
                let ended = s.child.try_wait().unwrap().is_some();
                if !ended && said.lines().any(|l| l.starts_with("Edit ")) {
                    let (_, head, _) = s.raw("GET", &format!("/?token={}", LOGIN), &[], "");
                    s.cookie = head.lines().find_map(|l| l.strip_prefix("Set-Cookie: ").or(l.strip_prefix("set-cookie: "))).unwrap().split(';').next().unwrap().to_string();
                    return s;
                }
                assert!(Instant::now() < until && (!ended || said.contains("cannot bind")), "the server did not start: {}", said);
                if ended {
                    // another test took the port: this one's folder stays
                    s.root = PathBuf::from("/nonexistent/lorefile-unseen");
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn raw(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let mut req = format!("{} {} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n", method, path, self.port, body.len());
        headers.iter().for_each(|(k, v)| req.push_str(&format!("{}: {}\r\n", k, v)));
        s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = s.read_to_end(&mut bytes);
        let all = String::from_utf8_lossy(&bytes).into_owned();
        let (head, body) = all.split_once("\r\n\r\n").unwrap_or((&all, ""));
        (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head.to_string(), body.to_string())
    }

    /// The page, as `who`.
    fn page(&self, who: &str, space: &str, path: &str, body: Option<Json>) -> (u16, Json) {
        let path = format!("/s/{}{}", space, path);
        let h = [("Cookie", self.cookie.as_str()), ("X-Lorefile-Me", who), ("X-Lorefile", "page"), ("Content-Type", "application/json")];
        let (s, _, b) = self.raw(if body.is_some() { "POST" } else { "GET" }, &path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn mcp(&self, tool: &str, args: Json) -> String {
        let auth = format!("Bearer {}", self.agent);
        let (_, _, b) = self.raw("POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
        let j: Json = serde_json::from_str(&b).unwrap_or_default();
        j["result"]["content"][0]["text"].as_str().unwrap_or(&b).to_string()
    }

    /// The files of a proposal, as Accept writes them: an agent's text may have been put right on the way in.
    fn held(&self, space: &str, id: &str, base: &Files) -> Files {
        let (_, r) = self.page("Priya", space, &format!("/api/proposals/{}/files", id), None);
        let mut out = base.clone();
        for f in r["files"].as_array().unwrap_or_else(|| panic!("{}", r)).iter().map(|f| f["file"].as_str().unwrap()) {
            let (_, one) = self.page("Priya", space, &format!("/api/proposals/{}/files?file={}", id, f), None);
            out.insert(f.to_string(), serde_yaml::from_str(one["after"].as_str().unwrap()).unwrap());
        }
        out.remove("trust.yaml");
        out
    }

    /// The review and every card of it, as the page reads them: a large one page by page.
    fn cards(&self, space: &str, id: &str, group: &str) -> (Json, Vec<Json>) {
        let (s, r) = self.page("Priya", space, &format!("/api/proposals/{}/review", id), None);
        assert_eq!(s, 200, "{}", r);
        if r["large"] != true {
            return (r.clone(), r["changes"].as_array().cloned().unwrap_or_default());
        }
        let (mut out, mut offset) = (Vec::new(), 0);
        loop {
            let group: String = group.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{:02X}", b) }).collect();
            let (_, p) = self.page("Priya", space, &format!("/api/proposals/{}/changes?group={}&offset={}", id, group, offset), None);
            out.extend(p["groups"].as_array().unwrap_or_else(|| panic!("{}", p)).iter().flat_map(|g| g["changes"].as_array().cloned().unwrap_or_default()));
            match p["next"].as_u64() {
                Some(n) => offset = n,
                None => return (r, out),
            }
        }
    }
}

fn yaml(v: &Yaml) -> String {
    serde_yaml::to_string(v).unwrap()
}

/// The files a change writes.
fn written(base: &Files, c: &Change) -> Vec<(String, String)> {
    c.files.iter().filter(|(f, v)| base.get(*f) != Some(v)).map(|(f, v)| (f.clone(), yaml(v))).collect()
}

fn bundle(files: &[(String, String)]) -> Json {
    json!(files.iter().map(|(f, t)| json!({ "path": f, "content": t })).collect::<Vec<_>>())
}

fn rounds(n: usize) -> usize {
    std::env::var("LOREFILE_ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(n)
}

fn dice() -> Dice {
    Dice(std::env::var("LOREFILE_SEED").ok().and_then(|r| r.parse().ok()).unwrap_or(0x2545_F491_4F6C_DD1D))
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Nothing unseen. Each value that a change takes away or brings stands in what the review sends for the
/// definition it is about: as an ordinary suggestion, as a person's draft, and as a bundle.
#[test]
fn every_value_that_goes_or_comes_stands_in_the_review() {
    if !has_git() {
        return;
    }
    let srv = Server::start("whole", 1, &|_| {});
    let dir = srv.root.join("s0");
    let base = read_files(&dir);
    // the first save starts the space's history, which a draft needs
    let (s, r) = srv.page("Sam", "s0", "/api/patch", Some(json!({ "op": "add_term", "term": "first", "means": "Client" })));
    assert_eq!(s, 200, "{}", r);
    srv.page("Sam", "s0", "/api/draft/discard", Some(json!({})));
    let top = PathBuf::from(git(&dir, Path::new(""), &["rev-parse", "--show-toplevel"], ""));
    let inside = dir.canonicalize().unwrap().strip_prefix(top.canonicalize().unwrap()).unwrap().to_string_lossy().to_string();
    let prefix = if inside.is_empty() { String::new() } else { format!("{}/", inside) };
    let mut d = dice();
    let (mut sent, mut refused) = (BTreeMap::<&str, usize>::new(), 0);
    let mut bad: Vec<String> = Vec::new();
    let want = rounds(90);
    for _ in 0..want * 12 {
        if sent.values().sum::<usize>() >= want {
            break;
        }
        let c = change(&mut d, &base);
        let files = written(&base, &c);
        if files.is_empty() {
            continue;
        }
        let how = ["suggestion", "draft", "bundle"][if files.len() == 1 { d.n(3) } else { 1 + d.n(2) }];
        let queued = |t: String| serde_json::from_str::<Json>(&t).ok().and_then(|j| j["queued"].as_str().map(str::to_string));
        let id = match how {
            "suggestion" => queued(srv.mcp("propose_change", json!({ "space": "s0", "file": files[0].0, "content": files[0].1, "reason": "tidy", "include_private": true }))),
            "bundle" => queued(srv.mcp("propose_bundle", json!({ "space": "s0", "files": bundle(&files), "reason": "tidy", "include_private": true }))),
            _ => {
                // the draft's branch as several saves would leave it
                let index = srv.root.join("draft.index");
                git(&top, &index, &["read-tree", "HEAD"], "");
                for (f, t) in &files {
                    let blob = git(&top, &index, &["hash-object", "-w", "--stdin"], t);
                    git(&top, &index, &["update-index", "--add", "--cacheinfo", &format!("100644,{},{}{}", blob, prefix, f)], "");
                }
                let tree = git(&top, &index, &["write-tree"], "");
                let commit = git(&top, &index, &["commit-tree", &tree, "-p", "HEAD", "-m", "Edited the space"], "");
                let name = if prefix.is_empty() || top == dir { "refs/heads/drafts/sam".to_string() } else { format!("refs/heads/drafts/{}/sam", inside) };
                git(&top, &index, &["update-ref", &name, &commit], "");
                let (s, r) = srv.page("Sam", "s0", "/api/draft/ask", Some(json!({})));
                if s != 200 {
                    srv.page("Sam", "s0", "/api/draft/discard", Some(json!({})));
                }
                r["id"].as_str().map(str::to_string).filter(|_| s == 200)
            }
        };
        let Some(id) = id else {
            refused += 1;
            continue;
        };
        let (r, cards) = srv.cards("s0", &id, "all");
        let after = if how == "draft" { c.files.clone() } else { srv.held("s0", &id, &base) };
        // one that leaves errors is never accepted, and what can't be read can't be listed
        let broken = r["errors"].as_array().is_some_and(|e| !e.is_empty());
        for m in unseen(&cards, &base, &after).into_iter().filter(|_| !broken) {
            bad.push(format!("{}: {:?}\n  {}\n  cards about it: {}", how, m, c.did.join("\n  "), json!(cards.iter().filter(|c| about(c, &m)).collect::<Vec<_>>())));
        }
        if !broken {
            *sent.entry(how).or_default() += 1;
        }
        if how == "draft" {
            srv.page("Sam", "s0", "/api/draft/discard", Some(json!({})));
        } else {
            srv.page("Priya", "s0", "/api/proposals/dismiss", Some(json!({ "id": id, "why": "no" })));
        }
    }
    println!("{:?} sent, {} refused by the save gate", sent, refused);
    assert!(sent.len() == 3 && sent.values().sum::<usize>() >= want, "{:?}", sent);
    assert!(bad.is_empty(), "{} values unseen:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// The grades of a space: (the kind of thing, its name) to its grade, who gave it and when. A private thing's
/// is kept in `private/`. The fingerprint of what was graded aside: it follows what the thing reads.
fn grades(dir: &Path) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    let read = |f: &str| -> Yaml { serde_yaml::from_str(&fs::read_to_string(dir.join(f)).unwrap_or_default()).unwrap_or_default() };
    let all: Vec<(Yaml, Yaml)> = ["trust.yaml", "private/trust.yaml"].iter().flat_map(|f| read(f)["trust"].as_mapping().cloned().unwrap_or_default()).collect();
    for (section, list) in &all {
        let kind = match text(section).as_str() {
            "bindings" | "entities" => "entity",
            "terms" => "word",
            "guardrails" => "rule",
            "links" => "link",
            "metrics" => "metric",
            "actions" => "action",
            "functions" => "function",
            "sources" => "source",
            // two definitions a person said are not one: no grade
            _ => continue,
        };
        for (name, g) in list.as_mapping().into_iter().flatten() {
            let mut g = g.clone();
            g.as_mapping_mut().unwrap().remove("of");
            let g = &g;
            *out.entry((kind.to_string(), text(name))).or_insert_with(String::new) += &format!("{}: {}; ", text(section), text(g));
        }
    }
    out
}

/// Nothing unseen in a part. Accept beside one group of a bundle changes main by what that group's cards say,
/// grades included, and by nothing else; a group refused changes nothing. What is left waiting says the rest.
#[test]
fn accept_on_one_group_changes_only_what_its_cards_say() {
    if !has_git() {
        return;
    }
    let want = rounds(30);
    let srv = Server::start("part", want, &|_| {});
    let base = read_files(&srv.root.join("s0"));
    let mut d = dice();
    let mut bad: Vec<String> = Vec::new();
    let (mut space, mut tries) = (0, 0);
    let (mut taken, mut together, mut whole_only) = (0, 0, 0);
    'change: while space < want && tries < want * 12 {
        tries += 1;
        let mut c = change(&mut d, &base);
        // something for more than one group
        for _ in 0..3 {
            step(&mut d, &mut c);
        }
        let files = written(&base, &c);
        for pick in 0..3 {
            if space == want {
                break 'change;
            }
            let id = format!("s{}", space);
            let dir = srv.root.join(&id);
            let t = srv.mcp("propose_bundle", json!({ "space": id, "files": bundle(&files), "reason": "tidy", "include_private": true }));
            let Some(p) = serde_json::from_str::<Json>(&t).ok().and_then(|j| j["queued"].as_str().map(str::to_string)) else { continue 'change };
            space += 1;
            let (r, all) = srv.cards(&id, &p, "all");
            let held = srv.held(&id, &p, &base);
            let groups: Vec<String> = ["areas", "kinds"].iter().flat_map(|k| r[*k].as_array().cloned().unwrap_or_default()).map(|g| g["key"].as_str().unwrap().to_string()).collect();
            assert_eq!(r["total"].as_u64(), Some(all.len() as u64), "{}", r);
            let Some(g) = groups.get((pick * 7 + d.n(groups.len())) % groups.len().max(1)).cloned() else { continue 'change };
            let before = grades(&dir);
            let pages: BTreeMap<String, Vec<Json>> = groups.iter().map(|g| (g.clone(), srv.cards(&id, &p, g).1)).collect();
            let press = |groups: &[String]| srv.page("Priya", &id, "/api/proposals/accept_group", Some(json!({ "id": p, "groups": groups, "seen": r["fingerprint"] })));
            let mut pressed = vec![g.clone()];
            let (mut s, mut a) = press(&pressed);
            let unwritten = |why: &Json| assert!(read_files(&dir) == base && grades(&dir) == before, "refused, and main changed: {}", why);
            if s != 200 {
                unwritten(&a);
                pressed = a["take"].as_array().into_iter().flatten().map(|g| g.as_str().unwrap().to_string()).collect();
                if pressed.len() > 1 {
                    together += 1;
                    (s, a) = press(&pressed);
                }
            }
            if s != 200 {
                unwritten(&a);
                assert!(s == 409 || s == 422, "{} {}", s, a);
                whole_only += 1;
                continue;
            }
            taken += 1;
            // what Open beside each of them showed
            let cards: Vec<Json> = pressed.iter().flat_map(|g| pages[g].clone()).collect();
            let now = read_files(&dir);
            let did = format!("{} of {:?}\n  {}", pressed.join(" + "), groups, c.did.join("\n  "));
            for m in unseen(&cards, &base, &now) {
                bad.push(format!("{}\n  on main, and on no card of it: {:?}\n  cards: {}", did, m, json!(cards.iter().filter(|c| about(c, &m)).collect::<Vec<_>>())));
            }
            let after = grades(&dir);
            for k in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
                let said = cards.iter().any(|c| (c["kind"] == k.0.as_str() || c["kind"] == "private") && [&c["name"], &c["from"]].iter().any(|n| **n == k.1.as_str()));
                // a link of a renamed entity goes by the entity's new name
                let follows = k.0 == "link" && cards.iter().any(|c| c["op"] == "rename" && c["kind"] == "entity" && [&c["name"], &c["from"]].iter().any(|n| n.as_str().is_some_and(|n| k.1.starts_with(&format!("{}.", n)))));
                if before.get(k) != after.get(k) && !said && !follows {
                    bad.push(format!("{}\n  the grade of {:?}, which no card of it names: {:?} -> {:?}", did, k, before.get(k), after.get(k)));
                }
            }
            // what is left says the rest
            let (_, list) = srv.page("Priya", &id, "/api/proposals", None);
            let waits = list["proposals"].as_array().unwrap().iter().any(|x| x["id"] == p.as_str() && x["status"] == "pending");
            if waits {
                let (_, rest) = srv.cards(&id, &p, "all");
                for m in unseen(&rest, &now, &held) {
                    bad.push(format!("{}\n  left waiting, and unsaid: {:?}", did, m));
                }
            } else if let Some(m) = moved(&now, &held, &[]).first() {
                bad.push(format!("{}\n  nothing waits, and main isn't what was proposed: {:?}", did, m));
            }
        }
    }
    println!("{} groups taken ({} with another), {} only with all; {} changes tried", taken, together, whole_only, tries);
    assert!(space == want && taken * 2 >= want, "{} of {} taken", taken, space);
    assert!(bad.is_empty(), "{} unseen:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}
