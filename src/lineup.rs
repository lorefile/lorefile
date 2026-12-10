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
use std::collections::HashMap;

/// What both sides changed, in words: `the word "rota"`. Empty when a text can't be read as YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clash(pub String);

/// The format's lists of named things: the list's key, the fields that name an item, and what a
/// person calls one.
const NAMED: [(&str, &[&str], &str); 18] = [
    ("terms", &["term"], "word"),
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

/// `ours` with the change from `base` to `theirs` laid on top: line by line (git's merge), and where
/// the lines clash, by value. A line merge that wrote one named thing twice (both sides added the
/// word "rota", in two places) is not taken.
pub(crate) fn line_up(ours: &str, base: &str, theirs: &str) -> Result<String, Clash> {
    if let Some(t) = crate::edit::merge3(ours, base, theirs) {
        if doubled(&t, ours, theirs).is_none() {
            return Ok(t);
        }
    }
    by_value(ours, base, theirs)
}

/// `line_up` by value alone.
pub(crate) fn by_value(ours: &str, base: &str, theirs: &str) -> Result<String, Clash> {
    let unread = || Clash(String::new());
    // a text nested past what the parser reads in fair time is never parsed (0.4.0 review, S7)
    if [ours, base, theirs].iter().any(|t| crate::plainyaml::too_deep("", t).is_some()) {
        return Err(unread());
    }
    let read = |t: &str| serde_yaml::from_str::<Yaml>(t).map_err(|_| unread());
    let (o, b, t) = (read(ours)?, read(base)?, read(theirs)?);
    let plan = plan(&o, &b, &t, &mut Vec::new(), "")?;
    let merged = plan.value(&o, &t);
    if let Some(what) = twice(&merged, &o, &t) {
        return Err(Clash(what));
    }
    let lines = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
    let style = YamlStyle::of(ours);
    let text = Texts { style }.container(&plan, (&lines(ours), &o), &lines(base), (&lines(theirs), &t), true).map(|ls| style.join(&ls));
    match text {
        Some(s) if serde_yaml::from_str::<Yaml>(&s).is_ok_and(|v| v == merged) => Ok(s),
        _ => crate::patch::write_yaml(ours, &merged).map_err(|_| unread()),
    }
}

/// A named thing the merged text holds twice and neither side does, in words.
fn doubled(merged: &str, ours: &str, theirs: &str) -> Option<String> {
    let read = |t: &str| if crate::plainyaml::too_deep("", t).is_some() { None } else { serde_yaml::from_str::<Yaml>(t).ok() };
    twice(&read(merged)?, &read(ours)?, &read(theirs)?)
}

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
                let mut out = Mapping::new();
                for p in parts {
                    let (oe, te) = (entry(o, p.ours), entry(t, p.theirs));
                    if let Some(k) = oe.as_ref().or(te.as_ref()).map(|(k, _)| k.clone()) {
                        let v = |e: Option<(Yaml, Yaml)>| e.map(|(_, v)| v).unwrap_or(Yaml::Null);
                        out.insert(k, p.plan.value(&v(oe), &v(te)));
                    }
                }
                Yaml::Mapping(out)
            }
        }
    }
}

fn entry(v: &Yaml, i: Option<usize>) -> Option<(Yaml, Yaml)> {
    v.as_mapping()?.iter().nth(i?).map(|(k, v)| (k.clone(), v.clone()))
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
fn place(path: &[Step]) -> Clash {
    let said = |steps: &[Step]| steps.iter().map(Step::words).collect::<Vec<_>>().join(" › ");
    Clash(match path.iter().position(|s| matches!(s, Step::Item(_))) {
        Some(i) if path.len() > i + 1 => format!("{} (its {})", path[i].words(), said(&path[i + 1..])),
        Some(i) => path[i].words().to_string(),
        None => said(path),
    })
}

fn clash(path: &mut Vec<Step>, last: Step) -> Clash {
    path.push(last);
    place(path)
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
        _ => Err(place(path)),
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
            (Some(_), None) => return Err(clash(path, Step::Key(word(k)))),
            (None, Some(tv)) if ov == tv => out.push(Part { ours: Some(i), base: None, theirs: ti.get(k).copied(), plan: Plan { side: Some(Side::Ours), parts: None } }),
            // both began the same list (the first two decisions on one entity): each keeps its own
            (None, Some(tv)) => match (ov.as_sequence(), tv.as_sequence()) {
                (Some(os), Some(ts)) => {
                    path.push(Step::Key(word(k)));
                    let parts = plan_list(&word(k), os, &[], ts, path)?;
                    out.push(Part { ours: Some(i), base: None, theirs: ti.get(k).copied(), plan: Plan { side: None, parts: Some((true, parts)) } });
                }
                _ => return Err(clash(path, Step::Key(word(k)))),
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
            Some(_) => return Err(clash(path, Step::Key(word(k)))),
        }
    }
    Ok(out)
}

/// A list: `ours`'s order first, what the other side added after it.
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
                None => return Err(clash(path, item(&bs[b]))),
            },
            None => match new_in_theirs.get(&ok[i]) {
                Some(&t) if ts[t] == *o => {
                    taken[t] = true;
                    out.push(Part { ours: Some(i), base: None, theirs: Some(t), plan: Plan { side: Some(Side::Ours), parts: None } });
                }
                Some(_) => return Err(clash(path, item(o))),
                None => out.push(Part::one(Side::Ours, i)),
            },
        }
    }
    path.truncate(depth);
    for (i, t) in ts.iter().enumerate().filter(|(i, _)| !taken[*i]) {
        match ti[i] {
            None => out.push(Part::one(Side::Theirs, i)),
            Some(b) if *t == bs[b] => {}
            Some(b) => return Err(clash(path, item(&bs[b]))),
        }
    }
    // an order one side changed is taken; two new orders are a clash
    let order = |ids: &[Option<usize>]| ids.iter().flatten().copied().filter(|b| in_ours.contains_key(b) && in_theirs.contains_key(b)).collect::<Vec<_>>();
    let (oo, to) = (order(&oi), order(&ti));
    let as_it_was = |v: &[usize]| v.windows(2).all(|w| w[0] < w[1]);
    if oo != to && !as_it_was(&to) {
        if !as_it_was(&oo) {
            return Err(clash(path, Step::Key("the order".into())));
        }
        out.sort_by_key(|p| p.theirs.unwrap_or(usize::MAX));
    }
    Ok(out)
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
    ls.iter().filter(|l| comment(l) || l.contains(" #")).count()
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

struct Texts {
    style: YamlStyle,
}

impl Texts {
    /// The lines of one map or list, from the two sides' own lines. `None`: written from the value.
    fn container(&self, plan: &Plan, (o, vo): (&[String], &Yaml), b: &[String], (t, vt): (&[String], &Yaml), top: bool) -> Option<Vec<String>> {
        let (list, parts) = plan.parts.as_ref()?;
        let (ob, tb, bb) = (split(o, *list, top)?, split(t, *list, top)?, split(b, *list, top));
        let len = |v: &Yaml| v.as_sequence().map(|s| s.len()).or_else(|| v.as_mapping().map(|m| m.len()));
        if Some(ob.chunks.len()) != len(vo) || Some(tb.chunks.len()) != len(vt) {
            return None;
        }
        let mut out = ob.head.clone();
        let mut tail = Some(ob.tail.clone());
        for p in parts {
            let te = p.theirs.map(|i| &tb.chunks[i]);
            let Some(oe) = p.ours.map(|i| &ob.chunks[i]) else {
                // theirs alone: after what ours ends with, and without the comments that are there already
                let te = te?;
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
            let untouched = |ours: &[String], theirs: &[String], base: &[String], bc: usize| moved(ours, ob.col, bc) == moved(base, bc, bc) && comments(theirs) >= comments(base);
            match (te, be) {
                (Some(te), Some((be, bc))) if untouched(&oe.lead, &te.lead, &be.lead, bc) => out.extend(moved(&te.lead, tb.col, ob.col)),
                _ => out.extend(oe.lead.iter().cloned()),
            }
            let Some(te) = te else {
                out.extend(oe.body.iter().cloned());
                continue;
            };
            let theirs = || moved(&te.body, tb.col, ob.col);
            out.extend(match p.plan.side {
                Some(_) if be.is_some_and(|(be, bc)| untouched(&oe.body, &te.body, &be.body, bc)) => theirs(),
                Some(Side::Ours) => oe.body.clone(),
                side => match self.inside(p, *list, (oe, ob.col, vo), be, (te, tb.col, vt)) {
                    Some(ls) => ls,
                    None if side == Some(Side::Theirs) => theirs(),
                    None => self.written(p, *list, ob.col, vo, vt)?,
                },
            });
        }
        out.extend(tail.unwrap_or_default());
        Some(out)
    }

    /// One key's or item's lines, put together from inside it.
    fn inside(&self, p: &Part, list: bool, (oe, oc, vo): (&Chunk, usize, &Yaml), be: Option<(&Chunk, usize)>, (te, tc, vt): (&Chunk, usize, &Yaml)) -> Option<Vec<String>> {
        p.plan.parts.as_ref()?;
        let value = |v: &Yaml, i: Option<usize>| if list { v.as_sequence()?.get(i?).cloned() } else { entry(v, i).map(|(_, v)| v) };
        let (ov, tv) = (value(vo, p.ours)?, value(vt, p.theirs)?);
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
        let base = be.and_then(|(c, col)| inner(c, col)).unwrap_or_default();
        let mut ls = self.container(&p.plan, (&inner(oe, oc)?, &ov), &base, (&inner(te, tc)?, &tv), false)?;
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
    fn written(&self, p: &Part, list: bool, col: usize, vo: &Yaml, vt: &Yaml) -> Option<Vec<String>> {
        if list {
            let at = |v: &Yaml, i: Option<usize>| i.and_then(|i| v.as_sequence()?.get(i)).cloned().unwrap_or(Yaml::Null);
            return self.style.lines(&Yaml::Sequence(vec![p.plan.value(&at(vo, p.ours), &at(vt, p.theirs))]), col);
        }
        let ((k, ov), (_, tv)) = (entry(vo, p.ours)?, entry(vt, p.theirs)?);
        let mut one = Mapping::new();
        one.insert(k, p.plan.value(&ov, &tv));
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
