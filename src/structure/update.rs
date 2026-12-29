//! Update my branch, following moves (Part 8, decision 11). Others keep working on `main` while a person
//! restructures: a change on main to a definition the branch moved follows it to its new home, unless the branch
//! changed it there too (a clash, both sides kept for a choice); new things in a space the branch splits stay
//! where they are and are named; new things in a space the branch merges away move too. Then each space's branch
//! is lined up with its main, a moved-out definition staying out.

use super::moves::{self, item_in, renamed, How, Who};
use super::{count, kind_words, load, Clash, Move, View, Ws, TRAILER};
use crate::branch::{self, Repo};
use serde_yaml::{Mapping, Value as Yaml};

/// Definitions by (kind, name).
type Names = Vec<(String, String)>;

/// What an update did, in sentences.
#[derive(Debug, Clone, Default)]
pub struct Updated {
    pub said: Vec<String>,
    pub clashes: Vec<Clash>,
    /// New things in a space the branch splits: (space, their names).
    pub new_things: Vec<(String, Vec<String>)>,
}

impl Updated {
    pub fn words(&self) -> String {
        if self.said.is_empty() {
            "Your branch already has everything on main".into()
        } else {
            self.said.join(" ")
        }
    }
}

fn text_at(repo: &Repo, rev: &str, file: &str) -> Option<String> {
    repo.read(rev, &[file.to_string()]).ok().and_then(|mut m| m.remove(file).flatten())
}

fn yaml_of(m: &Mapping) -> String {
    serde_yaml::to_string(&Yaml::Mapping(m.clone())).unwrap_or_default()
}

/// A definition's text with its name changed, as the new home has it (a merge's "keep both").
fn as_moved(m: &Move, item: Mapping) -> Mapping {
    match &m.renamed {
        Some(n) => serde_yaml::from_str::<Yaml>(&renamed(&yaml_of(&item), &m.name, n)).ok().and_then(|y| y.as_mapping().cloned()).unwrap_or(item),
        None => item,
    }
}

/// The new home's file with this definition replaced by `item`.
fn put_item(v: &View, m: &Move, item: &Mapping) -> Result<(String, Option<String>), String> {
    let &(_, list, id_key, _) = moves::kind_of(&m.kind)?;
    let before = v.text(&m.to_file).ok_or_else(|| format!("{} could not be read in {}", m.to_file, m.to))?;
    let item = item.clone();
    let after = crate::patch::edit_item(&before, &m.to_file, list, id_key, m.new_name(), |x| {
        *x = item;
        Ok(())
    })?;
    Ok((m.to_file.clone(), Some(after)))
}

/// Update my branch (Part 8): follow moves, then line every space it touches up with its main.
pub fn update(ws: &Ws, who: &Who) -> Result<Updated, String> {
    // allowed while a publish of this branch is stopped: a step refused because main moved needs it
    moves::finish(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let mut out = Updated::default();
    let mut bases: Vec<(String, String, String)> = Vec::new(); // (move id, name, new base)
    // 1. a change on main to a moved definition follows it to its new home, unless the branch changed it there too
    for m in &r.moves {
        let Ok((_, repo)) = ws.repo_of(&m.from) else { continue };
        let head = repo.head()?;
        if m.base.is_empty() || head == m.base {
            continue;
        }
        let item = |rev: &str| text_at(&repo, rev, &m.file).and_then(|t| item_in(&t, &m.kind, &m.name)).map(|i| strip_stub(i, &m.to));
        let (was, theirs) = (item(&m.base), item(&head));
        bases.push((m.id.clone(), m.name.clone(), head.clone()));
        if was == theirs {
            continue;
        }
        let Some(theirs) = theirs else {
            if !m.merge {
                out.said.push(format!("{} was taken out of {} on main: your move of it waits for you (undo it, or keep it).", m.name, m.from));
            }
            continue;
        };
        if m.joined {
            // its rows are in the new home's own entity: which of them changed is a person's to see
            out.said.push(format!("{} changed on main in {} after your branch put its rows into {}: check them there.", m.name, m.from, m.to));
            continue;
        }
        let v = View::of(ws, &m.to, who.draft)?;
        let mine = v.text(&m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name()));
        let (theirs_here, was_here) = (as_moved(m, theirs.clone()), was.clone().map(|w| as_moved(m, w)));
        if mine.as_ref() == Some(&theirs_here) {
            continue;
        }
        if mine == was_here {
            let file = put_item(&v, m, &theirs_here)?;
            let msg = format!("Followed main: the change to {} {} in {} follows it here\n\n{}: {}", kind_words(&m.kind), m.name, m.from, TRAILER, m.id);
            let mut made = String::new();
            ws.save(|| super::commit_on(&v, who.draft, std::slice::from_ref(&file), who.by, &msg).map(|(_, c)| made = c))?;
            super::publish::pin_made(ws, who.draft, &m.to, &made)?;
            out.said.push(format!("The change on main to {} in {} followed it to {}.", m.name, m.from, m.to));
        } else {
            let c = Clash { kind: m.kind.clone(), name: m.name.clone(), from: m.from.clone(), to: m.to.clone(), main: yaml_of(&theirs_here), mine: mine.map(|x| yaml_of(&x)).unwrap_or_default() };
            out.said.push(format!("{} was changed on main in {} and on your branch in {}: keep yours, or take main's.", m.name, m.from, m.to));
            out.clashes.push(c);
        }
    }
    // 2. new things since the branch began: named in a space it splits, moved in a space it merges away
    let mut seen: Vec<String> = Vec::new();
    for m in r.moves.iter().filter(|m| !m.merge) {
        if seen.contains(&m.from) {
            continue;
        }
        seen.push(m.from.clone());
        let base = r.moves.iter().filter(|x| x.from == m.from && !x.merge).map(|x| x.base.clone()).next().unwrap_or_default();
        let new = added_since(ws, &m.from, &base)?;
        if !new.is_empty() {
            out.said.push(format!("{} in {} since you started: {}. Move any?", count(new.len(), "new thing"), m.from, new.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")));
            out.new_things.push((m.from.clone(), new.into_iter().map(|(_, n)| n).collect()));
        }
    }
    let mut merge_bases: Vec<(String, String)> = Vec::new();
    for mg in &r.merges {
        let Ok((_, repo)) = ws.repo_of(&mg.from) else { continue };
        let head = repo.head()?;
        let new = added_since(ws, &mg.from, &mg.base)?;
        merge_bases.push((mg.from.clone(), head));
        if new.is_empty() {
            continue;
        }
        let vt = View::of(ws, &mg.into, who.draft)?;
        let (go, both): (Names, Names) = new.into_iter().partition(|(k, n)| moves::find(&vt.ont, k, n).is_none());
        if !go.is_empty() {
            moves::move_defs(ws, who, &go, &mg.from, &mg.into, &How { merge: true, ..Default::default() })?;
            out.said.push(format!("{} added to {} on main since you merged it moved into {} too.", count(go.len(), "definition"), mg.from, mg.into));
        }
        if !both.is_empty() {
            ws.record(who.draft, who.person, |r| {
                if let Some(x) = r.merges.iter_mut().find(|x| x.from == mg.from) {
                    for (k, n) in &both {
                        if !x.same.iter().any(|s| s.kind == *k && s.name == *n) {
                            x.same.push(super::Same { kind: k.clone(), name: n.clone(), choice: None, rename: None, move_id: None });
                        }
                    }
                }
                Ok(())
            })?;
            out.said.push(format!("{} added to {} since you merged it {} in {} too: choose for each.", both.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "), mg.from, if both.len() == 1 { "is" } else { "are" }, mg.into));
        }
    }
    // the record: where each move and merge is measured from now, and the clashes waiting
    let clashes = out.clashes.clone();
    ws.record(who.draft, who.person, |r| {
        for (id, name, b) in &bases {
            if let Some(x) = r.moves.iter_mut().find(|x| x.id == *id && x.name == *name) {
                x.base = b.clone();
            }
        }
        for (from, b) in &merge_bases {
            if let Some(x) = r.merges.iter_mut().find(|x| x.from == *from) {
                x.base = b.clone();
            }
        }
        for c in &clashes {
            r.clashes.retain(|x| !(x.kind == c.kind && x.name == c.name && x.from == c.from));
            r.clashes.push(c.clone());
        }
        Ok(())
    })?;
    // 3. each space it touches lined up with its main, what moved out staying out
    let (r, _) = load(ws.records, who.draft)?.ok_or("your branch changes no space's structure")?;
    for id in r.touched() {
        let Ok((_, repo)) = ws.repo_of(&id) else { continue };
        let Some(d) = branch::draft(&repo, who.draft)? else { continue };
        if !d.behind() {
            continue;
        }
        let outs: Vec<&Move> = r.moves.iter().filter(|m| m.from == id && !m.merge).collect();
        // one save for each space, which reads its branch again (a bucket may run it again)
        let mut words = String::new();
        ws.save(|| {
            let Some(d) = branch::draft(&repo, who.draft)? else { return Ok(()) };
            if !d.behind() {
                return Ok(());
            }
            words = if outs.is_empty() { branch::update(&repo, &d, who.by)? } else { line_up_source(&repo, &d, &outs, who.by)? };
            Ok(())
        })?;
        if !words.is_empty() {
            out.said.push(format!("{}: {}.", id, words.trim_end_matches('.')));
        }
    }
    Ok(out)
}

/// A stub's `retired:` taken off, so a stub left by this branch compares as the definition it stands for.
fn strip_stub(mut item: Mapping, to: &str) -> Mapping {
    let ours = item.get("retired").and_then(|r| r.get("use")).and_then(|u| u.as_str()).is_some_and(|u| u.split(':').next() == Some(to));
    if ours {
        item.remove("retired");
    }
    item
}

/// The definitions of a space's own on main now that it hadn't at `base`: (kind, name).
fn added_since(ws: &Ws, id: &str, base: &str) -> Result<Vec<(String, String)>, String> {
    if base.is_empty() {
        return Ok(Vec::new());
    }
    let (_, repo) = ws.repo_of(id)?;
    let head = repo.head()?;
    if head == base {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (file, gone) in repo.changed(base, &head)? {
        if gone || !(file.ends_with(".yaml") || file.ends_with(".yml")) || crate::private::under_private(&file) {
            continue;
        }
        let now = text_at(&repo, &head, &file).unwrap_or_default();
        let then = text_at(&repo, base, &file).unwrap_or_default();
        for (k, n) in names_in(&now) {
            if !names_in(&then).contains(&(k.clone(), n.clone())) {
                out.push((k, n));
            }
        }
    }
    Ok(out)
}

/// The definitions a file's text holds, of the kinds a move takes.
fn names_in(text: &str) -> Vec<(String, String)> {
    let Ok(doc) = serde_yaml::from_str::<Yaml>(text) else { return Vec::new() };
    let mut out = Vec::new();
    for &(kind, list, id_key, _) in crate::promote::KINDS.iter() {
        if let Some(n) = doc.get(id_key).and_then(|v| v.as_str()) {
            out.push((kind.to_string(), n.to_string()));
        }
        for i in doc.get(list).and_then(|l| l.as_sequence()).into_iter().flatten() {
            if let Some(n) = i.get(id_key).and_then(|v| v.as_str()) {
                out.push((kind.to_string(), n.to_string()));
            }
        }
    }
    out
}

/// Update my branch in a space things moved out of: every file lined up with main as usual, except a file the
/// branch only took moved definitions out of, which is main's text now with them taken out again (or a stub).
fn line_up_source(repo: &Repo, d: &branch::Draft, outs: &[&Move], by: &str) -> Result<String, String> {
    let mut handled: Vec<(String, Option<String>)> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for m in outs {
        if !files.contains(&m.file) {
            files.push(m.file.clone());
        }
    }
    for f in &files {
        let Some((_, mine)) = d.files.iter().find(|(g, _)| g == f) else { continue };
        let here: Vec<&&Move> = outs.iter().filter(|m| m.file == *f).collect();
        let items: Vec<(String, String)> = here.iter().map(|m| (m.kind.clone(), m.name.clone())).collect();
        let to = here[0].to.clone();
        let stub = |k: &str, n: &str| here.iter().any(|m| m.kind == k && m.name == n && m.stub);
        let (base, head) = (text_at(repo, &d.base, f), text_at(repo, &d.head, f));
        let expect = match &base {
            Some(b) => moves::take_out_of(b, f, &items, &to, &stub).ok().flatten(),
            None => None,
        };
        // only a file the branch changed in no other way: else the usual line-up, which names a clash
        if expect.as_deref().map(normal) != mine.as_deref().map(normal) {
            continue;
        }
        let now = match &head {
            Some(h) => moves::take_out_of(h, f, &items, &to, &stub).unwrap_or_else(|_| Some(h.clone())),
            None => None,
        };
        handled.push((f.clone(), now));
    }
    let mut rest = d.clone();
    rest.files.retain(|(f, _)| !handled.iter().any(|(h, _)| h == f));
    let lined = branch::lined_up(repo, &rest)?;
    let mut all = lined.files;
    all.extend(handled.iter().cloned());
    let lock = crate::edit::repo_lock(&repo.top);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let message = format!("Update the branch with {}, what moved out staying out", repo.main);
    let c = repo.commit(&d.head, &[&d.tip, &d.head], &all, by, None, &message)?;
    repo.set(&d.refname, &c, Some(&d.tip))?;
    let mut words = vec![format!("Your branch now has everything on {} as well, what moved out staying out", repo.main)];
    words.extend(lined.said);
    Ok(words.join(". "))
}

/// A YAML text read and written again, for comparing two texts that differ only in their style.
fn normal(t: &str) -> String {
    serde_yaml::from_str::<Yaml>(t).ok().and_then(|y| serde_yaml::to_string(&y).ok()).unwrap_or_else(|| t.to_string())
}

/// A clash, settled (Part 8): `mine` keeps the branch's text, `main` takes main's at the new home.
pub fn settle(ws: &Ws, who: &Who, name: &str, take: &str) -> Result<String, String> {
    super::shape::busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let Some(c) = r.clashes.iter().find(|c| c.name == name).cloned() else { return Err(format!("nothing about {} waits for a choice", name)) };
    let words = match take {
        "mine" => format!("Kept your {} in {}; main's change in {} stays behind", name, c.to, c.from),
        "main" => {
            let m = r.moves.iter().find(|m| m.name == c.name && m.kind == c.kind && m.from == c.from).ok_or("that move is no longer on your branch")?;
            let v = View::of(ws, &c.to, who.draft)?;
            let item: Mapping = serde_yaml::from_str::<Yaml>(&c.main).ok().and_then(|y| y.as_mapping().cloned()).ok_or("main's text could not be read")?;
            let file = put_item(&v, m, &item)?;
            let msg = format!("Took main's {} {} from {}\n\n{}: {}", kind_words(&c.kind), c.name, c.from, TRAILER, m.id);
            let mut made = String::new();
            ws.save(|| super::commit_on(&v, who.draft, std::slice::from_ref(&file), who.by, &msg).map(|(_, c)| made = c))?;
            super::publish::pin_made(ws, who.draft, &c.to, &made)?;
            format!("Took main's {} into {}", name, c.to)
        }
        other => return Err(format!("take mine or main, not `{}`", other)),
    };
    ws.record(who.draft, who.person, |r| {
        r.clashes.retain(|x| x.name != name);
        Ok(())
    })?;
    Ok(words)
}
