//! Update my branch, following moves (Part 8, decision 11). Others keep working on `main` while a person
//! restructures: a change on main to a definition the branch moved follows it to its new home, unless the branch
//! changed it there too (a clash, both sides kept for a choice); new things in a space the branch splits stay
//! where they are and are named; new things in a space the branch merges away move too. Then each space's branch
//! is lined up with its main, a moved-out definition staying out.

use super::moves::{self, item_in, renamed, How, Who};
use super::{count, kind_words, load, Clash, Move, Record, View, Ws, TRAILER};
use crate::branch::{self, Repo};
use crate::join_rows::{hidden_key, listed, row_name};
use crate::schema::TypeDef;
use indexmap::IndexMap;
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

// ---- a move whose rows went into an entity that was there (0.4.38) ----------------------------------------------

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

/// Whether main changed a joined entity in its old home since the branch took its rows: Publish would take it out there
/// with what main added.
fn changed_since(ws: &Ws, draft: &str, m: &Move) -> bool {
    let Ok((_, repo)) = ws.repo_of(&m.from) else { return false };
    let Ok(head) = repo.head() else { return false };
    !m.base.is_empty() && head != m.base && at_rev(&repo, &m.base, m) != at_rev(&repo, &head, m) && takes_out(&repo, draft, m)
}

/// What main has at the new home beside what a move put there on the branch, added there after it: rows by the keys of
/// rows a joined move brought, or a definition of the moved one's name. Published, two things would be one, or one key
/// name two. In a sentence without its full stop.
pub(super) fn both_have(ws: &Ws, draft: &str, m: &Move) -> Option<String> {
    let (_, repo) = ws.repo_of(&m.to).ok()?;
    let d = branch::draft(&repo, draft).ok()??;
    let save = crate::mine::saves(&repo, &d).ok()?.into_iter().find(|s| s.id == m.in_save && s.live())?;
    let there = Move { name: m.new_name().to_string(), file: m.to_file.clone(), ..m.clone() };
    let began = crate::history::current().merge_base(&repo.top, &d.head, &save.before).ok()?;
    let (_, item) = item_on(&repo, &d.head, &there, &began)?;
    let what = if m.joined {
        let t = def_of(&yaml_of(&item))?;
        let rows = names_of(&t, &rows_there(&item, &t.key_properties(), &m.rows, true));
        if rows.is_empty() {
            return None;
        }
        format!("{} of {}", rows, m.new_name())
    } else {
        // one the move took the place of was there before it; the very same one is no other
        if m.replaces || at_rev(&repo, &save.before, &there).is_some() || at_rev(&repo, save.commits.last()?, &there).as_ref() == Some(&item) {
            return None;
        }
        format!("{} {}", moves::a_kind(&m.kind), m.new_name())
    };
    Some(format!("{} has {} on main too, added after your branch put {}'s there: undo the {}, settle which is which, and move it again", m.to, what, m.from, if m.merge { "merge" } else { "move" }))
}

/// Rows in words, by their keys ("row gx-1", "rows gx-1 and gx-2"), or counted when only some people may read the key.
fn names_of(t: &TypeDef, rows: &[Yaml]) -> String {
    let names: Vec<String> = rows.iter().filter_map(|r| serde_yaml::from_value::<IndexMap<String, Yaml>>(r.clone()).ok()).map(|r| row_name(&t.key_properties(), &r)).collect();
    match names.len() {
        0 => String::new(),
        n if hidden_key(t) => count(n, "row"),
        1 => format!("row {}", names[0]),
        _ => format!("rows {}", listed(&names)),
    }
}

/// What a move still waits for before it may be published: a second thing of its name at the new home, and for a joined
/// one a choice about what main changed in the old home since, or Update my branch, which asks for it. In a sentence
/// without its full stop.
pub fn waits(ws: &Ws, r: &Record, m: &Move) -> Option<String> {
    if !m.joined {
        return both_have(ws, &r.draft, m);
    }
    if let Some(c) = r.clashes.iter().find(|c| c.kind == m.kind && c.name == m.name && c.from == m.from) {
        return Some(clash_words(r, c));
    }
    if let Some(why) = both_have(ws, &r.draft, m) {
        return Some(why);
    }
    changed_since(ws, &r.draft, m).then(|| format!("{} changed on main in {} since your branch put its rows into {}: press Update my branch first", m.name, m.from, m.to))
}

/// The branch's move a clash is about, when its rows went into an entity that was there.
pub fn joined_of<'r>(r: &'r Record, c: &Clash) -> Option<&'r Move> {
    r.moves.iter().find(|m| m.joined && m.kind == c.kind && m.name == c.name && m.from == c.from)
}

fn def_of(yaml: &str) -> Option<TypeDef> {
    serde_yaml::from_str(yaml).ok()
}

/// How main's entity differs from what the branch took, each in words: rows only there, not the same there, no longer
/// there, and its definition. By key; counted when the key is one only some people may read.
fn main_against_mine(c: &Clash) -> Vec<String> {
    let (Some(main), Some(mine)) = (def_of(&c.main), def_of(&c.mine)) else { return vec!["it isn't the same any more".into()] };
    let mut keys = main.key_properties();
    if keys.is_empty() {
        keys = mine.key_properties();
    }
    let hidden = hidden_key(&main) || hidden_key(&mine);
    let by_key = |t: &TypeDef| -> IndexMap<String, IndexMap<String, Yaml>> { t.instances.iter().map(|r| (row_name(&keys, r).to_lowercase(), r.clone())).collect() };
    let (theirs, ours) = (by_key(&main), by_key(&mine));
    let named = |rows: Vec<&IndexMap<String, Yaml>>, says: &str| -> Option<String> {
        let names: Vec<String> = rows.iter().map(|r| row_name(&keys, r)).collect();
        match names.len() {
            0 => None,
            n if hidden || keys.is_empty() => Some(format!("{} {}", count(n, "row"), says)),
            1 => Some(format!("row {} {}", names[0], says)),
            _ => Some(format!("rows {} {}", listed(&names), says)),
        }
    };
    let mut out: Vec<String> = Vec::new();
    out.extend(named(theirs.iter().filter(|(k, _)| !ours.contains_key(*k)).map(|(_, r)| r).collect(), "only on main"));
    out.extend(named(theirs.iter().filter(|(k, r)| ours.get(*k).is_some_and(|o| o != *r)).map(|(_, r)| r).collect(), "not the same on main"));
    out.extend(named(ours.iter().filter(|(k, _)| !theirs.contains_key(*k)).map(|(_, r)| r).collect(), "no longer on main"));
    let shape = |y: &str| serde_yaml::from_str::<Mapping>(y).ok().map(|mut m| {
        m.remove("instances");
        m
    });
    if shape(&c.main) != shape(&c.mine) {
        out.push("its definition changed on main".into());
    }
    out
}

/// A clash in words, as Publish says it, without its full stop.
pub fn clash_words(r: &Record, c: &Clash) -> String {
    if joined_of(r, c).is_some() {
        return joined_words(c);
    }
    format!("{} was changed on main in {} and on your branch in {}: keep yours, or take main's", c.name, c.from, c.to)
}

/// A clash of a joined move in words.
pub fn joined_words(c: &Clash) -> String {
    if c.main.is_empty() {
        return format!("{} was taken out of {} on main after your branch put its rows into {}: keep yours, or take main's, which takes them out of {} too", c.name, c.from, c.to, c.to);
    }
    let what = main_against_mine(c);
    format!("{} changed on main in {} after your branch put its rows into {}{}: take main's, or keep yours and leave that behind", c.name, c.from, c.to, if what.is_empty() { String::new() } else { format!(" ({})", what.join("; ")) })
}

/// An entity's rows as they are at the new home, those a joined move brought (`its`) or the others.
fn rows_there(item: &Mapping, keys: &[String], took: &[String], its: bool) -> Vec<Yaml> {
    let took: Vec<String> = took.iter().map(|t| t.to_lowercase()).collect();
    let key = |r: &Yaml| serde_yaml::from_value::<IndexMap<String, Yaml>>(r.clone()).map(|r| row_name(keys, &r).to_lowercase()).unwrap_or_default();
    item.get("instances").and_then(|v| v.as_sequence()).into_iter().flatten().filter(|r| took.contains(&key(r)) == its).cloned().collect()
}

fn with_rows(mut item: Mapping, rows: Vec<Yaml>) -> Mapping {
    if rows.is_empty() {
        item.shift_remove("instances");
    } else {
        item.insert("instances".into(), Yaml::Sequence(rows));
    }
    item
}

/// The rows a joined move brought (`its`), or all the others, of its entity at the new home as the branch has it now: one
/// main added there since, by the same key, is main's (the branch may be lined up with it already).
fn rows_now(v: &View, item: &Mapping, keys: &[String], m: &Move, its: bool) -> Vec<Yaml> {
    let main = v.draft.as_ref().and_then(|d| text_at(&v.repo, &d.base, &m.to_file)).and_then(|t| item_in(&t, &m.kind, m.new_name())).map(|i| rows_there(&i, keys, &m.rows, true)).unwrap_or_default();
    let brought: Vec<Yaml> = rows_there(item, keys, &m.rows, true).into_iter().filter(|r| !main.contains(r)).collect();
    if its {
        return brought;
    }
    item.get("instances").and_then(|r| r.as_sequence()).into_iter().flatten().filter(|r| !brought.contains(r)).cloned().collect()
}

/// The entity at the new home, as the branch has it, and the fields its rows are told apart by.
fn its_home(v: &View, m: &Move) -> Result<(Mapping, Vec<String>), String> {
    let item = v.text(&m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name())).ok_or_else(|| format!("{} isn't in {} any more: undo your move of it (nothing was written)", m.name, m.to))?;
    let keys = v.ont.types.values().find(|t| t.name.eq_ignore_ascii_case(m.new_name())).map(|t| t.key_properties()).unwrap_or_default();
    Ok((item, keys))
}

/// The rows a joined move brought that somebody changed at the new home since the branch's save `at` put them there, in
/// words ("row gx-1"): undoing the move takes out what it brought, and these aren't that any more. Empty when none is.
pub(super) fn rows_changed_since(v: &View, m: &Move, at: &str) -> String {
    let Ok((now, keys)) = its_home(v, m) else { return String::new() };
    let brought = text_at(&v.repo, at, &m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name())).map(|i| rows_there(&i, &keys, &m.rows, true)).unwrap_or_default();
    let changed: Vec<Yaml> = rows_now(v, &now, &keys, m, true).into_iter().filter(|r| !brought.contains(r)).collect();
    v.ont.types.values().find(|t| t.name.eq_ignore_ascii_case(m.new_name())).map(|t| names_of(t, &changed)).unwrap_or_default()
}

/// The keys of the rows the entity at the new home gained from one commit to another.
pub(super) fn rows_added(v: &View, m: &Move, from: &str, to: &str) -> Vec<String> {
    let names = |rev: &str| -> Vec<String> { text_at(&v.repo, rev, &m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name())).and_then(|i| def_of(&yaml_of(&i))).map(|t| t.instances.iter().map(|r| row_name(&t.key_properties(), r)).collect()).unwrap_or_default() };
    let had = names(from);
    names(to).into_iter().filter(|n| !had.contains(n)).collect()
}

/// The new home's file without the rows a joined move brought.
pub(super) fn without_rows(v: &View, text: &str, m: &Move) -> Result<String, String> {
    let &(_, list, id_key, _) = moves::kind_of(&m.kind)?;
    let (_, keys) = its_home(v, m)?;
    crate::patch::edit_item(text, &m.to_file, list, id_key, m.new_name(), |x| {
        *x = with_rows(x.clone(), rows_now(v, x, &keys, m, false));
        Ok(())
    })
}

/// Main's rows put at the new home in place of those the branch took there, when they may join it by the rule a move
/// goes by (`join_rows`): else refused in the same words. Returns what was said, and the record's new rows and words.
fn take_mains_rows(ws: &Ws, who: &Who, m: &Move, c: &Clash) -> Result<(String, Vec<String>, String), String> {
    let (from_dir, repo) = ws.repo_of(&m.from)?;
    if at_rev(&repo, &repo.head()?, m).map(|i| yaml_of(&i)).unwrap_or_default() != c.main {
        return Err(format!("{} changed on main in {} again since: press Update my branch first (nothing was written)", m.name, m.from));
    }
    let v = View::of(ws, &m.to, who.draft)?;
    let (there, keys) = its_home(&v, m)?;
    // that one as it is without what this branch brought
    let bare = with_rows(there.clone(), rows_now(&v, &there, &keys, m, false));
    let without = vec![put_item(&v, m, &bare)?];
    let compiled = |v: &View, files: &[(String, Option<String>)]| crate::compose::on_branch(who.draft, || crate::edit::compile_many(&v.dir, &v.with(files))).map_err(|e| format!("{} does not load: {:#}", v.id, e));
    let at_home = compiled(&v, &without)?;
    let main = crate::edit::compile_many(&from_dir, &Default::default()).map_err(|e| format!("{} does not load: {:#}", m.from, e))?;
    let rows: Vec<Yaml> = serde_yaml::from_str::<Mapping>(&c.main).ok().and_then(|i| i.get("instances").and_then(|r| r.as_sequence()).cloned()).unwrap_or_default();
    if !c.main.is_empty() {
        // main may have made it something else since: a stub, rows read from a table
        if let Some(why) = crate::join_rows::stops(&main, &at_home, &m.name, who.private).filter(|_| !rows.is_empty()) {
            return Err(format!("{}'s {} on main can't go into {}'s ({}): keep yours, or undo the move (nothing was written)", m.from, m.name, m.to, why));
        }
        let list = crate::join_rows::differ(&main, &at_home, &m.name, who.private, &[]);
        if !list.is_empty() {
            return Err(format!("{} Settle these first, or keep yours. (nothing was written)", crate::join_rows::refusal(&m.from, &m.to, &m.name, &list)));
        }
    }
    let (n, names, kept) = (rows.len(), if rows.is_empty() { Vec::new() } else { crate::join_rows::row_names(&main, &m.name) }, if c.main.is_empty() { String::new() } else { crate::join_rows::kept(&main, &at_home, &m.name, &m.to) });
    let mut all = rows_there(&bare, &keys, &[], false);
    all.extend(rows);
    let file = vec![put_item(&v, m, &with_rows(bare, all))?];
    // checked as a move is: nothing new is wrong with them there
    let check = |files: &[(String, Option<String>)]| crate::compose::on_branch(who.draft, || super::errors(&v.dir, &v.with(files)));
    if let Some(e) = super::new_errors(&check(&[])?, &check(&file)?).first() {
        return Err(format!("In {}, with main's rows: {} {}. (nothing was written)", m.to, e.0, e.1.trim_end_matches('.')));
    }
    let msg = format!("Took main's {} {} from {}\n\n{}: {}", kind_words(&c.kind), c.name, c.from, TRAILER, m.id);
    let mut made = String::new();
    ws.save(|| super::commit_on(&v, who.draft, &file, who.by, &msg).map(|(_, c)| made = c))?;
    super::publish::pin_made(ws, who.draft, &m.to, &made)?;
    let said = if n == 0 { format!("{} has no rows of {} on main any more: those your branch put into {} are out of it", m.from, m.name, m.to) } else { format!("Main's {} of {} {} in {} now, in place of those your branch put there{}", count(n, "row"), m.name, if n == 1 { "is" } else { "are" }, m.to, if kept.is_empty() { String::new() } else { format!("; {}", kept) }) };
    Ok((said, names, kept))
}

/// Update my branch (Part 8): follow moves, then line every space it touches up with its main.
pub fn update(ws: &Ws, who: &Who) -> Result<Updated, String> {
    // allowed while a publish of this branch is stopped: a step refused because main moved needs it
    moves::finish(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let mut out = Updated::default();
    let mut bases: Vec<(Move, String, String)> = Vec::new(); // (move, new base, the file it is in there)
    let mut same_again: Vec<(String, String, String)> = Vec::new(); // (kind, name, from) of a choice nobody needs to make
    // 1. a change on main to a moved definition follows it to its new home, unless the branch changed it there too
    for m in &r.moves {
        let Ok((_, repo)) = ws.repo_of(&m.from) else { continue };
        let head = repo.head()?;
        if m.base.is_empty() || head == m.base {
            continue;
        }
        let (was, now) = (at_rev(&repo, &m.base, m), item_on(&repo, &head, m, &m.base));
        bases.push((m.clone(), head.clone(), now.as_ref().map(|(f, _)| f.clone()).unwrap_or_else(|| m.file.clone())));
        let theirs = now.map(|(_, i)| i);
        // what a publish that got that far took out there is no change of anybody else's
        if was == theirs || !takes_out(&repo, who.draft, m) {
            continue;
        }
        if m.joined {
            // its rows are in the new home's own entity: what main changed can't follow them there by itself, and the
            // branch takes the old one away, so it waits for a choice and is never lost
            let v = View::of(ws, &m.to, who.draft)?;
            let (there, keys) = its_home(&v, m).unwrap_or_default();
            // as the branch took it, whatever main did in between
            let took = r.clashes.iter().find(|c| c.kind == m.kind && c.name == m.name && c.from == m.from).and_then(|c| serde_yaml::from_str::<Mapping>(&c.mine).ok()).or(was).unwrap_or_default();
            let c = Clash { kind: m.kind.clone(), name: m.name.clone(), from: m.from.clone(), to: m.to.clone(), main: theirs.map(|t| yaml_of(&t)).unwrap_or_default(), mine: yaml_of(&with_rows(took, rows_now(&v, &there, &keys, m, true))) };
            if !c.main.is_empty() && main_against_mine(&c).is_empty() {
                // main came back to what the branch took: a choice that waited is about nothing now
                same_again.push((c.kind, c.name, c.from));
                continue;
            }
            out.said.push(format!("{}.", joined_words(&c)));
            out.clashes.push(c);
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
        r.clashes.retain(|x| !same_again.contains(&(x.kind.clone(), x.name.clone(), x.from.clone())));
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
        // lined up, that space would hold two rows of one key: it waits, as Publish does, and the move can be undone
        let both: Vec<String> = r.moves.iter().filter(|m| m.to == id).filter_map(|m| both_have(ws, who.draft, m)).collect();
        if !both.is_empty() {
            out.said.extend(both.into_iter().map(|w| format!("{}.", w)));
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
/// branch only took moved definitions out of, which is main's text now with them taken out again (or a stub).
fn line_up_source(repo: &Repo, d: &branch::Draft, outs: &[&Move], by: &str) -> Result<String, String> {
    // each in the file it was in when the branch was lined up last, and in the one main has it in now
    let holds = |rev: &str, f: &str, m: &Move| text_at(repo, rev, f).is_some_and(|t| item_in(&t, &m.kind, &m.name).is_some());
    let then: Vec<Move> = outs.iter().map(|m| Move { file: std::iter::once(&m.file).chain(d.files.iter().map(|(f, _)| f)).find(|f| holds(&d.base, f, m)).unwrap_or(&m.file).clone(), ..(*m).clone() }).collect();
    let now: Vec<Move> = then.iter().map(|m| Move { file: item_on(repo, &d.head, m, &d.base).map(|(f, _)| f).unwrap_or_else(|| m.file.clone()), ..m.clone() }).collect();
    let (then, now): (Vec<&Move>, Vec<&Move>) = (then.iter().collect(), now.iter().collect());
    let mut files: Vec<&String> = Vec::new();
    for m in then.iter().chain(&now) {
        if !files.contains(&&m.file) {
            files.push(&m.file);
        }
    }
    let mut handled: Vec<(String, Option<String>)> = Vec::new();
    for f in files {
        let base = text_at(repo, &d.base, f);
        let mine = d.files.iter().find(|(g, _)| g == f).map(|(_, t)| t.clone()).unwrap_or_else(|| base.clone());
        // only a file the branch changed in no other way: else the usual line-up, which names a clash
        if taken(base.as_deref(), f, &then).ok().flatten().as_deref().map(normal) != mine.as_deref().map(normal) {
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

/// A clash, settled (Part 8): `mine` keeps the branch's text, `main` takes main's at the new home. Where the branch put
/// the rows into an entity that was there, `mine` says what of main's is left behind, and `main` puts main's rows in
/// place of the ones it brought.
/// The same name may wait twice (two customers' Contact, each moved into one): `kind` and `from` say which, and without
/// them a name that waits more than once is refused.
pub fn settle(ws: &Ws, who: &Who, name: &str, kind: &str, from: &str, take: &str) -> Result<String, String> {
    super::shape::busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let which: Vec<&Clash> = r.clashes.iter().filter(|c| c.name == name && (kind.is_empty() || c.kind == kind) && (from.is_empty() || c.from == from)).collect();
    let c = match which.as_slice() {
        [] => return Err(format!("nothing about {}{} waits for a choice", name, if from.is_empty() { String::new() } else { format!(" from {}", from) })),
        [c] => (*c).clone(),
        many => return Err(format!("{} waits for {} choices ({}): say which with `kind` and `from`", name, many.len(), many.iter().map(|c| format!("the {} from {}", kind_words(&c.kind), c.from)).collect::<Vec<_>>().join(", "))),
    };
    let joined = joined_of(&r, &c).cloned();
    let mut now: Option<(Vec<String>, String)> = None;
    // it may have moved on, or been renamed or taken out there, on the branch since
    let gone = r.moves.iter().find(|m| m.name == c.name && m.kind == c.kind && m.from == c.from).is_some_and(|m| View::of(ws, &m.to, who.draft).is_ok_and(|v| its_home(&v, m).is_err()));
    let words = match (take, &joined) {
        ("mine", Some(m)) => {
            let what = main_against_mine(&c);
            let left = if c.main.is_empty() { format!("; main took {} out of {}", name, c.from) } else if what.is_empty() { String::new() } else { format!("; what main has in {} is left behind, and goes from there when you publish: {}", c.from, what.join("; ")) };
            if gone {
                format!("Kept your branch as it is: {} isn't in {} any more{}", name, m.to, left)
            } else {
                format!("Kept the rows of {} your branch put into {}{}", name, m.to, left)
            }
        }
        ("main", _) if gone => return Err(format!("{} isn't in {} any more: undo your move of it, or keep yours (nothing was written)", name, c.to)),
        ("main", Some(m)) => {
            let (said, rows, kept) = take_mains_rows(ws, who, m, &c)?;
            now = Some((rows, kept));
            said
        }
        ("mine", None) if gone => format!("Kept your branch as it is: {} isn't in {} any more, and what {} has of it on main goes when you publish", name, c.to, c.from),
        ("mine", None) => format!("Kept your {} in {}; main's change in {} stays behind", name, c.to, c.from),
        ("main", None) => {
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
        (other, _) => return Err(format!("take mine or main, not `{}`", other)),
    };
    ws.record(who.draft, who.person, |r| {
        r.clashes.retain(|x| !(x.kind == c.kind && x.name == c.name && x.from == c.from));
        if let (Some((rows, kept)), Some(j)) = (&now, &joined) {
            if let Some(m) = r.moves.iter_mut().find(|m| m.id == j.id && m.kind == j.kind && m.name == j.name) {
                m.rows = rows.clone();
                m.kept = kept.clone();
            }
        }
        Ok(())
    })?;
    Ok(words)
}
