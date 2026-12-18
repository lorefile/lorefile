//! A move (Part 3): one change that keeps its identity. The definitions named leave one space and arrive in
//! another, each side one commit on the person's branch there, both naming the move; a retired stub stays where
//! something still names it; rules elsewhere that name it by reference are pointed at its new home. Checked in
//! both spaces like any save: an error refuses the whole move and nothing is written.

use super::{commit_on, count, errors, kind_words, new_errors, undo_commit, Move, Pointed, View, Ws, TRAILER};
use crate::ontology::{snake, Ontology};
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::HashMap;

/// Files a commit writes in one space: each with its new text, or `None` to remove it.
type Files = Vec<(String, Option<String>)>;

/// Who moves, for whom, and what they may do.
pub struct Who<'a> {
    /// The id of `drafts/<id>`.
    pub draft: &'a str,
    /// The person, by name ("Priya").
    pub person: &'a str,
    /// Who the commits say made them ("Priya via page").
    pub by: &'a str,
    /// Their role in a space, by id: `None` where it isn't there, to them (access per space, Part 4).
    pub role: &'a dyn Fn(&str) -> Option<crate::api::Role>,
    /// They may see private definitions (a person on the page does; an AI only with `include_private`).
    pub private: bool,
}

impl Who<'_> {
    /// Whether they may suggest in a space: Suggester or better.
    pub fn may(&self, id: &str) -> bool {
        (self.role)(id).is_some_and(|r| r >= crate::api::Role::Suggester)
    }

    /// Why they may not change `id` (`what`: "moved out of it"), in the sentence a space they can't open gets
    /// (the one an unknown space gets) or the one a Reader gets; `None` when they may.
    pub fn refusal(&self, id: &str, what: &str) -> Option<String> {
        match (self.role)(id) {
            None => Some(format!("no space named '{}'", id)),
            Some(r) if r < crate::api::Role::Suggester => Some(format!("{} can't suggest in {}, so nothing can be {}. (nothing was written)", self.person, id, what)),
            Some(_) => None,
        }
    }
}

/// How a move is asked for beyond what and where.
#[derive(Debug, Clone, Default)]
pub struct How {
    /// Part of a merge: nothing is taken out of `from` (it is archived whole at Publish).
    pub merge: bool,
    /// (kind, name) → the name it gets at the new home (a merge's "keep both").
    pub renames: HashMap<(String, String), String>,
    /// (kind, name) it replaces at the new home (a merge's "take theirs").
    pub replaces: Vec<(String, String)>,
}

/// What a move did.
#[derive(Debug, Clone)]
pub struct Done {
    pub id: String,
    pub moved: Vec<Move>,
    pub pointed: Vec<Pointed>,
    pub said: String,
}

/// The kinds a move takes, as promote's (#75): (word, list, id key, folder of a new file).
pub fn kind_of(kind: &str) -> Result<&'static (&'static str, &'static str, &'static str, &'static str), String> {
    crate::promote::kind_word(kind).ok_or_else(|| format!("a move takes an entity, a word (term), a metric, an action, a guardrail or a function; not `{}`", kind.trim()))
}

/// The definition `kind`/`name` in `ont`: its name as written and its file.
pub fn find(ont: &Ontology, kind: &str, name: &str) -> Option<(String, String)> {
    let n = name.trim();
    match kind {
        "entity" => ont.types.get(n).or_else(|| ont.types.values().find(|t| t.name.eq_ignore_ascii_case(n))).map(|t| (t.name.clone(), t.file.clone())),
        "term" => ont.glossary.iter().find(|g| g.term.eq_ignore_ascii_case(n)).map(|g| (g.term.clone(), g.file.clone())),
        "metric" => ont.metrics.get(n).map(|m| (m.name.clone(), m.file.clone())),
        "action" => ont.action(n).map(|a| (a.name.clone(), a.file.clone())),
        "guardrail" => ont.constraint(n).map(|c| (c.id.clone(), c.file.clone())),
        "function" => ont.functions.get(n).map(|f| (f.name.clone(), f.file.clone())),
        _ => None,
    }
}

/// Every definition of a space's own, of the kinds a move takes: (kind, name, file).
pub fn own(ont: &Ontology) -> Vec<(String, String, String)> {
    let mine = |f: &String| ont.layer_of(f).is_none();
    let mut out: Vec<(String, String, String)> = Vec::new();
    out.extend(ont.types.values().filter(|t| mine(&t.file)).map(|t| ("entity".to_string(), t.name.clone(), t.file.clone())));
    out.extend(ont.glossary.iter().filter(|g| mine(&g.file)).map(|g| ("term".to_string(), g.term.clone(), g.file.clone())));
    out.extend(ont.metrics.values().filter(|m| mine(&m.file)).map(|m| ("metric".to_string(), m.name.clone(), m.file.clone())));
    out.extend(ont.actions.values().filter(|a| mine(&a.file)).map(|a| ("action".to_string(), a.name.clone(), a.file.clone())));
    out.extend(ont.constraints.values().filter(|c| mine(&c.file)).map(|c| ("guardrail".to_string(), c.id.clone(), c.file.clone())));
    out.extend(ont.functions.values().filter(|f| mine(&f.file)).map(|f| ("function".to_string(), f.name.clone(), f.file.clone())));
    out
}

/// A definition's own text as a YAML mapping, read from a file's text.
pub fn item_in(text: &str, kind: &str, name: &str) -> Option<Mapping> {
    let &(_, list, id_key, _) = kind_of(kind).ok()?;
    let mut doc: Yaml = serde_yaml::from_str(text).ok()?;
    crate::patch::find_item(&mut doc, list, id_key, name).cloned()
}

/// Whether a file holds this one definition and nothing else (`entity: Order` at the top).
fn alone_in(text: &str, kind: &str, name: &str) -> bool {
    let Ok(&(_, list, id_key, _)) = kind_of(kind) else { return false };
    let Ok(doc) = serde_yaml::from_str::<Yaml>(text) else { return false };
    if doc.get(id_key).and_then(|v| v.as_str()) == Some(name) {
        return true;
    }
    doc.get(list).and_then(|l| l.as_sequence()).is_some_and(|s| s.len() == 1) && doc.as_mapping().is_some_and(|m| m.len() == 1)
}

/// The kinds `retired:` may stand on (format 5, D6): never a guardrail.
fn stubbable(kind: &str) -> bool {
    kind != "guardrail"
}

/// The reference a rule or a stub's `use:` names a definition by: `globex-eu:entity:Order`.
pub fn reference(space: &str, kind: &str, name: &str) -> String {
    let k = if kind == "term" { "word" } else { kind };
    format!("{}:{}:{}", space, k, name)
}

/// A file's text with these definitions taken out, or each made a retired stub pointing at `to` (`stub`):
/// `None` when nothing is left in the file.
pub fn take_out_of(text: &str, file: &str, items: &[(String, String)], to: &str, stub: &dyn Fn(&str, &str) -> bool) -> Result<Option<String>, String> {
    let mut doc: Yaml = serde_yaml::from_str(text).map_err(|e| format!("{} does not parse: {}", file, e))?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let retire = |m: &mut Mapping, kind: &str, name: &str| {
        let mut r = Mapping::new();
        r.insert("since".into(), Yaml::String(today.clone()));
        r.insert("use".into(), Yaml::String(reference(to, kind, name)));
        r.insert("reason".into(), Yaml::String(format!("Moved to {}.", to)));
        m.insert("retired".into(), Yaml::Mapping(r));
    };
    for (kind, name) in items {
        let &(_, list, id_key, _) = kind_of(kind)?;
        if doc.get(id_key).and_then(|v| v.as_str()) == Some(name.as_str()) {
            if stub(kind, name) {
                if let Some(m) = doc.as_mapping_mut() {
                    retire(m, kind, name);
                }
                continue;
            }
            return Ok(None);
        }
        let items = doc.get_mut(list).and_then(|l| l.as_sequence_mut()).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
        let at = items.iter().position(|i| i.get(id_key).and_then(|v| v.as_str()) == Some(name.as_str())).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
        if stub(kind, name) {
            if let Some(m) = items[at].as_mapping_mut() {
                retire(m, kind, name);
            }
        } else {
            items.remove(at);
        }
    }
    let empty = doc.as_mapping().is_some_and(|m| m.iter().all(|(_, v)| v.as_sequence().is_some_and(|s| s.is_empty())));
    if empty {
        return Ok(None);
    }
    Ok(Some(crate::patch::write_yaml(text, &doc)?))
}

/// `name` → `new` as a whole word in a definition's text (a merge's "keep both").
pub fn renamed(text: &str, name: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = text;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().last();
        let after = rest[i + name.len()..].chars().next();
        out.push_str(&rest[..i]);
        if before.is_some_and(word) || after.is_some_and(word) {
            out.push_str(name);
        } else {
            out.push_str(new);
        }
        rest = &rest[i + name.len()..];
    }
    out.push_str(rest);
    out
}

/// A free file name in a space as its branch has it: `types/order.yaml`, else `types/order-2.yaml` …
fn free(v: &View, taken: &[String], want: &str) -> String {
    let (stem, ext) = want.rsplit_once('.').map(|(s, e)| (s.to_string(), format!(".{}", e))).unwrap_or((want.to_string(), String::new()));
    std::iter::once(want.to_string()).chain((2..200).map(|n| format!("{}-{}{}", stem, n, ext))).find(|f| !taken.contains(f) && v.text(f).is_none()).unwrap_or_else(|| want.to_string())
}

/// Plan the files of a move: (the files at the new home, the files at the old home, each move's own file).
/// `items` are (kind, name as written, file in `from`).
#[allow(clippy::type_complexity)]
fn plan(vf: &View, vt: &View, items: &[(String, String, String)], how: &How) -> Result<(Vec<(String, Option<String>)>, Vec<(String, Vec<(String, String)>)>, HashMap<(String, String), String>), String> {
    let mut to_files: Vec<(String, Option<String>)> = Vec::new();
    let mut at: HashMap<(String, String), String> = HashMap::new();
    let pending = |files: &Vec<(String, Option<String>)>| -> HashMap<String, String> {
        let mut p: HashMap<String, String> = vt.draft.as_ref().map(|d| d.pending()).unwrap_or_default();
        for (f, t) in files {
            if let Some(t) = t {
                p.insert(f.clone(), t.clone());
            }
        }
        p
    };
    // by the file they are in, in the order asked
    let mut by_file: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (kind, name, file) in items {
        match by_file.iter_mut().find(|(f, _)| f == file) {
            Some((_, l)) => l.push((kind.clone(), name.clone())),
            None => by_file.push((file.clone(), vec![(kind.clone(), name.clone())])),
        }
    }
    for (file, list) in &by_file {
        let text = vf.text(file).ok_or_else(|| format!("{} could not be read in {}", file, vf.id))?;
        let whole = list.len() == 1 && alone_in(&text, &list[0].0, &list[0].1);
        for (kind, name) in list {
            let &(_, list_key, id_key, folder) = kind_of(kind)?;
            let new_name = how.renames.get(&(kind.clone(), name.clone())).cloned();
            let item = item_in(&text, kind, name).ok_or_else(|| format!("could not find `{}` inside {}", name, file))?;
            let mut item_yaml = Yaml::Mapping(item);
            if let Some(n) = &new_name {
                let t = renamed(&serde_yaml::to_string(&item_yaml).map_err(|e| e.to_string())?, name, n);
                item_yaml = serde_yaml::from_str(&t).map_err(|e| e.to_string())?;
            }
            let shown = new_name.clone().unwrap_or_else(|| name.clone());
            // "take theirs": the new home's own definition of the name, replaced where its file has it
            if how.replaces.contains(&(kind.clone(), name.clone())) {
                if let Some((n, f)) = find(&vt.ont, kind, name).filter(|(_, f)| vt.ont.layer_of(f).is_none()) {
                    let before = to_files.iter().find(|(g, _)| *g == f).and_then(|(_, t)| t.clone()).or_else(|| vt.text(&f)).ok_or_else(|| format!("{} could not be read in {}", f, vt.id))?;
                    let item_map = item_yaml.as_mapping().cloned().unwrap_or_default();
                    let after = crate::patch::edit_item(&before, &f, list_key, id_key, &n, |m| {
                        *m = item_map;
                        Ok(())
                    })?;
                    to_files.retain(|(g, _)| *g != f);
                    to_files.push((f.clone(), Some(after)));
                    at.insert((kind.clone(), name.clone()), f);
                    continue;
                }
            }
            if whole && new_name.is_none() {
                // the whole file, comments and all, where it was when that name is free
                let taken: Vec<String> = to_files.iter().map(|(f, _)| f.clone()).collect();
                let f = free(vt, &taken, file);
                to_files.push((f.clone(), Some(text.clone())));
                at.insert((kind.clone(), name.clone()), f);
                continue;
            }
            if folder.is_empty() {
                // a word or a guardrail joins a file of them the new home has
                let own = |f: &String| vt.ont.layer_of(f).is_none() && !crate::private::under_private(f);
                let existing = to_files.iter().find(|(f, t)| t.as_deref().is_some_and(|t| t.contains(&format!("{}:", list_key))) && own(f)).map(|(f, _)| f.clone()).or_else(|| if kind == "term" { vt.ont.glossary.iter().map(|g| g.file.clone()).find(own) } else { vt.ont.constraints.values().map(|c| c.file.clone()).find(own) });
                let p = pending(&to_files);
                let ws = crate::patch::Workspace { ont: &vt.ont, pending: &p };
                let f = existing.unwrap_or_else(|| ws.made(if kind == "term" { "glossary.yaml" } else { "constraints/rules.yaml" }));
                let (f, t) = crate::patch::append_list_item(&ws, &f, list_key, item_yaml)?;
                to_files.retain(|(g, _)| *g != f);
                to_files.push((f.clone(), Some(t)));
                at.insert((kind.clone(), name.clone()), f);
            } else {
                let slug = snake(&shown).replace('_', "-");
                let taken: Vec<String> = to_files.iter().map(|(f, _)| f.clone()).collect();
                let f = free(vt, &taken, &format!("{}/{}.yaml", folder, slug));
                let t = crate::patch::write_yaml("", &item_yaml)?;
                to_files.push((f.clone(), Some(t)));
                at.insert((kind.clone(), name.clone()), f);
            }
        }
    }
    Ok((to_files, by_file, at))
}

/// The rules in the workspace's other spaces that name one of these definitions of `from` by reference
/// (`defined("from:entity:Order")`): (space, file, rule id, the reference as written, its kind, its name).
#[allow(clippy::type_complexity)]
fn naming(ws: &Ws, draft: &str, from: &str, to: &str, items: &[(String, String, String)]) -> Vec<(String, String, String, String, String, String)> {
    let mut out = Vec::new();
    for (id, _) in ws.own() {
        // the two spaces of the move have their own commits of it: a rule there that names it by reference is left as
        // written (a stub keeps it true)
        if id == from || id == to {
            continue;
        }
        let Ok(v) = View::of(ws, &id, draft) else { continue };
        for c in v.ont.constraints.values() {
            if v.ont.layer_of(&c.file).is_some() {
                continue;
            }
            let Ok(p) = crate::rules::compile(&c.rule) else { continue };
            for (_, arg) in crate::rules::literal_calls(&p, &["defined", "accepted"]) {
                let Some((space, kind, name)) = crate::rules::parse_ref(&arg) else { continue };
                if !space.eq_ignore_ascii_case(from) {
                    continue;
                }
                let hit = items.iter().find(|(k, n, _)| n.eq_ignore_ascii_case(&name) && kind.as_deref().is_none_or(|kk| kk == k.as_str() || (kk == "word" && k == "term")));
                if let Some((k, n, _)) = hit {
                    out.push((id.clone(), c.file.clone(), c.id.clone(), arg.clone(), k.clone(), n.clone()));
                }
            }
        }
    }
    out
}

/// Move `items` (kind, name) from `from` to `to` on `who`'s branch (Part 3). Checked in both spaces; nothing is
/// written when anything is refused.
pub fn move_defs(ws: &Ws, who: &Who, items: &[(String, String)], from: &str, to: &str, how: &How) -> Result<Done, String> {
    let (from, to) = (from.trim(), to.trim());
    if items.is_empty() {
        return Err("say which definitions to move (names: [{kind, name}])".into());
    }
    if from == to {
        return Err(format!("{} is where they are: a move goes to another space", from));
    }
    for id in [from, to] {
        if let Some(no) = who.refusal(id, if id == from { "moved out of it" } else { "moved into it" }) {
            return Err(no);
        }
        ws.dir_of(id)?;
    }
    if super::publish::archived(ws.root, to) {
        return Err(format!("{} is archived: restore it first, or move them somewhere else (nothing was written)", to));
    }
    // a space that both gains and loses on one branch can't keep "never in neither" with one save each (decision 7)
    if let Some((r, _)) = super::load(ws.records, who.draft)? {
        let gains = |s: &str| r.moves.iter().any(|m| m.to == s);
        let loses = |s: &str| r.moves.iter().any(|m| m.from == s && !m.merge);
        if (!how.merge && gains(from)) || loses(to) {
            let s = if !how.merge && gains(from) { from } else { to };
            return Err(format!("{} both gains and loses definitions on your branch that way, and one Publish can't add before it removes inside one space: publish your branch first, then make this move (nothing was written)", s));
        }
        if let Some(m) = r.merges.iter().find(|m| m.from == to) {
            return Err(format!("{} is merged into {} on your branch: move them to {} instead (nothing was written)", to, m.into, m.into));
        }
    }
    let vf = View::of(ws, from, who.draft)?;
    let vt = View::of(ws, to, who.draft)?;
    if let Some(s) = vt.ont.newer_refusal().or_else(|| vf.ont.newer_refusal()) {
        return Err(s);
    }
    // each definition: found, this space's own, not kept in private/, private only for a caller who may see it
    let private = crate::private::PrivateSet::of(&vf.ont);
    let mut found: Vec<(String, String, String)> = Vec::new();
    for (k, n) in items {
        let &(kind, ..) = kind_of(k)?;
        let (name, file) = find(&vf.ont, kind, n).ok_or_else(|| format!("{} has no {} `{}` (nothing was written)", from, kind_words(kind), n.trim()))?;
        if found.iter().any(|(fk, fname, _)| fk == kind && *fname == name) {
            continue;
        }
        if let Some(base) = vf.ont.layer_of(&file) {
            return Err(format!("the {} {} comes from {}, not from {}: a move takes a space's own definitions (nothing was written)", kind_words(kind), name, base, from));
        }
        if crate::private::under_private(&file) {
            return Err(format!("the {} {} is kept in {}'s private/ folder, which never leaves that computer: move it by hand (nothing was written)", kind_words(kind), name, from));
        }
        if !who.private && private.is_private(private_kind(kind), &name) {
            return Err(format!("the {} {} is private in {}: a person moves it on the page (nothing was written)", kind_words(kind), name, from));
        }
        let at_home = how.renames.get(&(kind.to_string(), name.clone())).cloned().unwrap_or_else(|| name.clone());
        if !how.replaces.contains(&(kind.to_string(), name.clone())) {
            if let Some((there, f)) = find(&vt.ont, kind, &at_home) {
                let whose = vt.ont.layer_of(&f).map(|b| format!(" (from {})", b)).unwrap_or_default();
                return Err(format!("{} has a {} {} already{}: rename one first, or merge the spaces and choose (nothing was written)", to, kind_words(kind), there, whose));
            }
        }
        found.push((kind.to_string(), name, file));
    }
    let id = super::new_id("m");
    let base = vf.repo.head()?;
    let (to_files, by_file, at) = plan(&vf, &vt, &found, how)?;
    // the new home checks with them
    let before_t = errors(&vt.dir, &vt.with(&[]))?;
    let after_t = errors(&vt.dir, &vt.with(&to_files))?;
    let bad = new_errors(&before_t, &after_t);
    if let Some(e) = bad.first() {
        let hint = own(&vf.ont)
            .into_iter()
            .filter(|(k, n, _)| !found.iter().any(|(fk, fname, _)| fk == k && fname == n))
            .find(|(_, n, _)| e.1.contains(n.as_str()))
            .map(|(k, n, _)| format!(" {} stays in {}: move the {} {} too, or let {} build on {} (`uses:`).", n, from, kind_words(&k), n, to, from))
            .unwrap_or_default();
        return Err(format!("In {}, after the move: {} {}.{} (nothing was written)", to, e.0, e.1.trim_end_matches('.'), hint));
    }
    // the rules elsewhere that name them, and the spaces built on `from`: what a stub keeps working
    let names = naming(ws, who.draft, from, to, &found);
    let built_on = !crate::compose::built_on(&vf.dir).is_empty();
    let unseen: Vec<(String, String)> = names.iter().filter(|(s, ..)| !who.may(s)).map(|(_, _, _, _, k, n)| (k.clone(), n.clone())).collect();
    // the old home without them, or with stubs where something there still names them
    let mut from_files: Vec<(String, Option<String>)> = Vec::new();
    let mut stubs: Vec<(String, String)> = Vec::new();
    if !how.merge {
        let none = |_: &str, _: &str| false;
        let outs = |stub: &dyn Fn(&str, &str) -> bool| -> Result<Vec<(String, Option<String>)>, String> {
            let mut out = Vec::new();
            for (file, list) in &by_file {
                let text = vf.text(file).unwrap_or_default();
                out.push((file.clone(), take_out_of(&text, file, list, to, stub)?));
            }
            Ok(out)
        };
        let before_f = errors(&vf.dir, &vf.with(&[]))?;
        let plain = outs(&none)?;
        let after_f = errors(&vf.dir, &vf.with(&plain))?;
        let broken = new_errors(&before_f, &after_f);
        // a stub for what is still named in `from` (an error without it), for everything when a space builds on
        // `from`, and for what a rule the person can't change names
        let keep = |k: &str, n: &str| stubbable(k) && (built_on || unseen.iter().any(|(uk, un)| uk == k && un == n) || broken.iter().any(|e| e.1.contains(n)));
        from_files = if broken.is_empty() && !built_on && unseen.is_empty() { plain } else { outs(&keep)? };
        let after_s = errors(&vf.dir, &vf.with(&from_files))?;
        if let Some(e) = new_errors(&before_f, &after_s).first() {
            return Err(format!("In {}, without them: {} {}. Move what needs them too. (nothing was written)", from, e.0, e.1.trim_end_matches('.')));
        }
        for (k, n, _) in &found {
            if stubbable(k) && keep(k, n) {
                stubs.push((k.clone(), n.clone()));
            }
        }
    }
    // the rules the person may change, pointed at the new home on their branch
    let mut pointed: Vec<Pointed> = Vec::new();
    let mut point_files: Vec<(String, Files)> = Vec::new();
    for (space, file, rule, was, kind, name) in names.iter().filter(|(s, ..)| who.may(s)) {
        let new_name = how.renames.get(&(kind.clone(), name.clone())).cloned().unwrap_or_else(|| name.clone());
        let now = reference(to, kind, &new_name);
        let Ok(v) = View::of(ws, space, who.draft) else { continue };
        let entry = match point_files.iter_mut().find(|(s, _)| s == space) {
            Some(e) => e,
            None => {
                point_files.push((space.clone(), Vec::new()));
                point_files.last_mut().expect("just pushed")
            }
        };
        let current = entry.1.iter().find(|(f, _)| f == file).and_then(|(_, t)| t.clone()).or_else(|| v.text(file)).unwrap_or_default();
        if !current.contains(was.as_str()) {
            continue;
        }
        let changed = current.replace(was.as_str(), &now);
        entry.1.retain(|(f, _)| f != file);
        entry.1.push((file.clone(), Some(changed)));
        pointed.push(Pointed { space: space.clone(), file: file.clone(), rule: rule.clone(), was: was.clone(), now, move_id: id.clone(), save: String::new() });
    }
    // commit: the new home first, then the old one, then the rules pointed; a later part that fails undoes the earlier
    let names_words = |list: &[(String, String, String)]| list.iter().map(|(k, n, _)| format!("{} {}", kind_words(k), n)).collect::<Vec<_>>().join(", ");
    let what = names_words(&found);
    let trailer = format!("{}: {}", TRAILER, id);
    let mut done: Vec<(View, Option<String>, String)> = Vec::new();
    let undo_all = |done: &[(View, Option<String>, String)]| {
        for (v, was, now) in done.iter().rev() {
            undo_commit(v, who.draft, was.as_deref(), now);
        }
    };
    let msg_in = format!("Moved in: {} from {}\n\n{}", what, from, trailer);
    let (was, now) = commit_on(&vt, who.draft, &to_files, who.by, &msg_in)?;
    let in_save = crate::mine::id_of(&now);
    done.push((vt, was, now));
    let mut out_save = String::new();
    if !from_files.is_empty() {
        let msg_out = format!("Moved out: {} to {}\n\n{}", what, to, trailer);
        match commit_on(&vf, who.draft, &from_files, who.by, &msg_out) {
            Ok((was, now)) => {
                out_save = crate::mine::id_of(&now);
                done.push((vf, was, now));
            }
            Err(e) => {
                undo_all(&done);
                return Err(e);
            }
        }
    }
    for (space, files) in &point_files {
        let Ok(v) = View::of(ws, space, who.draft) else { continue };
        let msg = format!("Pointed at the new home: {} is in {} now\n\n{}", what, to, trailer);
        match commit_on(&v, who.draft, files, who.by, &msg) {
            Ok((was, now)) => {
                for p in pointed.iter_mut().filter(|p| p.space == *space) {
                    p.save = crate::mine::id_of(&now);
                }
                done.push((v, was, now));
            }
            Err(e) => {
                undo_all(&done);
                return Err(e);
            }
        }
    }
    let at_now = crate::proposals::now();
    let moved: Vec<Move> = found
        .iter()
        .map(|(k, n, f)| Move {
            id: id.clone(),
            kind: k.clone(),
            name: n.clone(),
            from: from.to_string(),
            to: to.to_string(),
            file: f.clone(),
            to_file: at.get(&(k.clone(), n.clone())).cloned().unwrap_or_default(),
            renamed: how.renames.get(&(k.clone(), n.clone())).cloned(),
            replaces: how.replaces.contains(&(k.clone(), n.clone())),
            stub: stubs.contains(&(k.clone(), n.clone())),
            merge: how.merge,
            by: who.by.to_string(),
            at: at_now.clone(),
            in_save: in_save.clone(),
            out_save: out_save.clone(),
            base: base.clone(),
        })
        .collect();
    let rec = super::change(ws.records, who.draft, who.person, |r| {
        r.moves.extend(moved.iter().cloned());
        r.pointed.extend(pointed.iter().cloned());
        r.not_now = None;
        Ok(())
    });
    if let Err(e) = rec {
        undo_all(&done);
        return Err(e);
    }
    let stub_words = if stubs.is_empty() { String::new() } else { format!("; {} stay{} in {} as a retired stub, since something still names {}", stubs.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "), if stubs.len() == 1 { "s" } else { "" }, from, if stubs.len() == 1 { "it" } else { "them" }) };
    let point_words = if pointed.is_empty() { String::new() } else { format!("; {} pointed at the new home", count(pointed.len(), "rule")) };
    let said = format!("Moved {} from {} to {} on your branch{}{}. Your AIs read them there now; everyone else reads main until you publish.", if found.len() == 1 { what.clone() } else { count(found.len(), "definition") }, from, to, stub_words, point_words);
    Ok(Done { id, moved, pointed, said })
}

fn private_kind(kind: &str) -> crate::private::Kind {
    use crate::private::Kind;
    match kind {
        "entity" => Kind::Entity,
        "term" => Kind::Word,
        "metric" => Kind::Metric,
        "action" => Kind::Action,
        "guardrail" => Kind::Guardrail,
        _ => Kind::Function,
    }
}

/// Undo one move (every definition moved in that change): its commits taken out of the person's branch in each
/// space, the old home's first, and its entries gone from the record.
pub fn undo(ws: &Ws, who: &Who, id: &str) -> Result<String, String> {
    let Some((r, _)) = super::load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let moved: Vec<&Move> = r.moves.iter().filter(|m| m.id == id).collect();
    let Some(first) = moved.first() else { return Err(format!("there is no move {} on your branch", id)) };
    if moved.iter().any(|m| m.merge) {
        return Err("that move is part of a merge: undo the merge instead".into());
    }
    let mut saves: Vec<(String, String)> = Vec::new();
    if !first.out_save.is_empty() {
        saves.push((first.from.clone(), first.out_save.clone()));
    }
    for p in r.pointed.iter().filter(|p| p.move_id == id && !p.save.is_empty()) {
        if !saves.iter().any(|(sp, sv)| *sp == p.space && *sv == p.save) {
            saves.push((p.space.clone(), p.save.clone()));
        }
    }
    saves.push((first.to.clone(), first.in_save.clone()));
    for (space, save) in &saves {
        let v = View::of(ws, space, who.draft)?;
        let Some(d) = &v.draft else { continue };
        let all = crate::mine::saves(&v.repo, d)?;
        if all.iter().any(|s| s.id == *save && s.live()) {
            crate::mine::take_out(&v.repo, d, save, who.by)?;
        }
    }
    let n = moved.len();
    let (from, to) = (first.from.clone(), first.to.clone());
    super::change(ws.records, who.draft, who.person, |r| {
        r.moves.retain(|m| m.id != id);
        r.pointed.retain(|p| p.move_id != id);
        Ok(())
    })?;
    Ok(format!("Undid the move of {} from {} to {}: they are where they were, on your branch too", count(n, "definition"), from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stub_keeps_the_definition_and_says_where_it_went() {
        let text = "terms:\n  - term: Globex week\n    means: Campaign\n    description: Monday to Sunday.\n  - term: ROAS\n    means: Campaign\n    description: Return on ad spend.\n";
        let items = vec![("term".to_string(), "Globex week".to_string())];
        let gone = take_out_of(text, "glossary.yaml", &items, "globex-eu", &|_, _| false).unwrap().unwrap();
        assert!(!gone.contains("Globex week") && gone.contains("ROAS"), "{}", gone);
        let stub = take_out_of(text, "glossary.yaml", &items, "globex-eu", &|_, _| true).unwrap().unwrap();
        assert!(stub.contains("use: globex-eu:word:Globex week") && stub.contains("Moved to globex-eu."), "{}", stub);
        let one = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n";
        assert_eq!(take_out_of(one, "types/order.yaml", &[("entity".into(), "Order".into())], "globex-eu", &|_, _| false).unwrap(), None, "a file of one definition goes");
        let kept = take_out_of(one, "types/order.yaml", &[("entity".into(), "Order".into())], "globex-eu", &|_, _| true).unwrap().unwrap();
        assert!(kept.contains("entity: Order") && kept.contains("use: globex-eu:entity:Order"), "{}", kept);
    }

    #[test]
    fn a_rename_changes_whole_words_only() {
        assert_eq!(renamed("entity: Order\nlinks to OrderLine and Order.", "Order", "OrderEu"), "entity: OrderEu\nlinks to OrderLine and OrderEu.");
    }
}
