//! Two versions of one YAML file lined up (#108): what Update my draft, the review of a draft and
//! Undo do when the same file changed on both sides.
//!
//! The values are compared key by key, and a list's items by their own name (a word by `term`, a
//! guardrail by `id`, an entity by `entity`), so two people who each add a word to one glossary both
//! keep it. What one side added, changed or removed is taken; what both changed, each in its own
//! way, is a clash that says what it is. The text is put together from the two files' own lines, so
//! their comments stay; it is read back and compared with the values before it is used.

use crate::patch::{value_after_key, YamlStyle};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::{HashMap, HashSet};

/// What both sides changed, in words (`the word "rota"`), and what `ours` has there. Empty when a text
/// can't be read as YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clash(pub String, pub Has);

/// What `ours` has where the two clash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Has {
    /// A value short enough to say.
    Value(String),
    /// It took the thing out.
    Nothing,
    /// More than fits a sentence.
    Much,
}

impl Has {
    fn of(v: &Yaml) -> Has {
        let said = match v {
            Yaml::Sequence(s) => s.iter().map(scalar).collect::<Option<Vec<_>>>().map(|l| l.join(", ")),
            v => scalar(v),
        };
        said.map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && t.chars().count() <= 120 && !t.contains('\n')).map(Has::Value).unwrap_or(Has::Much)
    }
}

/// The format's lists of named things: the list's key, the fields that name an item, and what a
/// person calls one.
const NAMED: [(&str, &[&str], &str); 19] = [
    ("terms", &["term"], "word"),
    // known questions (preview `known-questions@1`): matched by name, as metrics are
    ("questions", &["question"], "known question"),
    ("entities", &["entity"], "entity"),
    ("actions", &["action"], "action"),
    ("constraints", &["id"], "guardrail"),
    ("metrics", &["metric"], "metric"),
    ("functions", &["function"], "function"),
    ("field_sets", &["field_set"], "field set"),
    ("sources", &["connection"], "source"),
    ("relationships", &["from", "relationship"], "link"),
    ("areas", &["name"], "area"),
    ("people", &["name"], "person"),
    ("uses", &["pack", "space"], "base"),
    ("overrides", &["kind", "name"], "override"),
    ("variants", &["when"], "variant"),
    ("skips", &["id"], "skipped guardrail"),
    ("waivers", &["rule", "row"], "waiver"),
    ("decided", &["id"], "decision"),
    ("copies", &["connection", "table", "tool"], "copy"),
];

/// `ours` with the change from `base` to `theirs` laid on top. The values decide, the clash included:
/// lines know nothing of guardrails, and a merge by line can put one person's `severity: block` on
/// another guardrail and call it done. Git's merge of the lines is taken only as the way to write it,
/// when it reads back as exactly those values: it touches the fewest lines.
pub(crate) fn line_up(ours: &str, base: &str, theirs: &str) -> Result<String, Clash> {
    let whole = merge(ours, base, theirs)?;
    match crate::edit::merge3(ours, base, theirs) {
        Some(t) if whole.is(&t) => Ok(t),
        _ => whole.text(ours, base, theirs),
    }
}

/// `line_up` written from the two files' own parts alone.
pub(crate) fn by_value(ours: &str, base: &str, theirs: &str) -> Result<String, Clash> {
    merge(ours, base, theirs)?.text(ours, base, theirs)
}

/// The merged value, and how it was put together.
struct Merged {
    plan: Plan,
    o: Yaml,
    t: Yaml,
    value: Yaml,
}

fn merge(ours: &str, base: &str, theirs: &str) -> Result<Merged, Clash> {
    let unread = || Clash(String::new(), Has::Much);
    // a text nested past what the parser reads in fair time is never parsed (0.4.0 review, S7)
    if [ours, base, theirs].iter().any(|t| crate::plainyaml::too_deep("", t).is_some()) {
        return Err(unread());
    }
    let read = |t: &str| serde_yaml::from_str::<Yaml>(t).map_err(|_| unread());
    let (o, b, t) = (read(ours)?, read(base)?, read(theirs)?);
    let plan = plan(&o, &b, &t, &mut Vec::new(), "")?;
    let value = plan.value(&o, &t);
    if let Some(what) = twice(&value, &o, &t) {
        return Err(Clash(what, Has::Much));
    }
    Ok(Merged { plan, o, t, value })
}

impl Merged {
    /// Whether a text says exactly this. One that can't be read (a key twice) doesn't.
    fn is(&self, text: &str) -> bool {
        serde_yaml::from_str::<Yaml>(text).is_ok_and(|v| v == self.value)
    }

    fn text(&self, ours: &str, base: &str, theirs: &str) -> Result<String, Clash> {
        let lines = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        let style = YamlStyle::of(ours);
        let said = |t: &str| notes(&lines(t)).into_iter().collect::<HashSet<String>>();
        let text = Texts { style, old: said(base), main: said(ours) }.container(&self.plan, (&lines(ours), &self.o), Some(&lines(base)), (&lines(theirs), &self.t), true).map(|ls| style.join(&ls));
        match text {
            Some(s) if self.is(&s) => Ok(s),
            _ => crate::patch::write_yaml(ours, &self.value).map_err(|_| Clash(String::new(), Has::Much)),
        }
    }
}

/// A named thing the merged value holds twice and neither side does, in words.
fn twice(merged: &Yaml, o: &Yaml, t: &Yaml) -> Option<String> {
    let count = |v: &Yaml| {
        let mut n: HashMap<String, (usize, String)> = HashMap::new();
        tally(v, "", &mut n);
        n
    };
    let (o, t) = (count(o), count(t));
    let most = |k: &String| o.get(k).map(|x| x.0).max(t.get(k).map(|x| x.0)).unwrap_or(0).max(1);
    let mut out: Vec<String> = count(merged).into_iter().filter(|(k, (n, _))| *n > most(k)).map(|(_, (_, words))| words).collect();
    out.sort();
    out.into_iter().next()
}

/// How often each named thing is in `v`, by where it is and its name.
fn tally(v: &Yaml, at: &str, out: &mut HashMap<String, (usize, String)>) {
    match v {
        Yaml::Mapping(m) => {
            for (k, v) in m {
                let k = scalar(k).unwrap_or_default();
                if let Yaml::Sequence(s) = v {
                    for item in s {
                        let name = name_of(&k, item);
                        let here = format!("{}/{}/{}", at, k, name.clone().unwrap_or_default());
                        if name.is_some() {
                            out.entry(here.clone()).or_insert_with(|| (0, item_words(&k, item))).0 += 1;
                            tally(item, &here, out);
                        }
                    }
                } else {
                    tally(v, &format!("{}/{}", at, k), out);
                }
            }
        }
        Yaml::Sequence(s) => s.iter().for_each(|v| tally(v, at, out)),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// The values
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Ours,
    Theirs,
}

/// How one value is put together: whole from one side (`side`), and for a map or a list on all
/// three sides, from which part of which side (`parts`; `true` for a list).
struct Plan {
    side: Option<Side>,
    parts: Option<(bool, Vec<Part>)>,
}

/// One key of a map or item of a list: where it is in each of the three.
struct Part {
    ours: Option<usize>,
    base: Option<usize>,
    theirs: Option<usize>,
    plan: Plan,
}

impl Part {
    fn one(side: Side, i: usize) -> Part {
        let (ours, theirs) = if side == Side::Ours { (Some(i), None) } else { (None, Some(i)) };
        Part { ours, base: None, theirs, plan: Plan { side: Some(side), parts: None } }
    }
}

impl Plan {
    fn value(&self, o: &Yaml, t: &Yaml) -> Yaml {
        match (self.side, &self.parts) {
            (Some(Side::Ours), _) | (None, None) => o.clone(),
            (Some(Side::Theirs), _) => t.clone(),
            (None, Some((true, parts))) => {
                let at = |v: &Yaml, i: Option<usize>| i.and_then(|i| v.as_sequence()?.get(i)).cloned().unwrap_or(Yaml::Null);
                Yaml::Sequence(parts.iter().map(|p| p.plan.value(&at(o, p.ours), &at(t, p.theirs))).collect())
            }
            (None, Some((false, parts))) => {
                let (os, ts) = (entries(o), entries(t));
                let mut out = Mapping::new();
                for p in parts {
                    let (oe, te) = (p.ours.and_then(|i| os.get(i)), p.theirs.and_then(|i| ts.get(i)));
                    if let Some((k, _)) = oe.or(te) {
                        let v = |e: Option<&(&Yaml, &Yaml)>| e.map(|(_, v)| (*v).clone()).unwrap_or(Yaml::Null);
                        out.insert((*k).clone(), p.plan.value(&v(oe), &v(te)));
                    }
                }
                Yaml::Mapping(out)
            }
        }
    }
}

/// A map's keys and values, or a list's items (with no key), by where they are: taken once, as a map
/// walks from its start to find its n-th.
fn entries(v: &Yaml) -> Vec<(&Yaml, &Yaml)> {
    const NONE: &Yaml = &Yaml::Null;
    match v {
        Yaml::Mapping(m) => m.iter().collect(),
        Yaml::Sequence(s) => s.iter().map(|v| (NONE, v)).collect(),
        _ => vec![],
    }
}

/// Where in the file a clash is: a key, or an item in a person's words.
enum Step {
    Key(String),
    Item(String),
}

impl Step {
    fn words(&self) -> &str {
        match self {
            Step::Key(w) | Step::Item(w) => w,
        }
    }
}

/// The place in words: the named thing it is in, then what of it (`the word "rota" (its means)`), or
/// the keys alone in a file of one thing (`properties › status › description`).
fn place(path: &[Step], ours: Has) -> Clash {
    let said = |steps: &[Step]| steps.iter().map(Step::words).collect::<Vec<_>>().join(" › ");
    let what = match path.iter().position(|s| matches!(s, Step::Item(_))) {
        Some(i) if path.len() > i + 1 => format!("{} (its {})", path[i].words(), said(&path[i + 1..])),
        Some(i) => path[i].words().to_string(),
        None => said(path),
    };
    Clash(what, ours)
}

fn clash(path: &mut Vec<Step>, last: Step, ours: Has) -> Clash {
    path.push(last);
    place(path, ours)
}

/// `list`: the key a list sits under, whose items it names.
fn plan(o: &Yaml, b: &Yaml, t: &Yaml, path: &mut Vec<Step>, list: &str) -> Result<Plan, Clash> {
    let side = if t == b || o == t {
        Some(Side::Ours)
    } else if o == b {
        Some(Side::Theirs)
    } else {
        None
    };
    let parts = match (o, b, t) {
        (Yaml::Mapping(om), Yaml::Mapping(bm), Yaml::Mapping(tm)) => plan_map(om, bm, tm, path).map(|p| (false, p)),
        (Yaml::Sequence(os), Yaml::Sequence(bs), Yaml::Sequence(ts)) => plan_list(list, os, bs, ts, path).map(|p| (true, p)),
        _ => Err(place(path, Has::of(o))),
    };
    match parts {
        Ok(p) => Ok(Plan { side, parts: Some(p) }),
        // one side left it alone: the other's is taken whole, whatever is inside
        Err(_) if side.is_some() => Ok(Plan { side, parts: None }),
        Err(e) => Err(e),
    }
}

fn plan_map(om: &Mapping, bm: &Mapping, tm: &Mapping, path: &mut Vec<Step>) -> Result<Vec<Part>, Clash> {
    let at = |m: &Mapping| m.keys().enumerate().map(|(i, k)| (k.clone(), i)).collect::<HashMap<Yaml, usize>>();
    let (bi, ti) = (at(bm), at(tm));
    let word = |k: &Yaml| scalar(k).unwrap_or_default();
    let depth = path.len();
    let mut out = Vec::new();
    for (i, (k, ov)) in om.iter().enumerate() {
        path.truncate(depth);
        match (bm.get(k), tm.get(k)) {
            (Some(bv), Some(tv)) => {
                path.push(Step::Key(word(k)));
                let plan = plan(ov, bv, tv, path, &word(k))?;
                out.push(Part { ours: Some(i), base: bi.get(k).copied(), theirs: ti.get(k).copied(), plan });
            }
            // theirs removed it: fine if ours left it alone
            (Some(bv), None) if ov == bv => {}
            (Some(_), None) => return Err(clash(path, Step::Key(word(k)), Has::of(ov))),
            (None, Some(tv)) if ov == tv => out.push(Part { ours: Some(i), base: None, theirs: ti.get(k).copied(), plan: Plan { side: Some(Side::Ours), parts: None } }),
            // both began the same list (the first two decisions on one entity): each keeps its own
            (None, Some(tv)) => match (ov.as_sequence(), tv.as_sequence()) {
                (Some(os), Some(ts)) => {
                    path.push(Step::Key(word(k)));
                    let parts = plan_list(&word(k), os, &[], ts, path)?;
                    out.push(Part { ours: Some(i), base: None, theirs: ti.get(k).copied(), plan: Plan { side: None, parts: Some((true, parts)) } });
                }
                _ => return Err(clash(path, Step::Key(word(k)), Has::of(ov))),
            },
            (None, None) => out.push(Part::one(Side::Ours, i)),
        }
    }
    path.truncate(depth);
    for (i, (k, tv)) in tm.iter().enumerate().filter(|(_, (k, _))| !om.contains_key(*k)) {
        match bm.get(k) {
            None => out.push(Part::one(Side::Theirs, i)),
            // ours removed it and theirs left it alone: stays removed
            Some(bv) if bv == tv => {}
            Some(_) => return Err(clash(path, Step::Key(word(k)), Has::Nothing)),
        }
    }
    Ok(out)
}

/// A list: `ours`'s order, with what the other side added after the item it follows there, and after
/// what `ours` added in the same place. An order can mean something (the first approval that fits).
fn plan_list(list: &str, os: &[Yaml], bs: &[Yaml], ts: &[Yaml], path: &mut Vec<Step>) -> Result<Vec<Part>, Clash> {
    let (ok, bk, tk) = (keys(list, os), keys(list, bs), keys(list, ts));
    let (oi, ti) = (in_base(list, bs, &bk, os, &ok), in_base(list, bs, &bk, ts, &tk));
    let at = |ids: &[Option<usize>]| ids.iter().enumerate().filter_map(|(i, b)| b.map(|b| (b, i))).collect::<HashMap<usize, usize>>();
    let (in_ours, in_theirs) = (at(&oi), at(&ti));
    let new_in_theirs: HashMap<&String, usize> = tk.iter().enumerate().filter(|(i, _)| ti[*i].is_none()).map(|(i, k)| (k, i)).collect();
    let item = |v: &Yaml| Step::Item(item_words(list, v));
    let depth = path.len();
    let mut out = Vec::new();
    let mut taken = vec![false; ts.len()];
    for (i, o) in os.iter().enumerate() {
        path.truncate(depth);
        match oi[i] {
            Some(b) => match in_theirs.get(&b) {
                Some(&t) => {
                    taken[t] = true;
                    path.push(item(&bs[b]));
                    let plan = plan(o, &bs[b], &ts[t], path, list)?;
                    out.push(Part { ours: Some(i), base: Some(b), theirs: Some(t), plan });
                }
                None if *o == bs[b] => {}
                None => return Err(clash(path, item(&bs[b]), Has::of(o))),
            },
            None => match new_in_theirs.get(&ok[i]) {
                Some(&t) if ts[t] == *o => {
                    taken[t] = true;
                    out.push(Part { ours: Some(i), base: None, theirs: Some(t), plan: Plan { side: Some(Side::Ours), parts: None } });
                }
                Some(_) => return Err(clash(path, item(o), Has::of(o))),
                None => out.push(Part::one(Side::Ours, i)),
            },
        }
    }
    path.truncate(depth);
    // what theirs added, by the item of theirs it comes after that is in the list already
    let mut added: HashMap<Option<usize>, Vec<Part>> = HashMap::new();
    let mut after = None;
    for (i, t) in ts.iter().enumerate() {
        match ti[i] {
            _ if taken[i] => after = Some(i),
            None => added.entry(after).or_default().push(Part::one(Side::Theirs, i)),
            Some(b) if *t == bs[b] => {}
            Some(b) => return Err(clash(path, item(&bs[b]), Has::Nothing)),
        }
    }
    // an order one side changed is taken; two new orders are a clash
    let order = |ids: &[Option<usize>]| ids.iter().flatten().copied().filter(|b| in_ours.contains_key(b) && in_theirs.contains_key(b)).collect::<Vec<_>>();
    let (oo, to) = (order(&oi), order(&ti));
    let as_it_was = |v: &[usize]| v.windows(2).all(|w| w[0] < w[1]);
    if oo != to && !as_it_was(&to) {
        if !as_it_was(&oo) {
            return Err(clash(path, Step::Key("the order".into()), Has::Much));
        }
        out.sort_by_key(|p| p.theirs.unwrap_or(usize::MAX));
    }
    let mut placed = Vec::with_capacity(ts.len() + out.len());
    let mut next = added.remove(&None).unwrap_or_default();
    for p in out {
        // an item both have ends the place `ours` may have added to
        if p.theirs.is_some() {
            placed.append(&mut next);
            next = added.remove(&p.theirs).unwrap_or_default();
        }
        placed.push(p);
    }
    placed.append(&mut next);
    Ok(placed)
}

/// A plain value as text; `None` for a map or a list.
fn scalar(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn naming(list: &str) -> Option<&'static (&'static str, &'static [&'static str], &'static str)> {
    NAMED.iter().find(|(l, _, _)| *l == list)
}

/// An item's own name in the list `list`; `None` when the format gives it none (a tag, a row) or it
/// says none (a decision with no id).
fn name_of(list: &str, item: &Yaml) -> Option<String> {
    let (_, fields, _) = naming(list)?;
    let parts: Vec<String> = fields.iter().map(|f| item.get(*f).and_then(scalar).unwrap_or_default()).collect();
    if parts.iter().all(|p| p.is_empty()) {
        return None;
    }
    let name = parts.join("\u{1f}");
    // a word is looked up in any capitals
    Some(if list == "terms" { name.trim().to_lowercase() } else { name })
}

/// Whether an item's name in the list `list` (`things`) is the one a person says: a word in any capitals, a link without
/// the entity it starts from.
pub(crate) fn called(list: &str, item: &str, name: &str) -> bool {
    let own = item.rsplit('\u{1f}').next().unwrap_or(item);
    own == name || (list == "terms" && own == name.trim().to_lowercase())
}

/// The lists whose things a file is kept for (`nothing_gone`): the definitions, and what they stand on.
const KEPT: [&str; 12] = ["terms", "questions", "entities", "actions", "constraints", "metrics", "functions", "field_sets", "sources", "relationships", "areas", "uses"];

/// The one thing a file is about (`entity: Order`, `relationship: at_order` at its top): its list and its name. What it
/// says of itself under a name that is a list elsewhere is no such list (`relationships:` of an entity, a map).
fn own_name(doc: &Yaml) -> Option<(&'static str, String)> {
    NAMED.iter().filter(|(l, f, _)| KEPT.contains(l) && !matches!(*l, "areas" | "uses") && f.last().is_some_and(|k| doc.get(*k).is_some())).find_map(|(l, _, _)| Some((*l, name_of(l, doc)?)))
}

fn listed(doc: &Yaml, list: &str) -> Vec<Yaml> {
    doc.get(list).and_then(|l| l.as_sequence()).cloned().unwrap_or_default()
}

/// Every named thing a file holds: its list and its name.
pub(crate) fn things(text: &str) -> Vec<(&'static str, String)> {
    serde_yaml::from_str::<Yaml>(text).map(|doc| things_of(&doc)).unwrap_or_default()
}

fn things_of(doc: &Yaml) -> Vec<(&'static str, String)> {
    own_name(doc).into_iter().chain(KEPT.iter().flat_map(|l| listed(doc, l).iter().filter_map(|i| Some((*l, name_of(l, i)?))).collect::<Vec<_>>())).collect()
}

/// A file on its way from `was` to `now` (`None`: it goes) when nothing is taken away yet: `now`, and what of `was` isn't
/// in it, as it was. `elsewhere`: what has its place in another file by then. `leaves`: what is taken out of the space,
/// whatever is there under its name by then.
pub(crate) fn nothing_gone(was: &str, now: Option<&str>, elsewhere: &[(&str, String)], leaves: &dyn Fn(&str, &str) -> bool) -> Result<Option<String>, String> {
    let read = |t: &str| serde_yaml::from_str::<Yaml>(t).map_err(|e| e.to_string());
    let (old, new) = (read(was)?, now.map(read).transpose()?.unwrap_or(Yaml::Mapping(Mapping::new())));
    let away = |list: &'static str, n: &String| elsewhere.contains(&(list, n.clone()));
    // a file that goes, and one whose one thing goes: as it was, to the letter
    let goes = match own_name(&old) {
        Some((l, n)) => !away(l, &n) && (own_name(&new) != Some((l, n.clone())) || leaves(l, &n)),
        None => now.is_none() && !things_of(&old).iter().any(|(l, n)| away(l, n)),
    };
    if goes {
        return Ok(Some(was.to_string()));
    }
    let mut doc = new.clone();
    for list in KEPT {
        let mut items = listed(&new, list);
        for (at, item) in listed(&old, list).into_iter().enumerate() {
            let name = name_of(list, &item);
            let there = name.as_ref().and_then(|n| items.iter().position(|i| name_of(list, i).as_ref() == Some(n)));
            match (name, there) {
                (Some(n), Some(i)) if leaves(list, &n) => items[i] = item,
                (Some(n), None) if !away(list, &n) => items.insert(at.min(items.len()), item),
                _ => {}
            }
        }
        if let Some(m) = doc.as_mapping_mut().filter(|_| !items.is_empty()) {
            m.insert(Yaml::String(list.into()), Yaml::Sequence(items));
        }
    }
    Ok(match doc {
        d if d == old => Some(was.to_string()),
        d if d == new => now.map(str::to_string),
        d => Some(crate::patch::write_yaml(was, &d)?),
    })
}

/// What an item is matched by: its name, else its whole value; a second one of the same gets a number.
fn keys(list: &str, items: &[Yaml]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    items
        .iter()
        .map(|v| {
            let k = name_of(list, v).map(|n| format!("n{}", n)).unwrap_or_else(|| format!("v{}", serde_yaml::to_string(v).unwrap_or_default()));
            let n = seen.entry(k.clone()).or_insert(0);
            *n += 1;
            format!("{}\u{1e}{}", k, n)
        })
        .collect()
}

/// Which item of `base` each item of a side is: the one of the same key, else the one it was made from
/// in its place (a row or a tag rewritten, a thing only renamed).
fn in_base(list: &str, bs: &[Yaml], bk: &[String], side: &[Yaml], sk: &[String]) -> Vec<Option<usize>> {
    let at: HashMap<&String, usize> = bk.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let mut out: Vec<Option<usize>> = sk.iter().map(|k| at.get(k).copied()).collect();
    let known: Vec<(usize, usize)> = out.iter().enumerate().filter_map(|(i, b)| b.map(|b| (i, b))).collect();
    if !known.windows(2).all(|w| w[0].1 < w[1].1) {
        return out;
    }
    let rest = |v: &Yaml| {
        let mut m = v.as_mapping().cloned().unwrap_or_default();
        for f in naming(list).map(|(_, f, _)| *f).unwrap_or(&[]) {
            m.remove(*f);
        }
        m
    };
    let same_thing = |b: &Yaml, s: &Yaml| match (name_of(list, b), name_of(list, s)) {
        (Some(_), Some(_)) => !rest(b).is_empty() && rest(b) == rest(s),
        (None, None) => true,
        _ => false,
    };
    let mut from = (0usize, 0usize);
    for (i, b) in known.into_iter().chain([(side.len(), bs.len())]) {
        if i - from.0 == b - from.1 {
            for n in 0..(i - from.0) {
                if same_thing(&bs[from.1 + n], &side[from.0 + n]) {
                    out[from.0 + n] = Some(from.1 + n);
                }
            }
        }
        from = (i + 1, b + 1);
    }
    out
}

/// An item as a person calls it: `the word "rota"`, `the guardrail OR-003`, `"money" in tags`.
fn item_words(list: &str, item: &Yaml) -> String {
    match (naming(list), name_of(list, item)) {
        (Some((_, fields, word)), Some(_)) => {
            let name = fields.iter().filter_map(|f| item.get(*f).and_then(scalar)).collect::<Vec<_>>().join(if *word == "link" { "." } else { " " });
            if *word == "word" {
                format!("the word \"{}\"", name)
            } else {
                format!("the {} {}", word, name)
            }
        }
        _ => {
            let list = if list.is_empty() { "a list" } else { list };
            scalar(item).map(|s| format!("\"{}\" in {}", s, list)).unwrap_or_else(|| format!("an item of {}", list))
        }
    }
}

// ---------------------------------------------------------------------------
// The text
// ---------------------------------------------------------------------------

/// One key or item as written: the comment and blank lines above it, and its own lines.
struct Chunk {
    lead: Vec<String>,
    body: Vec<String>,
}

/// A block map or list as written: the lines above it all (a file's heading), each part, what follows.
#[derive(Default)]
struct Block {
    col: usize,
    head: Vec<String>,
    chunks: Vec<Chunk>,
    tail: Vec<String>,
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

fn blank(l: &str) -> bool {
    l.trim().is_empty()
}

fn comment(l: &str) -> bool {
    l.trim_start().starts_with('#')
}

/// A line that holds something besides a comment.
fn says(l: &str) -> bool {
    !blank(l) && !comment(l)
}

fn dashed(l: &str) -> bool {
    let t = l.trim_start_matches(' ');
    t.starts_with("- ") || t.trim_end() == "-"
}

fn comments(ls: &[String]) -> usize {
    notes(ls).len()
}

/// What each comment in these lines says, in order.
fn notes(ls: &[String]) -> Vec<String> {
    noted(ls).into_iter().map(|(_, c)| c).collect()
}

/// The comments in these lines, each with its line: one of its own, or the end of one. A `#` inside a
/// quoted text, a word or a block of text (`|`, `>`) is none.
fn noted(ls: &[String]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    // the column of the key whose block of text these lines may be, and the quote a text is still in
    let (mut block, mut quote): (Option<usize>, Option<char>) = (None, None);
    for (at, l) in ls.iter().enumerate() {
        if block.is_some_and(|col| blank(l) || indent(l) > col) {
            continue;
        }
        block = None;
        let (mut last, mut before, mut end) = (' ', ' ', l.len());
        let mut chars = l.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match (quote, c) {
                (Some('"'), '\\') => {
                    chars.next();
                }
                (Some('\''), '\'') if chars.peek().map(|x| x.1) == Some('\'') => {
                    chars.next();
                }
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                // a text starts where a value does, so "Dana's" opens none
                (None, '"' | '\'') if before.is_whitespace() && matches!(last, ' ' | ':' | '-' | ',' | '[' | '{' | '?') || matches!(before, '[' | '{') && matches!(c, '"' | '\'') => quote = Some(c),
                (None, '#') if before.is_whitespace() => {
                    out.push((at, l[i + 1..].trim().to_string()));
                    end = i;
                    break;
                }
                _ => {}
            }
            before = c;
            if !c.is_whitespace() {
                last = c;
            }
        }
        let body = l[..end].trim_end();
        let opens = body.rsplit(' ').next().is_some_and(|w| w.starts_with(['|', '>']) && w[1..].chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-')));
        if quote.is_none() && opens {
            let mut rest = &l[indent(l)..];
            while let Some(r) = rest.strip_prefix("- ") {
                rest = r.trim_start_matches(' ');
            }
            block = Some(l.len() - rest.len());
        }
    }
    out
}

/// Each comment with where it stands: the line it is on or above, and what that line is in.
fn placed(t: &str) -> Vec<(String, String)> {
    let ls: Vec<String> = t.lines().map(str::to_string).collect();
    let mut out = Vec::new();
    for (i, c) in noted(&ls) {
        let Some(on) = (i..ls.len()).find(|k| says(&ls[*k])) else {
            out.push((c, String::new()));
            continue;
        };
        let (mut place, mut col) = (ls[on].split(" #").next().unwrap_or("").trim().to_string(), indent(&ls[on]));
        for l in ls[..on].iter().rev().filter(|l| says(l)) {
            if indent(l) < col {
                col = indent(l);
                place = format!("{} < {}", place, l.trim());
            }
        }
        out.push((c, place));
    }
    out
}

/// The comments a merge left out, though nobody took them out: the draft's (`theirs`) that are new since
/// `base`, then main's (`ours`). Their words are gone, or there was no place for them.
pub(crate) fn left_out(ours: &str, base: &str, theirs: &str, merged: &str) -> (Vec<String>, Vec<String>) {
    let count = |t: &str| {
        let mut n: HashMap<String, usize> = HashMap::new();
        let all = notes(&t.lines().map(str::to_string).collect::<Vec<_>>());
        all.iter().for_each(|c| *n.entry(c.clone()).or_default() += 1);
        (n, all)
    };
    let ((o, in_ours), (b, _), (t, in_theirs), (m, _)) = (count(ours), count(base), count(theirs), count(merged));
    let of = |n: &HashMap<String, usize>, c: &String| n.get(c).copied().unwrap_or(0);
    // the same words may stand in more than one place ("ask Dana"): by how often, not by whether. Where both
    // sides wrote them in one place, that is one comment
    let (by_ours, by_theirs, before) = (placed(ours), placed(theirs), placed(base));
    let n = |l: &[(String, String)], x: &(String, String)| l.iter().filter(|y| *y == x).count();
    let both = |c: &String| -> usize {
        let new: HashSet<&(String, String)> = by_ours.iter().filter(|x| x.0 == *c).collect();
        new.into_iter().map(|x| n(&by_ours, x).min(n(&by_theirs, x)).saturating_sub(n(&before, x))).sum()
    };
    let gone = |c: &String| of(&m, c) + both(c) + of(&b, c) < of(&o, c) + of(&t, c);
    let once = |list: Vec<String>, keep: &dyn Fn(&String) -> bool| {
        let mut out: Vec<String> = Vec::new();
        for c in list.into_iter().filter(|c| !c.is_empty() && keep(c)) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    };
    // whose: a side's comment that doesn't stand in its place in the merge (where both lost one, both)
    let now = placed(merged);
    let lost = |side: &[(String, String)], c: &String| side.iter().any(|x| x.0 == *c && n(&now, x) < n(side, x));
    let mine = |c: &String| of(&t, c) > of(&b, c) && gone(c) && (lost(&by_theirs, c) || !lost(&by_ours, c));
    let mains = |c: &String| gone(c) && lost(&by_ours, c) && (of(&o, c) > of(&b, c) || of(&t, c) == of(&b, c) || of(&m, c) == 0);
    (once(in_theirs, &mine), once(in_ours, &mains))
}

/// Lines moved from column `from` to column `to`.
fn moved(ls: &[String], from: usize, to: usize) -> Vec<String> {
    ls.iter()
        .map(|l| {
            if blank(l) {
                String::new()
            } else if to >= from {
                format!("{}{}", " ".repeat(to - from), l)
            } else {
                l[indent(l).min(from - to)..].to_string()
            }
        })
        .collect()
}

/// `lines` cut into its keys (or items); `None` for a layout this doesn't cut (a flow map, a value
/// that goes on at the key's own column).
fn split(lines: &[String], list: bool, top: bool) -> Option<Block> {
    let mut out = Block::default();
    let mut lines = lines;
    if let Some(i) = lines.iter().position(|l| says(l)).filter(|i| top && lines[*i].trim_end() == "---") {
        out.head = lines[..=i].to_vec();
        lines = &lines[i + 1..];
    }
    let first = lines.iter().position(|l| says(l))?;
    let col = indent(&lines[first]);
    out.col = col;
    let starts = |l: &String| says(l) && indent(l) == col && dashed(l) == list;
    if !starts(&lines[first]) {
        return None;
    }
    let mut lead: Vec<String> = lines[..first].to_vec();
    if top {
        // the file's heading is not the first thing's comment: it stays whatever happens to that
        if let Some(gap) = lead.iter().rposition(|l| blank(l)) {
            let rest = lead.split_off(gap + 1);
            out.head.append(&mut lead);
            lead = rest;
        }
    }
    let mut i = first;
    while i < lines.len() {
        if !list && value_after_key(&lines[i][col..]).is_none() {
            return None;
        }
        let mut end = i + 1;
        while end < lines.len() && !starts(&lines[end]) {
            let l = &lines[end];
            if says(l) && (indent(l) < col || (indent(l) == col && list)) {
                return None;
            }
            end += 1;
        }
        // comments at the key's own column (or left of it) after its last line are the next one's
        let mut own = i + 1 + lines[i + 1..end].iter().rposition(|l| says(l)).map(|n| n + 1).unwrap_or(0);
        while let Some(n) = lines[own..end].iter().position(|l| !blank(l)).filter(|n| indent(&lines[own + n]) > col) {
            own += n + 1;
        }
        out.chunks.push(Chunk { lead: std::mem::take(&mut lead), body: lines[i..own].to_vec() });
        lead = lines[own..end].to_vec();
        i = end;
    }
    out.tail = lead;
    Some(out)
}

/// Whether these lines have no comment that wasn't there before, in its place: some may be gone.
fn wrote_none(before: &[String], now: &[String]) -> bool {
    let was = notes(before);
    let mut was = was.iter();
    notes(now).iter().all(|c| was.any(|w| w == c))
}

struct Texts {
    style: YamlStyle,
    /// The comments of the whole file, before and on main, for a place whose lines before can't be told
    /// apart: there a comment that is in neither is the draft's.
    old: HashSet<String>,
    main: HashSet<String>,
}

impl Texts {
    /// Comments one side added to these lines that `out` hasn't: each as a line at column `col`. `base` is the
    /// same lines before (`None`: not known), and each text is counted, as it may stand elsewhere in the file.
    fn missing(&self, out: &[&[String]], base: Option<&[&[String]]>, ours: &[&[String]], theirs: &[&[String]], col: usize) -> Vec<String> {
        let all = |l: &[&[String]]| l.iter().flat_map(|l| notes(l)).collect::<Vec<String>>();
        let (there, was, ours, theirs) = (all(out), base.map(all), all(ours), all(theirs));
        let n = |l: &[String], c: &String| l.iter().filter(|x| *x == c).count();
        let mut add: Vec<String> = Vec::new();
        for c in ours.iter().chain(&theirs).filter(|c| !c.is_empty()) {
            if add.contains(c) {
                continue;
            }
            let more = match &was {
                Some(was) => {
                    let b = n(was, c);
                    n(&ours, c).max(n(&theirs, c)).saturating_sub(b).saturating_sub(n(&there, c).saturating_sub(b))
                }
                None => usize::from(!there.contains(c) && !self.old.contains(c) && (ours.contains(c) || !self.main.contains(c))),
            };
            add.extend(std::iter::repeat_n(c.clone(), more));
        }
        add.into_iter().map(|c| format!("{}# {}", " ".repeat(col), c)).collect()
    }

    /// The lines of one map or list, from the two sides' own lines. `None`: written from the value. `b`: its
    /// lines before, `None` when there was no such thing.
    fn container(&self, plan: &Plan, (o, vo): (&[String], &Yaml), b: Option<&[String]>, (t, vt): (&[String], &Yaml), top: bool) -> Option<Vec<String>> {
        let (list, parts) = plan.parts.as_ref()?;
        let (ob, tb, bb) = (split(o, *list, top)?, split(t, *list, top)?, b.and_then(|b| split(b, *list, top)));
        let known = b.is_none() || bb.is_some();
        let len = |v: &Yaml| v.as_sequence().map(|s| s.len()).or_else(|| v.as_mapping().map(|m| m.len()));
        if Some(ob.chunks.len()) != len(vo) || Some(tb.chunks.len()) != len(vt) {
            return None;
        }
        let (os, ts) = (entries(vo), entries(vt));
        let mut out = ob.head.clone();
        // a comment added to the heading goes above the blank line that ends it
        let gap = out.iter().rposition(|l| !blank(l)).map(|i| i + 1).unwrap_or(0);
        // the heading and what stands above the first part are told apart by a blank line only
        let nothing: &[String] = &[];
        let top_of = |b: &Block| [b.head.clone(), b.chunks.first().map(|c| c.lead.clone()).unwrap_or_default()].concat();
        let (first_was, first_ours) = (bb.as_ref().map(top_of).unwrap_or_default(), top_of(&ob));
        let more = self.missing(&[&first_ours], known.then_some(&[first_was.as_slice()][..]), &[], &[&tb.head], ob.col);
        out.splice(gap..gap, more);
        let heading = out.len();
        let tail_was = bb.as_ref().map(|b| b.tail.as_slice()).unwrap_or(nothing);
        let mut tail = Some(ob.tail.iter().cloned().chain(self.missing(&[&ob.tail], known.then_some(&[tail_was][..]), &[], &[&tb.tail], ob.col)).collect::<Vec<_>>());
        let last = parts.iter().rposition(|p| p.ours.is_some());
        for (n, p) in parts.iter().enumerate() {
            let te = p.theirs.map(|i| &tb.chunks[i]);
            let Some(oe) = p.ours.map(|i| &ob.chunks[i]) else {
                // theirs alone: at the end, after what ours ends with and without the comments that are there already
                let te = te?;
                if last.is_some_and(|l| n < l) {
                    out.extend(moved(&te.lead, tb.col, ob.col));
                    out.extend(moved(&te.body, tb.col, ob.col));
                    continue;
                }
                if tail.as_ref().is_some_and(|t| t.iter().any(|l| comment(l))) {
                    out.append(&mut tail.take()?);
                }
                let known = |l: &String| ob.tail.iter().chain(bb.iter().flat_map(|b| b.tail.iter())).any(|k| !blank(k) && k.trim() == l.trim());
                let lead: Vec<String> = te.lead.iter().filter(|l| !known(l)).cloned().collect();
                out.extend(moved(&lead, tb.col, ob.col));
                out.extend(moved(&te.body, tb.col, ob.col));
                continue;
            };
            let be = p.base.and_then(|i| bb.as_ref().and_then(|b| b.chunks.get(i).map(|c| (c, b.col))));
            // theirs as written, when ours left these lines alone and no comment goes with it
            let full = |ls: Vec<String>| ls.into_iter().filter(|l| !blank(l)).collect::<Vec<_>>();
            let untouched = |ours: &[String], theirs: &[String], base: &[String], bc: usize| moved(ours, ob.col, bc) == moved(base, bc, bc) && comments(theirs) >= comments(base);
            let begins = out.len();
            // its lines before: none when it is new on both sides
            let here = p.base.is_none() || be.is_some();
            let was = be.map(|(c, _)| (c.lead.as_slice(), c.body.as_slice())).unwrap_or((nothing, nothing));
            match (te, be) {
                // a blank line that went with the item before it is no change of this one's comment
                (Some(te), Some((be, bc))) if full(moved(&oe.lead, ob.col, bc)) == full(moved(&be.lead, bc, bc)) && comments(&te.lead) >= comments(&be.lead) => {
                    let lead = if untouched(&oe.lead, &te.lead, &be.lead, bc) { moved(&te.lead, tb.col, ob.col) } else { full(moved(&te.lead, tb.col, ob.col)) };
                    out.extend(lead);
                }
                _ => out.extend(oe.lead.iter().cloned()),
            }
            let Some(te) = te else {
                out.extend(oe.body.iter().cloned());
                continue;
            };
            let own = out.len();
            let theirs = || moved(&te.body, tb.col, ob.col);
            let ((key, ov), (_, tv)) = (os[p.ours?], ts[p.theirs?]);
            // put together from inside: each part in there saw to its own comments, and those of a part that
            // is gone went with it
            let mut went_in = false;
            let mut inside = || {
                let ls = self.inside(p, *list, (oe, ob.col, ov), be, (te, tb.col, tv));
                went_in = ls.is_some();
                ls
            };
            out.extend(match p.plan.side {
                Some(_) if be.is_some_and(|(be, bc)| untouched(&oe.body, &te.body, &be.body, bc)) => theirs(),
                // the draft changed no value in it, and may have written a comment
                Some(Side::Ours) if wrote_none(was.1, &te.body) => oe.body.clone(),
                Some(Side::Ours) => inside().unwrap_or_else(|| oe.body.clone()),
                side => match inside() {
                    Some(ls) => ls,
                    None if side == Some(Side::Theirs) => theirs(),
                    None => self.written(p, *list, ob.col, key, ov, tv)?,
                },
            });
            // a comment with no line of its own in what was taken stands above it
            let own_lines = |c: &'_ Chunk| if !went_in { c.body.len() } else { usize::from(!*list).min(c.body.len()) };
            let ends = if went_in { own + usize::from(!*list) } else { out.len() };
            let own_was = if went_in { usize::from(!*list).min(was.1.len()) } else { was.1.len() };
            let is_first = [p.ours, p.theirs, p.base].contains(&Some(0));
            let h = |b: &Block| if is_first { b.head.clone() } else { vec![] };
            let (hb, ho, ht) = (bb.as_ref().map(h).unwrap_or_default(), h(&ob), h(&tb));
            let above = if is_first { &out[..heading] } else { nothing };
            let more = self.missing(&[above, &out[begins..ends]], here.then_some(&[hb.as_slice(), was.0, &was.1[..own_was]][..]), &[&ho, &oe.lead, &oe.body[..own_lines(oe)]], &[&ht, &te.lead, &te.body[..own_lines(te)]], ob.col);
            out.splice(own..own, more);
        }
        out.extend(tail.unwrap_or_default());
        Some(out)
    }

    /// One key's or item's lines, put together from inside it.
    fn inside(&self, p: &Part, list: bool, (oe, oc, ov): (&Chunk, usize, &Yaml), be: Option<(&Chunk, usize)>, (te, tc, tv): (&Chunk, usize, &Yaml)) -> Option<Vec<String>> {
        p.plan.parts.as_ref()?;
        // an item's own lines start beside its dash, a key's below it
        let inner = |c: &Chunk, col: usize| -> Option<Vec<String>> {
            let first = c.body.first()?;
            if list {
                let mut ls = vec![format!("{} {}", &first[..col], &first[col + 1..])];
                ls.extend(c.body[1..].iter().cloned());
                return Some(ls);
            }
            let v = value_after_key(&first[col..])?;
            (v.is_empty() || v.starts_with('#')).then(|| c.body[1..].to_vec())
        };
        // new on both sides there was none; one that can't be told apart is lines that don't split
        let base = p.base.map(|_| be.and_then(|(c, col)| inner(c, col)).unwrap_or_default());
        let mut ls = self.container(&p.plan, (&inner(oe, oc)?, ov), base.as_deref(), (&inner(te, tc)?, tv), false)?;
        if !list {
            ls.insert(0, oe.body.first()?.clone());
            return Some(ls);
        }
        let first = ls.iter().position(|l| says(l))?;
        if indent(&ls[first]) <= oc {
            return None;
        }
        ls[first].replace_range(oc..oc + 1, "-");
        Some(ls)
    }

    /// One key or item written from its value, in the file's own style.
    fn written(&self, p: &Part, list: bool, col: usize, key: &Yaml, ov: &Yaml, tv: &Yaml) -> Option<Vec<String>> {
        let value = p.plan.value(ov, tv);
        if list {
            return self.style.lines(&Yaml::Sequence(vec![value]), col);
        }
        let mut one = Mapping::new();
        one.insert(key.clone(), value);
        self.style.lines(&Yaml::Mapping(one), col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLOSSARY: &str = "# The restaurant's words.\n# Ask Dana before removing one.\n\nterms:\n  # what the rota app says\n  - term: cover\n    means: Guest   # one seat, one meal\n  - term: server\n    means: Employee\n";

    fn add(text: &str, term: &str, means: &str) -> String {
        format!("{}  - term: {}\n    means: {}\n", text, term, means)
    }

    #[test]
    fn two_added_words_both_go_in_and_the_comments_stay() {
        let (dana, sam) = (add(GLOSSARY, "double", "Shift"), add(GLOSSARY, "rota", "Shift"));
        assert_eq!(line_up(&dana, GLOSSARY, &sam).unwrap(), add(&dana, "rota", "Shift"), "main's first, the draft's after");
        // and a third, once those two are on main
        let main = add(&dana, "rota", "Shift");
        assert_eq!(line_up(&main, GLOSSARY, &add(GLOSSARY, "tronc", "Tip")).unwrap(), add(&main, "tronc", "Tip"));
        // lists flush with their key, and Windows line ends
        let flush = |t: &str| t.lines().map(|l| l.strip_prefix("  ").unwrap_or(l).to_string() + "\n").collect::<String>();
        let crlf = |t: &str| t.replace('\n', "\r\n");
        for style in [&flush as &dyn Fn(&str) -> String, &crlf] {
            assert_eq!(line_up(&style(&dana), &style(GLOSSARY), &style(&sam)).unwrap(), style(&main));
        }
        // the two files written in two styles: main's is kept
        assert_eq!(line_up(&dana, GLOSSARY, &flush(&sam)).unwrap(), main);
    }

    #[test]
    fn a_draft_written_again_without_comments_brings_its_word_and_loses_none() {
        let sam = "terms:\n- term: cover\n  means: Guest\n- term: server\n  means: Employee\n- term: rota\n  means: Shift\n";
        let dana = add(GLOSSARY, "double", "Shift");
        assert_eq!(line_up(&dana, GLOSSARY, sam).unwrap(), add(&dana, "rota", "Shift"));
    }

    #[test]
    fn each_side_changes_removes_and_adds_its_own() {
        let trained = "  - id: HR-003\n    name: trained\n    applies_to: plan_shift\n    rule: employee.trained\n";
        let paid = "  - id: HR-004\n    name: paid\n    applies_to: plan_shift\n    rule: shift.paid   # no unpaid trials\n";
        let rules = format!("constraints:\n  - id: HR-001\n    name: rested\n    applies_to: plan_shift\n    rule: shift.rest_hours >= 11\n  # the law\n  - id: HR-002\n    name: adult\n    applies_to: plan_shift\n    rule: employee.age >= 18\n    severity: block\n{}", trained);
        let ours = rules.replace("severity: block", "severity: warn").replace(trained, "");
        let sams = |t: &str| t.replace("rest_hours >= 11", "rest_hours >= 12").replace("name: adult", "name: an_adult") + paid;
        assert_eq!(by_value(&ours, &rules, &sams(&rules)).unwrap(), sams(&ours));
        assert_eq!(line_up(&ours, &rules, &sams(&rules)).unwrap(), sams(&ours));
    }

    #[test]
    fn what_both_changed_is_named() {
        let said = |o: &str, b: &str, t: &str| line_up(o, b, t).unwrap_err().0;
        // both gave one word another meaning
        assert_eq!(said(&GLOSSARY.replace("means: Guest ", "means: Table "), GLOSSARY, &GLOSSARY.replace("means: Guest ", "means: Booking ")), "the word \"cover\" (its means)");
        // both added the word, each its own way, also in other capitals and in another place
        assert_eq!(said(&add(GLOSSARY, "rota", "Shift"), GLOSSARY, &add(GLOSSARY, "Rota", "Week")), "the word \"rota\"");
        let first = GLOSSARY.replace("  # what the rota app says\n", "  - term: rota\n    means: Week\n  # what the rota app says\n");
        assert_eq!(said(&add(GLOSSARY, "rota", "Shift"), GLOSSARY, &first), "the word \"rota\"");
        // one took out what the other changed
        assert_eq!(said(&GLOSSARY.replace("  - term: server\n    means: Employee\n", ""), GLOSSARY, &GLOSSARY.replace("means: Employee", "means: Waiter")), "the word \"server\"");
        // inside a file of one entity
        let shift = "entity: Shift\ndescription: A shift.\nproperties:\n  shift_id: { type: string, key: true }\n  status:\n    type: string\n    description: Open.\n";
        assert_eq!(said(&shift.replace("description: Open.", "description: Planned."), shift, &shift.replace("description: Open.", "description: Worked.")), "properties › status › description");
        // the same word added the same way is one word
        let both = add(GLOSSARY, "rota", "Shift");
        assert_eq!(line_up(&both, GLOSSARY, &both).unwrap(), both);
        assert_eq!(line_up(&both, GLOSSARY, &first.replace("means: Week", "means: Shift")).unwrap().matches("term: rota").count(), 1);
        // a text that isn't YAML clashes with no name
        assert_eq!(said("a: [", "a: 1\n", "a: 2\n"), "");
    }

    #[test]
    fn plain_lists_nested_lists_and_a_list_both_began() {
        let shift = "entity: Shift\ndescription: A shift.\n# who may see it\ntags:\n  - hr\n  - rota\nproperties:\n  status:\n    type: enum\n    values:\n      - open\n      - worked\n";
        let ours = shift.replace("  - rota\n", "  - rota\n  - dana\n").replace("      - worked\n", "      - worked\n      - paid\n") + "decided:\n  - by: Dana\n    statement: A shift is paid by the hour.\n";
        let theirs = shift.replace("  - rota\n", "  - rota\n  - sam\n").replace("      - worked\n", "      - worked\n      - missed   # no show\n") + "decided:\n  - by: Sam\n    statement: A split shift is two shifts.\n";
        let got = line_up(&ours, shift, &theirs).unwrap();
        assert_eq!(got, ours.replace("  - dana\n", "  - dana\n  - sam\n").replace("      - paid\n", "      - paid\n      - missed   # no show\n") + "  - by: Sam\n    statement: A split shift is two shifts.\n");
        // both swapped the same plain value for another
        let by = "values:\n  - manager\n";
        assert_eq!(line_up(&by.replace("manager", "owner"), by, &by.replace("manager", "director")).unwrap_err().0, "\"manager\" in values");
    }

    #[test]
    fn a_new_order_a_rename_and_a_comment_of_one_side_are_kept() {
        let space = "name: hr\nareas:\n  - name: Staff\n  - name: Rota   # weekly\n  - name: Pay\n";
        let sorted = "name: hr\nareas:\n  - name: Pay\n  - name: Rota   # weekly\n  - name: Staff\n";
        assert_eq!(by_value(&space.replace("  - name: Pay\n", "  - name: Pay\n  - name: Training\n"), space, sorted).unwrap(), format!("{}  - name: Training\n", sorted));
        // renamed on one side, described on the other
        let words = "terms:\n  - term: rotta\n    means: Shift\n  - term: cover\n    means: Guest\n";
        let got = by_value(&words.replace("rotta", "rota"), words, &words.replace("    means: Shift\n", "    means: Shift\n    description: The week's plan.\n")).unwrap();
        assert_eq!(got, "terms:\n  - term: rota\n    means: Shift\n    description: The week's plan.\n  - term: cover\n    means: Guest\n");
        // a comment one side wrote, beside what the other changed
        let noted = words.replace("    means: Guest\n", "    means: Guest\n    # say \"cover\", not \"pax\"\n    description: One seat.\n");
        let got = line_up(&(noted.clone() + "  - term: tip\n    means: Tip\n"), words, &(words.to_string() + "  # from payroll\n  - term: tronc\n    means: Tip\n")).unwrap();
        assert_eq!(got, noted + "  - term: tip\n    means: Tip\n  # from payroll\n  - term: tronc\n    means: Tip\n");
    }

    /// The security review's cases: lines that fit together and mean something else.
    #[test]
    fn a_change_stays_on_the_guardrail_it_was_made_to() {
        let hr2 = "  - id: HR-002\n    name: short_enough\n    applies_to: Shift\n    rule: hours <= 12\n";
        let base = format!("constraints:\n  - id: HR-001\n    name: rested\n    applies_to: Shift\n    rule: hours <= 14\n    severity: warn\n{}", hr2);
        // Dana blocks HR-002; Sam renames it, and adds HR-003 with the lines HR-002 had
        let dana = format!("{}    severity: block\n", base);
        let sam = base.replace("name: short_enough", "name: not_too_long") + &hr2.replace("HR-002", "HR-003");
        let want = dana.replace("name: short_enough", "name: not_too_long") + &hr2.replace("HR-002", "HR-003");
        assert_eq!(line_up(&dana, &base, &sam).unwrap(), want);
        // one key written twice by two people, in two places: what clashed is named, and nothing is broken
        let (top, end) = (base.replace("    name: short_enough\n", "    severity: block\n    name: short_enough\n"), format!("{}    severity: warn\n", base));
        assert_eq!(line_up(&top, &base, &end).unwrap_err(), Clash("the guardrail HR-002 (its severity)".into(), Has::Value("block".into())));
        let without = base.replace(hr2, "");
        assert_eq!(line_up(&without, &base, &end).unwrap_err(), Clash("the guardrail HR-002".into(), Has::Nothing));
    }

    /// Undo puts a thing back where it was: in a list whose order counts, the end is another meaning.
    #[test]
    fn what_comes_back_comes_back_to_its_place() {
        let list = |whens: &[&str]| format!("action: pay\napprovals:\n{}", whens.iter().map(|w| format!("  - when: {}\n    by: {}\n", w, w)).collect::<String>());
        // "b" was taken out, then "d" added; the first is undone
        for how in [line_up, by_value] {
            assert_eq!(how(&list(&["a", "c", "d"]), &list(&["a", "c"]), &list(&["a", "b", "c"])).unwrap(), list(&["a", "b", "c", "d"]));
            assert_eq!(how(&list(&["b", "c", "d"]), &list(&["b", "c"]), &list(&["a", "b", "c"])).unwrap(), list(&["a", "b", "c", "d"]));
        }
        // both added in the same place: main's first
        assert_eq!(by_value(&list(&["a", "x", "c"]), &list(&["a", "c"]), &list(&["a", "y", "c"])).unwrap(), list(&["a", "x", "y", "c"]));
    }

    /// The engineer's review's cases: what Sam wrote beside a word stays, whatever Dana did around it.
    #[test]
    fn a_comment_the_draft_added_stays_with_its_word() {
        let base = "terms:\n  - term: client\n    means: Customer\n  - term: user\n    means: Customer\n    description: With a login.\n  - term: guest\n    means: Customer\n";
        let sam = base.replace("  - term: user\n    means: Customer\n", "  - term: user\n    means: Customer   # ask Sam\n").replace("With a login.\n", "With a login.\n    # paid or not\n").replace("  - term: guest", "  # walk-ins\n  - term: guest");
        let dana = base.replace("  - term: guest\n    means: Customer\n", "");
        let got = line_up(&dana, base, &sam).unwrap();
        assert_eq!(got, sam.replace("  # walk-ins\n  - term: guest\n    means: Customer\n", ""));
        // the word it stood above is gone: said, not silent
        assert_eq!(left_out(&dana, base, &sam, &got), (vec!["walk-ins".to_string()], vec![]));
        // Dana took out the word before it
        let dana = base.replace("  - term: user\n    means: Customer\n    description: With a login.\n", "");
        let got = line_up(&dana, base, &base.replace("  - term: guest", "\n  # walk-ins\n  - term: guest")).unwrap();
        assert!(got.contains("  # walk-ins\n  - term: guest\n"), "{}", got);
        // both wrote beside one value, and Dana changed it
        let got = line_up(&base.replace("With a login.", "With a name.   # says Dana"), base, &base.replace("With a login.", "With a login.   # says Sam")).unwrap();
        assert!(got.contains("    # says Sam\n    description: With a name.   # says Dana\n"), "{}", got);
    }

    #[test]
    fn a_comment_is_told_from_a_text_with_a_hash() {
        let text = "# one\na: b # two\nc: \"x # no\" # three\nd: 'it''s # no'\ne: Dana's # four\nf: a#b\ng: >\n  # no\n\n  # no\nh:\n  - i: |-   # five\n      # no\n    j: [\"k # no\", l] # six\n  - \"two\n    # no\"   # seven\n";
        assert_eq!(notes(&text.lines().map(str::to_string).collect::<Vec<_>>()), ["one", "two", "three", "four", "five", "six", "seven"]);
    }

    /// Both wrote "ask Dana": on one guardrail it is one comment; on another that is gone, it is named.
    #[test]
    fn the_same_words_on_something_that_is_gone_are_named() {
        let rules = "constraints:\n  - id: HR-001\n    severity: block\n    rule: a\n  - id: HR-002\n    severity: warn\n    rule: b\n";
        let on = |t: &str, line: &str| t.replace(line, &format!("{}   # ask Dana", line));
        let (dana, sam) = (on(&rules[..rules.find("  - id: HR-002").unwrap()], "severity: block"), on(rules, "severity: warn"));
        let got = line_up(&dana, rules, &sam).unwrap();
        assert_eq!((got.as_str(), left_out(&dana, rules, &sam, &got)), (dana.as_str(), (vec!["ask Dana".to_string()], vec![])));
        let (dana, sam) = (on(rules, "severity: warn"), on(rules, "severity: warn").replace("rule: a", "rule: c"));
        let got = line_up(&dana, rules, &sam).unwrap();
        assert_eq!((got.as_str(), left_out(&dana, rules, &sam, &got)), (sam.as_str(), (vec![], vec![])));
    }

    /// The engineer's random test, smaller: two people change a commented glossary, and write comments of
    /// their own. Each new comment stays as long as its word does; no older one goes by itself.
    #[test]
    fn random_comments_stay_with_their_words() {
        const G: &str = "# The restaurant's words. Ask Dana before removing one.\n\nterms:\n  # what the rota app says\n  - term: client\n    means: Customer   # since 2019\n\n  - term: user\n    means: Customer\n    description: >\n      Somebody with a login,\n      paid or not.\n  # money\n  - term: wallet\n    means: Account\n    # say \"wallet\", never \"purse\"\n    description: \"Where the money is: one each\"\n  - {term: purse, means: Account}\n  - term: guest\n    means: Customer\n# the end\n";
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut n = |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as usize % m
        };
        let starts = |l: &String| l.starts_with("  - ");
        // one side's text, and each comment it wrote with the word it is about
        let mut side = |who: &str| {
            let mut ls: Vec<String> = G.lines().map(str::to_string).collect();
            let mut wrote: Vec<(String, String)> = Vec::new();
            for k in 0..1 + n(3) {
                let at: Vec<usize> = (0..ls.len()).filter(|i| starts(&ls[*i])).collect();
                let i = at[n(at.len())];
                let end = (i + 1..ls.len()).find(|e| !ls[*e].starts_with("    ")).unwrap_or(ls.len());
                let word = ls[i].split("term: ").nth(1).unwrap().split([',', '}']).next().unwrap().trim().to_string();
                let mark = format!("{} {}", who, k);
                match n(7) {
                    0 => ls.insert(i, format!("  # {}", mark)),
                    1 if i + 1 < ls.len() && ls[i + 1].starts_with("    means") && !ls[i + 1].contains('#') => ls[i + 1].push_str(&format!("   # {}", mark)),
                    2 if end > i + 1 => ls.insert(end, format!("    # {}", mark)),
                    3 => {
                        let w = format!("{}{}", who, n(1_000_000));
                        ls.splice(end..end, [format!("  - term: {}", w), format!("    means: Account   # {}", mark)]);
                        wrote.push((mark, w));
                        continue;
                    }
                    4 if at.len() > 2 => {
                        wrote.retain(|(_, w)| *w != word);
                        ls.drain(i..end);
                        continue;
                    }
                    5 if end > i + 1 && !ls[i..end].iter().any(|l| l.contains("description")) => {
                        ls.insert(end, format!("    description: By {}.", who));
                        continue;
                    }
                    _ => continue,
                }
                wrote.push((mark, word));
            }
            (ls.join("\n") + "\n", wrote)
        };
        let (mut merged, mut kept) = (0, 0);
        for _ in 0..4_000 {
            let ((dana, by_dana), (sam, by_sam)) = (side("dana"), side("sam"));
            let Ok(got) = line_up(&dana, G, &sam) else { continue };
            merged += 1;
            // the same changes where several comments say the same words: as many are there as when each is another
            let same = |t: &str| ["dana", "sam"].iter().fold(t.to_string(), |t, who| t.replace(&format!("# {} 0", who), "# ask Dana").replace(&format!("# {} 1", who), "# never \"waiter\"").replace(&format!("# {} 2", who), "# todo"));
            let again = line_up(&same(&dana), &same(G), &same(&sam)).unwrap();
            // both wrote the same words on one word: that is one comment
            let on = |t: &str, mark: String| -> Option<String> {
                let ls: Vec<String> = t.lines().map(str::to_string).collect();
                let i = ls.iter().position(|l| l.ends_with(&format!("# {}", mark)))?;
                let at = if ls[i].starts_with("  # ") { (i..ls.len()).find(|k| starts(&ls[*k])) } else { (0..=i).rev().find(|k| starts(&ls[*k])) };
                Some(at.map(|k| ls[k].split("term: ").nth(1).unwrap().split([',', '}']).next().unwrap().trim().to_string()).unwrap_or_default())
            };
            let both = (0..3).filter(|k| on(&dana, format!("dana {}", k)).is_some_and(|w| on(&sam, format!("sam {}", k)) == Some(w))).count();
            let (full, now) = (notes(&same(&got).lines().map(str::to_string).collect::<Vec<_>>()).len(), notes(&again.lines().map(str::to_string).collect::<Vec<_>>()).len());
            assert!(now <= full && now + both >= full, "{} comments, {} when some say the same\nDANA\n{}SAM\n{}GOT\n{}", full, now, same(&dana), same(&sam), again);
            let (mine, mains) = left_out(&dana, G, &sam, &got);
            let words: Vec<String> = serde_yaml::from_str::<Yaml>(&got).unwrap()["terms"].as_sequence().unwrap().iter().map(|t| t["term"].as_str().unwrap().to_string()).collect();
            for ((mark, word), told) in by_dana.iter().map(|w| (w, &mains)).chain(by_sam.iter().map(|w| (w, &mine))) {
                let there = got.contains(&format!("# {}\n", mark));
                assert!(there || !words.contains(word), "the comment \"{}\" on {} is gone\nDANA\n{}SAM\n{}GOT\n{}", mark, word, dana, sam, got);
                assert!(there || told.contains(mark) || ![&dana, &sam].iter().any(|t| t.contains(&format!("# {}\n", mark))), "\"{}\" went without a word", mark);
                kept += usize::from(there);
            }
        }
        assert!(merged > 2_500 && kept > 3_000, "{} merged, {} comments kept", merged, kept);
    }

    /// The security review's random test, smaller: pairs of changes to a list of guardrails, against an
    /// answer worked out another way. Nothing is lost, moved to another guardrail, or written twice.
    #[test]
    fn random_changes_to_a_list_merge_as_worked_out_another_way() {
        use std::collections::{BTreeMap, BTreeSet};
        type Item = Vec<(String, String)>;
        type Map = BTreeMap<String, BTreeMap<String, String>>;
        const FIELDS: [(&str, &[&str]); 5] = [("name", &["a", "b", "c"]), ("applies_to", &["plan_shift", "pay"]), ("rule", &["x > 1", "x > 2", "y > 1"]), ("severity", &["block", "warn"]), ("rationale", &["no", "stop"])];
        struct Dice(u64);
        impl Dice {
            fn n(&mut self, m: usize) -> usize {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                (self.0 >> 11) as usize % m
            }
        }
        fn fresh(r: &mut Dice, id: &str) -> Item {
            let mut it = vec![("id".to_string(), id.to_string())];
            for (f, vs) in FIELDS {
                if f == "name" || f == "rule" || r.n(3) > 0 {
                    it.push((f.into(), vs[r.n(vs.len())].into()));
                }
            }
            it
        }
        fn change(r: &mut Dice, base: &[Item], new: &[&str]) -> Vec<Item> {
            let mut v = base.to_vec();
            for _ in 0..1 + r.n(3) {
                match r.n(5) {
                    0 if !v.is_empty() => {
                        let i = r.n(v.len());
                        v.remove(i);
                    }
                    1 => {
                        let id = new[r.n(new.len())];
                        if !v.iter().any(|i| i[0].1 == id) {
                            let (it, at) = (fresh(r, id), r.n(v.len() + 1));
                            v.insert(at, it);
                        }
                    }
                    2 | 3 if !v.is_empty() => {
                        let i = r.n(v.len());
                        let (f, vs) = FIELDS[r.n(5)];
                        let val = vs[r.n(vs.len())].to_string();
                        match v[i].iter().position(|(k, _)| k == f) {
                            Some(p) if r.n(4) == 0 && f != "name" && f != "rule" => {
                                v[i].remove(p);
                            }
                            Some(p) => v[i][p].1 = val,
                            None => v[i].push((f.into(), val)),
                        }
                    }
                    4 if v.len() > 1 => {
                        let i = r.n(v.len());
                        let (x, at) = (v.remove(i), r.n(v.len() + 1));
                        v.insert(at, x);
                    }
                    _ => {}
                }
            }
            v
        }
        let text = |items: &[Item]| match items {
            [] => "constraints: []\n".to_string(),
            items => format!("constraints:\n{}", items.iter().flat_map(|it| it.iter().enumerate().map(|(i, (k, v))| format!("{}{}: {}\n", if i == 0 { "  - " } else { "    " }, k, v))).collect::<String>()),
        };
        let map = |items: &[Item]| -> Map { items.iter().map(|i| (i[0].1.clone(), i.iter().cloned().collect())).collect() };
        // `None` where both changed one thing in two ways
        fn want(o: &Map, b: &Map, t: &Map) -> Option<Map> {
            let pick = |x: Option<&String>, y: Option<&String>, z: Option<&String>| if x == z || z == y { Some(x.cloned()) } else if x == y { Some(z.cloned()) } else { None };
            let mut out = Map::new();
            for id in o.keys().chain(b.keys()).chain(t.keys()).collect::<BTreeSet<_>>() {
                let (x, y, z) = (o.get(id), b.get(id), t.get(id));
                let whole = if x == z || z == y { Some(x) } else if x == y { Some(z) } else { None };
                if let Some(v) = whole {
                    out.extend(v.map(|v| (id.clone(), v.clone())));
                    continue;
                }
                let (x, y, z) = (x?, y?, z?);
                let mut m = BTreeMap::new();
                for f in x.keys().chain(y.keys()).chain(z.keys()).collect::<BTreeSet<_>>() {
                    m.extend(pick(x.get(f), y.get(f), z.get(f))?.map(|v| (f.clone(), v)));
                }
                out.insert(id.clone(), m);
            }
            Some(out)
        }
        let mut r = Dice(0x9E37_79B9_7F4A_7C15);
        let (mut merged, mut refused, mut taken) = (0, 0, Vec::new());
        for _ in 0..3_000 {
            let base: Vec<Item> = (0..r.n(5)).map(|i| format!("HR-00{}", i + 1)).collect::<Vec<_>>().iter().map(|id| fresh(&mut r, id)).collect();
            let (o, t) = (change(&mut r, &base, &["HR-006", "HR-007"]), change(&mut r, &base, &["HR-006", "HR-008"]));
            let (ot, bt, tt) = (text(&o), text(&base), text(&t));
            let Ok(got) = line_up(&ot, &bt, &tt) else {
                refused += 1;
                continue;
            };
            let read: Yaml = serde_yaml::from_str(&got).unwrap_or_else(|e| panic!("{}\n{}", e, got));
            let items: Vec<BTreeMap<String, String>> = read["constraints"].as_sequence().into_iter().flatten().map(|m| m.as_mapping().unwrap().iter().map(|(k, v)| (scalar(k).unwrap(), scalar(v).unwrap())).collect()).collect();
            let gm: Map = items.iter().map(|m| (m["id"].clone(), m.clone())).collect();
            assert_eq!(gm.len(), items.len(), "one thing twice:\n{}", got);
            match want(&map(&o), &map(&base), &map(&t)) {
                Some(w) => {
                    assert_eq!(gm, w, "BASE\n{}OURS\n{}THEIRS\n{}GOT\n{}", bt, ot, tt, got);
                    merged += 1;
                }
                // both changed one thing in two ways, and nobody was told
                None => taken.push(format!("BASE\n{}OURS\n{}THEIRS\n{}GOT\n{}", bt, ot, tt, got)),
            }
        }
        assert!(taken.is_empty(), "{} clashes taken, the first:\n{}", taken.len(), taken[0]);
        assert!(merged > 1_500 && refused > 100, "{} merged, {} refused", merged, refused);
    }

    /// What leaves is as main has it, to the letter, until the last step: every file of every example, taken out as a whole,
    /// and each thing in it left as a stub (an entity's own links are a map under `relationships`, and were lost).
    #[cfg(feature = "serve")]
    #[test]
    fn what_leaves_is_as_it_was_to_the_letter() {
        let mut left = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples")];
        let (mut files, mut stubs) = (0, 0);
        while let Some(at) = left.pop() {
            if at.is_dir() {
                left.extend(std::fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            let Some(was) = at.extension().filter(|x| *x == "yaml" || *x == "yml").and_then(|_| std::fs::read_to_string(&at).ok()) else { continue };
            assert_eq!(nothing_gone(&was, None, &[], &|_, _| true).unwrap().as_deref(), Some(was.as_str()), "{}", at.display());
            assert_eq!(nothing_gone(&was, None, &[], &|_, _| false).unwrap().as_deref(), Some(was.as_str()), "{}", at.display());
            files += 1;
            for (list, name) in things(&was) {
                let Some(kind) = [("entities", "entity"), ("terms", "term"), ("metrics", "metric"), ("actions", "action"), ("functions", "function")].iter().find(|(l, _)| *l == list).map(|(_, k)| k.to_string()) else { continue };
                let Ok(stub) = crate::structure::moves::take_out_of(&was, "f.yaml", &[(kind, name.clone())], "acme-internal", &|_, _| true) else { continue };
                assert!(stub.as_ref().is_some_and(|s| s.contains("retired:")), "{}: {:?}", at.display(), stub);
                assert_eq!(nothing_gone(&was, stub.as_deref(), &[], &|l, n| l == list && called(l, n, &name)).unwrap().as_deref(), Some(was.as_str()), "{}: {}", at.display(), name);
                stubs += 1;
            }
        }
        assert!(files > 100 && stubs > 50, "{} files, {} stubs", files, stubs);
        // a link in a file of its own leaves too, and what stays beside something that leaves is as the branch has it
        let link = "relationship: at_order\nfrom: Visit\nto: Order # what it was about\n";
        assert_eq!(things(link), [("relationships", "Visit\u{1f}at_order".to_string())]);
        assert!(called("relationships", "Visit\u{1f}at_order", "at_order") && called("terms", "mrr", "MRR") && !called("entities", "ad", "Ad"));
        let (was, now) = ("entities:\n  - entity: Ad\n  - entity: Zz\n", "entities:\n  - entity: Zz\n    description: The last one.\n");
        assert_eq!(nothing_gone(was, Some(now), &[], &|_, n| n == "Ad").unwrap().unwrap(), "entities:\n  - entity: Ad\n  - entity: Zz\n    description: The last one.\n");
    }

    /// The time grows with the file, not with its square (60,000 keys took 40 times as long as 10,000):
    /// compared with a smaller file on the same machine, the best of three each, so a slow one passes too.
    #[test]
    fn a_large_map_merges_in_fair_time() {
        let took = |n: usize| {
            let base = format!("name: hr\nprefixes:\n{}", (0..n).map(|i| format!("  p{}: https://x/\n", i)).collect::<String>());
            let with = |w: &str| base.replace("  p0: https://x/\n", &format!("  p0: https://x/\n  {}: https://x/\n", w));
            let (dana, sam) = (with("dana"), with("sam"));
            (0..3).map(|_| {
                let began = std::time::Instant::now();
                let got = by_value(&dana, &base, &sam).unwrap();
                assert!(got.contains("  dana: ") && got.contains("  sam: "));
                began.elapsed()
            }).min().unwrap()
        };
        let (small, large) = (took(5_000), took(40_000));
        assert!(large < small * 32, "8 times the keys took {:?} after {:?}", large, small);
    }

    /// Values alone decide, whatever the layout: a flow list is written again in the file's style.
    #[test]
    fn a_layout_it_cant_cut_is_written_from_the_values() {
        let b = "# words\nname: hr\ntags: [a, b]\n";
        let got = line_up(&b.replace("[a, b]", "[a, b, c]"), b, &b.replace("[a, b]", "[a, b, d]")).unwrap();
        assert!(got.starts_with("# words\nname: hr\n"), "{}", got);
        assert_eq!(serde_yaml::from_str::<Yaml>(&got).unwrap()["tags"], serde_yaml::from_str::<Yaml>("[a, b, c, d]").unwrap());
        // the first word of a glossary that had none
        let got = line_up("terms:\n  - term: a\n    means: X\n", "terms: []\n", "terms:\n  - term: b\n    means: Y\n").unwrap();
        assert_eq!(got, "terms:\n  - term: a\n    means: X\n  - term: b\n    means: Y\n");
    }
}
