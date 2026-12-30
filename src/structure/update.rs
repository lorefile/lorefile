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

pub(super) fn text_at(repo: &Repo, rev: &str, file: &str) -> Option<String> {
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

/// A moved definition as its old home has it at `rev`, and the file it is in there: the one it was moved out of, or
/// another one main put it in after `since` (a file renamed). A stub this branch published is taken for what it stands
/// for.
pub(super) fn item_on(repo: &Repo, rev: &str, m: &Move, since: &str) -> Option<(String, Mapping)> {
    let at = |f: &str| text_at(repo, rev, f).and_then(|t| item_in(&t, &m.kind, &m.name)).map(|i| (f.to_string(), strip_stub(i, &m.to)));
    at(&m.file).or_else(|| {
        let changed = if since.is_empty() || since == rev { Vec::new() } else { repo.changed(since, rev).ok()? };
        changed.iter().filter(|(f, gone)| !gone && (f.ends_with(".yaml") || f.ends_with(".yml"))).find_map(|(f, _)| at(f))
    })
}

fn at_rev(repo: &Repo, rev: &str, m: &Move) -> Option<Mapping> {
    item_on(repo, rev, m, &m.base).map(|(_, i)| i)
}

/// A file of the old home as main has it, with what the branch moved out of it taken out (or its stub left).
pub(super) fn taken(main: Option<&str>, file: &str, outs: &[&Move]) -> Result<Option<String>, String> {
    let mut text = main.map(str::to_string);
    for m in outs.iter().filter(|m| m.file == file) {
        let Some(t) = &text else { break };
        if item_in(t, &m.kind, &m.name).is_some() {
            text = moves::take_out_of(t, file, &[(m.kind.clone(), m.name.clone())], &m.to, &|_, _| m.stub)?;
        }
    }
    Ok(text)
}

/// Whether the branch still takes this definition out of its old home: a publish that got that far already took it out,
/// and what main has there now is no change of anybody else's.
fn takes_out(repo: &Repo, draft: &str, m: &Move) -> bool {
    let Ok(Some(d)) = branch::draft(repo, draft) else { return false };
    m.out_save.is_empty() || crate::mine::saves(repo, &d).map_or(true, |all| all.iter().any(|s| s.id == m.out_save && s.live()))
}

/// Where the branch began, when what a move took out of its old home was made on the branch and never on main there: what
/// main has under its name is somebody else's own, and stays. By the branch's history: it was there just before the move,
/// and not where the branch began (a save on top of something main added since brings the branch up to main first), nor
/// did a save of the branch put it on main since (a part of it was accepted, or a publish stopped): main's commit names the
/// saves it brought. What can't be read says it is main's.
pub(super) fn own_make(repo: &Repo, draft: &str, m: &Move) -> Option<String> {
    let d = branch::draft(repo, draft).ok()??;
    let saves = crate::mine::saves(repo, &d).ok()?;
    let out = saves.iter().position(|s| s.id == m.out_save)?;
    let before = &saves[out].before;
    let began = crate::history::current().merge_base(&repo.top, &d.head, before).ok()?;
    repo.read(&began, std::slice::from_ref(&m.file)).ok()?;
    repo.changed(before, &began).ok()?;
    let range = format!("{}..{}", began, d.head);
    let main = crate::history::current().log(&repo.top, &crate::history::LogAsk { rev: &range, first_parent: true, ..Default::default() }, crate::history::How::Plumb).ok()?;
    let ours = |body: &str| body.lines().filter_map(|l| l.split_once(" (")).any(|(id, _)| saves[..out].iter().any(|s| s.id == id));
    let joined = main.iter().filter(|e| ours(&e.body)).any(|e| changes(repo, e.parents.first().map_or("", |p| p), &e.id, m).is_some_and(|(_, now)| now.is_some()));
    (!joined && item_on(repo, before, m, &began).is_some() && item_on(repo, &began, m, before).is_none()).then_some(began)
}

/// What one commit made of what a move is about, in the space it left: before it and after it, when they differ.
fn changes(repo: &Repo, parent: &str, commit: &str, m: &Move) -> Option<(Option<Mapping>, Option<Mapping>)> {
    let at = |rev: &str, other: &str| item_on(repo, rev, m, other).map(|(_, i)| i);
    let (was, now) = (at(parent, commit), at(commit, parent));
    (was != now).then_some((was, now))
}

/// A space as main has it once a person's branch is published there: every file the branch writes, lined up with main, and
/// the definitions each holds.
pub(super) struct After {
    d: branch::Draft,
    files: Vec<(String, Option<String>)>,
    names: Vec<Names>,
    saves: Vec<crate::mine::Save>,
}

pub(super) fn after(repo: &Repo, draft: &str) -> Option<After> {
    let d = branch::draft(repo, draft).ok()??;
    let saves = crate::mine::saves(repo, &d).ok()?;
    // two that can't be lined up are refused for that: until then, the branch as it is
    let files = branch::lined_up(repo, &d).map(|l| l.files).unwrap_or_else(|_| d.files.clone());
    let names = files.iter().map(|(f, t)| t.as_deref().filter(|_| !crate::edit::is_trust_file(f)).map(names_in).unwrap_or_default()).collect();
    Some(After { d, files, names, saves })
}

/// What stays in a space of what a move took out of it.
pub(super) struct Stays {
    file: String,
    text: String,
    /// It isn't what main has, word for word: the branch changed it there, so whose it is now is for its person to say.
    /// Update takes out what main has, and nothing else.
    pub changed: bool,
}

/// Whether a space still has what a move took out of it once the branch is published: by the text it will have, and not by
/// how the branch was lined up (an AI's save does that too, and brings back what main added since the branch began, as does
/// a save beside it in one file). What the branch made there again, once it had taken main's out, is meant, and another thing
/// of the name that the move left there is none of it. Of a stub: the thing itself, or its rows.
pub(super) fn stays(repo: &Repo, a: &After, m: &Move) -> Option<Stays> {
    let whole = |t: &str| item_in(t, &m.kind, &m.name).is_some_and(|i| !m.stub || !i.contains_key("retired") || i.contains_key("instances"));
    let named = |names: &Names| names.iter().any(|(k, n)| *k == m.kind && *n == m.name);
    let moved = a.saves.iter().find(|s| s.id == m.out_save).and_then(|s| s.steps.last());
    let left = |f: &str| moved.and_then(|st| text_at(repo, &st.commit, f)).is_some_and(|t| whole(&t));
    let mine = a.files.iter().zip(&a.names).filter(|((f, _), n)| named(n) && !left(f)).find_map(|((f, t), _)| t.as_deref().filter(|t| whole(t)).map(|t| (f.clone(), t.to_string())));
    let (file, text) = mine.or_else(|| {
        let (f, _) = item_on(repo, &a.d.head, m, &m.base).filter(|(f, _)| !a.files.iter().any(|(g, _)| g == f))?;
        let t = text_at(repo, &a.d.head, &f).filter(|t| whole(t))?;
        Some((f, t))
    })?;
    let theirs = [&a.d.head, &m.base].map(|rev| item_on(repo, rev, m, &m.base).map(|(_, i)| i));
    let now = item_in(&text, &m.kind, &m.name)?;
    let rows = |i: &Mapping| i.get("instances").cloned();
    let as_main = theirs.iter().flatten().any(|t| *t == now || (m.stub && now.contains_key("retired") && rows(t) == rows(&now)));
    let mut changed = false;
    for st in a.saves.iter().skip_while(|s| s.id != m.out_save).skip(1).filter(|s| s.live()).flat_map(|s| &s.steps) {
        let Some((was, Some(now))) = changes(repo, &st.parent, &st.commit, m) else { continue };
        if was.is_none() {
            let began = crate::history::current().merge_base(&repo.top, &a.d.head, &st.parent).unwrap_or_default();
            if item_on(repo, &began, m, &st.parent).is_some() {
                return None;
            }
        }
        changed = !theirs.contains(&Some(now));
    }
    (!m.stub || !changed).then_some(Stays { file, text, changed: changed || !as_main })
}

/// What lining a space's branch up with main brought back of what moved out of it, taken out again (or its stub put back as
/// the move left it): their names. A commit that lines up, as `line_up_source` makes: no save of anybody's.
fn take_again(repo: &Repo, draft: &str, outs: &[&Move], by: &str) -> Result<Vec<String>, String> {
    let Some(a) = after(repo, draft).filter(|a| !a.d.behind()) else { return Ok(Vec::new()) };
    let mut all = a.files.clone();
    let mut names = Vec::new();
    for m in outs {
        let Some(s) = stays(repo, &a, m).filter(|s| !s.changed) else { continue };
        let at = all.iter().position(|(f, _)| *f == s.file).unwrap_or_else(|| {
            all.push((s.file.clone(), Some(s.text.clone())));
            all.len() - 1
        });
        // moved out twice, it is taken out once
        let Some(text) = all[at].1.clone().filter(|t| item_in(t, &m.kind, &m.name).is_some()) else { continue };
        let &(_, list, id_key, _) = moves::kind_of(&m.kind)?;
        all[at].1 = if m.stub {
            let step = a.saves.iter().find(|x| x.id == m.out_save).and_then(|x| x.steps.last());
            let Some(stub) = step.and_then(|st| st.files.iter().find_map(|f| item_in(&text_at(repo, &st.commit, f)?, &m.kind, &m.name))).filter(|i| i.contains_key("retired")) else { continue };
            Some(crate::patch::edit_item(&text, &s.file, list, id_key, &m.name, |x| {
                *x = stub;
                Ok(())
            })?)
        } else {
            moves::take_out_of(&text, &s.file, &[(m.kind.clone(), m.name.clone())], &m.to, &|_, _| false)?
        };
        names.push(m.name.clone());
    }
    if !names.is_empty() {
        let lock = crate::edit::repo_lock(&repo.top);
        let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
        let message = format!("Update the branch with {}, what moved out staying out", repo.main);
        let c = repo.commit(&a.d.head, &[&a.d.tip, &a.d.head], &all, by, None, &message)?;
        repo.set(&a.d.refname, &c, Some(&a.d.tip))?;
    }
    Ok(names)
}

/// What main has at the new home beside what a move put there on the branch, added there after it: a definition of the
/// moved one's name. Published, two things would be one. In a sentence without its full stop.
pub(super) fn both_have(ws: &Ws, draft: &str, m: &Move) -> Option<String> {
    let (_, repo) = ws.repo_of(&m.to).ok()?;
    let d = branch::draft(&repo, draft).ok()??;
    let save = crate::mine::saves(&repo, &d).ok()?.into_iter().find(|s| s.id == m.in_save && s.live())?;
    let there = Move { name: m.new_name().to_string(), file: m.to_file.clone(), ..m.clone() };
    let began = crate::history::current().merge_base(&repo.top, &d.head, &save.before).ok()?;
    let (_, item) = item_on(&repo, &d.head, &there, &began)?;
    // one the move took the place of was there before it; the very same one is no other
    let same = |rev: &str| at_rev(&repo, rev, &there).as_ref() == Some(&item);
    if m.replaces || at_rev(&repo, &save.before, &there).is_some() || same(save.commits.last()?) || same(&d.tip) {
        return None;
    }
    Some(format!("{} has {} {} on main too, added after your branch put {}'s there: undo the {}, settle which is which, and move it again", m.to, moves::a_kind(&m.kind), m.new_name(), m.from, if m.merge { "merge" } else { "move" }))
}

/// A clash in words, as Publish says it, without its full stop.
pub fn clash_words(c: &Clash) -> String {
    format!("{} was changed on main in {} and on your branch in {}: keep yours, or take main's", c.name, c.from, c.to)
}

/// Update my branch (Part 8): follow moves, then line every space it touches up with its main.
pub fn update(ws: &Ws, who: &Who) -> Result<Updated, String> {
    // allowed while a publish of this branch is stopped: a step refused because main moved needs it
    moves::finish(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let mut out = Updated::default();
    let mut bases: Vec<(Move, String, String)> = Vec::new(); // (move, new base, the file it is in there)
    // 1. a change on main to a moved definition follows it to its new home, unless the branch changed it there too
    for m in &r.moves {
        let Ok((_, repo)) = ws.repo_of(&m.from) else { continue };
        let head = repo.head()?;
        if m.base.is_empty() || head == m.base {
            continue;
        }
        let (was, now) = (at_rev(&repo, &m.base, m), item_on(&repo, &head, m, &m.base));
        // somebody else's own of that name stays there, and nothing of it comes here
        if now.is_some() && own_make(&repo, who.draft, m).is_some() {
            bases.push((m.clone(), head, m.file.clone()));
            continue;
        }
        bases.push((m.clone(), head.clone(), now.as_ref().map(|(f, _)| f.clone()).unwrap_or_else(|| m.file.clone())));
        let theirs = now.map(|(_, i)| i);
        // what a publish that got that far took out there is no change of anybody else's
        if was == theirs || !takes_out(&repo, who.draft, m) {
            continue;
        }
        let Some(theirs) = theirs else {
            if !m.merge {
                out.said.push(format!("{} was taken out of {} on main: your move of it waits for you (undo it, or keep it).", m.name, m.from));
            }
            continue;
        };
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
            out.said.push(format!("{}.", clash_words(&c)));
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
        for (m, b, f) in &bases {
            if let Some(x) = r.moves.iter_mut().find(|x| x.id == m.id && x.kind == m.kind && x.name == m.name) {
                (x.base, x.file) = (b.clone(), f.clone());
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
        // lined up, that space would hold two things of one name: it waits, as Publish does, and the move can be undone
        let both: Vec<String> = r.moves.iter().filter(|m| d.behind() && m.to == id).filter_map(|m| both_have(ws, who.draft, m)).collect();
        if !both.is_empty() {
            out.said.extend(both.into_iter().map(|w| format!("{}.", w)));
            continue;
        }
        // of what the branch made there itself, only the file it was in counts: what main has under its name stays
        let (own, outs): (Vec<&Move>, Vec<&Move>) = r.moves.iter().filter(|m| m.from == id && !m.merge).partition(|m| own_make(&repo, who.draft, m).is_some());
        // one save for each space, which reads its branch again (a bucket may run it again)
        let mut words = String::new();
        ws.save(|| {
            let Some(d) = branch::draft(&repo, who.draft)? else { return Ok(()) };
            if !d.behind() {
                return Ok(());
            }
            words = if outs.is_empty() && own.is_empty() { branch::update(&repo, &d, who.by)? } else { line_up_source(&repo, &d, &outs, &own, who.by)? };
            Ok(())
        })?;
        if !words.is_empty() {
            out.said.push(format!("{}: {}.", id, words.trim_end_matches('.')));
        }
        let gone: Vec<&Move> = outs.into_iter().filter(|m| !super::publish::back_home(&r, m)).collect();
        let mut again = Vec::new();
        ws.save(|| {
            again = take_again(&repo, who.draft, &gone, who.by)?;
            Ok(())
        })?;
        if !again.is_empty() && words.is_empty() {
            out.said.push(format!("{} {} out of {} again, as you moved {}.", again.join(", "), if again.len() == 1 { "is" } else { "are" }, id, if again.len() == 1 { "it" } else { "them" }));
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
    // by name in all the files that changed: one main put in another file is nothing new
    let files: Vec<(String, bool)> = repo.changed(base, &head)?.into_iter().filter(|(f, _)| (f.ends_with(".yaml") || f.ends_with(".yml")) && !crate::private::under_private(f)).collect();
    let had: Vec<(String, String)> = files.iter().flat_map(|(f, _)| names_in(&text_at(&repo, base, f).unwrap_or_default())).collect();
    Ok(files.iter().filter(|(_, gone)| !gone).flat_map(|(f, _)| names_in(&text_at(&repo, &head, f).unwrap_or_default())).filter(|n| !had.contains(n)).collect())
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
/// branch only took moved definitions out of, which is main's text now with them taken out again (or a stub). `own`: what
/// the branch made there itself and moved out, of which main has nothing.
fn line_up_source(repo: &Repo, d: &branch::Draft, outs: &[&Move], own: &[&Move], by: &str) -> Result<String, String> {
    // each in the file it was in when the branch was lined up last, and in the one main has it in now
    let holds = |rev: &str, f: &str, m: &Move| text_at(repo, rev, f).is_some_and(|t| item_in(&t, &m.kind, &m.name).is_some());
    let then: Vec<Move> = outs.iter().map(|m| Move { file: std::iter::once(&m.file).chain(d.files.iter().map(|(f, _)| f)).find(|f| holds(&d.base, f, m)).unwrap_or(&m.file).clone(), ..(*m).clone() }).collect();
    let now: Vec<Move> = then.iter().map(|m| Move { file: item_on(repo, &d.head, m, &d.base).map(|(f, _)| f).unwrap_or_else(|| m.file.clone()), ..m.clone() }).collect();
    let (then, now): (Vec<&Move>, Vec<&Move>) = (then.iter().collect(), now.iter().collect());
    let mut files: Vec<&String> = Vec::new();
    for m in then.iter().chain(&now).chain(own) {
        if !files.contains(&&m.file) {
            files.push(&m.file);
        }
    }
    let mut handled: Vec<(String, Option<String>)> = Vec::new();
    for f in files {
        let base = text_at(repo, &d.base, f);
        let mine = d.files.iter().find(|(g, _)| g == f).map(|(_, t)| t.clone()).unwrap_or_else(|| base.clone());
        // only a file the branch changed in no other way: else the usual line-up, which names a clash. A file with nothing
        // left in it (the `terms: []` a space starts with) is as good as none
        let has = |t: Option<&str>| t.filter(|t| moves::take_out_of(t, f, &[], "", &|_, _| false) != Ok(None)).map(normal);
        if has(taken(base.as_deref(), f, &then).ok().flatten().as_deref()) != has(mine.as_deref()) {
            continue;
        }
        let head = text_at(repo, &d.head, f);
        handled.push((f.clone(), taken(head.as_deref(), f, &now).unwrap_or(head)));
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

/// A clash, settled (Part 8): `mine` keeps the branch's text, `main` takes main's at the new home. The same name may wait
/// twice (two customers' Contact, each moved somewhere): `kind` and `from` say which, and without them a name that waits
/// more than once is refused.
pub fn settle(ws: &Ws, who: &Who, name: &str, kind: &str, from: &str, take: &str) -> Result<String, String> {
    super::shape::busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let which: Vec<&Clash> = r.clashes.iter().filter(|c| c.name == name && (kind.is_empty() || c.kind == kind) && (from.is_empty() || c.from == from)).collect();
    let c = match which.as_slice() {
        [] => return Err(format!("nothing about {}{} waits for a choice", name, if from.is_empty() { String::new() } else { format!(" from {}", from) })),
        [c] => (*c).clone(),
        many => return Err(format!("{} waits for {} choices ({}): say which with `kind` and `from`", name, many.len(), many.iter().map(|c| format!("the {} from {}", kind_words(&c.kind), c.from)).collect::<Vec<_>>().join(", "))),
    };
    // it may have moved on, or been renamed or taken out there, on the branch since
    // (the stub it left there when it moved on is no home of it: main's text over that would be one thing in two spaces)
    let there = |m: &Move| {
        let item = View::of(ws, &m.to, who.draft).ok()?.text(&m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name()));
        Some(item.filter(|i| super::publish::moved_on(&r, m).is_none_or(|n| strip_stub(i.clone(), &n.to) == *i)))
    };
    let gone = r.moves.iter().find(|m| m.name == c.name && m.kind == c.kind && m.from == c.from).is_some_and(|m| there(m).is_some_and(|i| i.is_none()));
    let words = match take {
        "main" if gone => return Err(format!("{} isn't in {} any more: undo your move of it, or keep yours (nothing was written)", name, c.to)),
        "mine" if gone => format!("Kept your branch as it is: {} isn't in {} any more, and what {} has of it on main goes when you publish", name, c.to, c.from),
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
        r.clashes.retain(|x| !(x.kind == c.kind && x.name == c.name && x.from == c.from));
        Ok(())
    })?;
    Ok(words)
}
