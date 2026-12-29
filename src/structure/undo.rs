//! Undoing changes of structure: a move, a merge, or every one of them at once. All of it is laid out in memory first,
//! in every space it touches, and each space is checked there with the others as they would be: everything goes back, or
//! nothing does (0.4.38).

use super::moves::{item_in, take_out_of, Who};
use super::update::{rows_added, rows_changed_since, taken, text_at, without_rows};
use super::{count, errors, load, new_errors, shape, Move, Record, View, Ws, TRAILER};
use crate::mine::{self, Save};
use std::collections::HashMap;

type Files = Vec<(String, Option<String>)>;

/// What goes back in one space: one commit for each save taken out, the latest first, and the files after the last.
struct Back {
    space: String,
    v: View,
    tip: String,
    commits: Vec<(String, Files)>,
    files: Files,
}

/// The saves on the person's branch in one space that a change of structure made for these moves (each ends
/// `Lorefile-Move: <id>`), with the move of each: what brought it in or took it out, a rule pointed at its new home, and
/// what Update my branch or a choice wrote for it since.
pub(super) fn made_for(repo: &crate::branch::Repo, d: &crate::branch::Draft, ids: &[String]) -> Result<Vec<(String, String)>, String> {
    let range = format!("{}..{}", d.base, d.tip);
    let rows = crate::history::current().log(&repo.top, &crate::history::LogAsk { rev: &range, no_merges: true, ..Default::default() }, crate::history::How::Plumb)?;
    let of = |body: &str| body.lines().filter_map(|l| l.trim().strip_prefix(TRAILER)?.strip_prefix(": ")).find_map(|id| ids.iter().find(|i| *i == id).cloned());
    Ok(rows.iter().filter_map(|e| Some((mine::id_of(&e.id), of(&e.body)?))).collect())
}

/// One space as it is without what these moves put on the person's branch there. `Err` says what is in the way.
fn back(ws: &Ws, who: &Who, r: &Record, moves: &[&Move], ids: &[String], space: &str) -> Result<Option<Back>, String> {
    let v = View::of(ws, space, who.draft)?;
    let Some(d) = v.draft.clone() else { return Ok(None) };
    let made = made_for(&v.repo, &d, ids)?;
    let all: Vec<Save> = mine::saves(&v.repo, &d)?.into_iter().filter(|s| s.live()).collect();
    let mut saves: Vec<(Save, String)> = all.iter().filter_map(|s| made.iter().find(|(id, _)| *id == s.id).map(|(_, m)| (s.clone(), m.clone()))).collect();
    saves.sort_by_key(|(s, _)| std::cmp::Reverse(s.n));
    if saves.is_empty() {
        return Ok(None);
    }
    // a row it brought that was changed there since would stay there, and be here again too. Every row it ever brought: one
    // main's took the place of, or took out, is its too
    let mut joined: Vec<Move> = moves.iter().filter(|m| m.joined && m.to == space).map(|m| (*m).clone()).collect();
    for m in &mut joined {
        for (s, _) in saves.iter().filter(|(_, id)| *id == m.id) {
            let more = rows_added(&v, m, &s.before, s.commits.last().map(String::as_str).unwrap_or_default());
            m.rows.extend(more);
        }
    }
    for m in &joined {
        let Some((s, _)) = saves.iter().find(|(_, id)| *id == m.id) else { continue };
        let rows = rows_changed_since(&v, m, s.commits.last().map(String::as_str).unwrap_or_default());
        if !rows.is_empty() {
            return Err(format!("In {}, {} of {} changed after the move: set {} back first, then undo the move (nothing was undone)", space, rows, m.name, if rows.starts_with("row ") || rows.starts_with("1 ") { "it" } else { "them" }));
        }
    }
    let mut texts: HashMap<String, Option<String>> = v.repo.read(&d.tip, &saves.iter().flat_map(|(s, _)| s.files.clone()).collect::<Vec<_>>())?;
    let mut still: Vec<&Move> = r.moves.iter().filter(|m| m.from == space && !m.merge).collect();
    let mut commits: Vec<(String, Files)> = Vec::new();
    for (i, (s, id)) in saves.iter().enumerate() {
        let was = texts.clone();
        let undo: Vec<(&String, Option<String>, Option<String>)> = {
            let mut all = Vec::new();
            for st in s.steps.iter().rev() {
                let (mut before, mut after) = (v.repo.read(&st.parent, &st.files)?, v.repo.read(&st.commit, &st.files)?);
                all.extend(st.files.iter().map(|f| (f, after.remove(f).flatten(), before.remove(f).flatten())));
            }
            all
        };
        for (f, after, before) in undo {
            if let Ok(t) = mine::lay(texts.get(f).and_then(|t| t.as_deref()), after.as_deref(), before.as_deref(), f) {
                texts.insert(f.clone(), t);
                continue;
            }
            // no other save of the branch touches it: without this one it is as main has it
            if !all.iter().any(|x| x.files.contains(f) && !saves[..=i].iter().any(|(y, _)| y.id == x.id)) {
                texts.insert(f.clone(), text_at(&v.repo, &d.base, f));
                continue;
            }
            // changed there and set back since: what the move brought comes out as it is, however its text is written now
            let its: Vec<&&Move> = moves.iter().filter(|m| m.in_save == s.id && m.to_file == *f && !m.joined && !m.replaces).collect();
            let (now, came) = (texts.get(f).cloned().flatten().unwrap_or_default(), after.unwrap_or_default());
            if !its.is_empty() && its.iter().all(|m| item_in(&now, &m.kind, m.new_name()).is_some_and(|i| item_in(&came, &m.kind, m.new_name()) == Some(i))) {
                let names: Vec<(String, String)> = its.iter().map(|m| (m.kind.clone(), m.new_name().to_string())).collect();
                texts.insert(f.clone(), take_out_of(&now, f, &names, "", &|_, _| false)?);
                continue;
            }
            // rows that went into an entity that was there come out of it by their keys, whatever else changed around them
            let here: Vec<&Move> = joined.iter().filter(|m| m.to_file == *f).collect();
            if here.is_empty() {
                let name = moves.iter().find(|m| m.id == *id && (m.file == *f || m.to_file == *f)).or(moves.iter().find(|m| m.id == *id)).map(|m| m.name.as_str()).unwrap_or_default();
                return Err(format!("{} changed in {} after the move, in the same lines of {}: change it back there as the move left it, then undo the move (nothing was undone)", name, space, f));
            }
            let mut t = texts.get(f).cloned().flatten();
            for m in here {
                t = t.map(|t| without_rows(&v, &t, m)).transpose()?;
            }
            texts.insert(f.clone(), t);
        }
        let (back, stay): (Vec<&Move>, Vec<&Move>) = still.iter().copied().partition(|m| m.out_save == s.id);
        if !back.is_empty() {
            // what main changed in the old home since goes with what is put back there
            let began = crate::history::current().merge_base(&v.repo.top, &d.base, &s.before)?;
            let clash = |f: String| format!("{} changed on main in {} and on your branch, in the same lines of {}: this move can't be undone by itself (nothing was undone)", back[0].name, space, f);
            if began != d.base {
                let (then, now) = (v.repo.read(&began, &s.files)?, v.repo.read(&d.base, &s.files)?);
                for f in &s.files {
                    let (then, now) = (then.get(f).cloned().flatten(), now.get(f).cloned().flatten());
                    if then != now {
                        let t = mine::lay(now.as_deref(), then.as_deref(), texts.get(f).and_then(|t| t.as_deref()), f).map_err(clash)?;
                        texts.insert(f.clone(), t);
                    }
                }
            }
            // and one main has in another file now (Update my branch took it out there) is back in that one
            for f in back.iter().map(|m| &m.file).filter(|f| !s.files.contains(f)).collect::<std::collections::BTreeSet<_>>() {
                let main = text_at(&v.repo, &d.base, f);
                let all: Vec<&Move> = back.iter().chain(&stay).copied().collect();
                let t = mine::lay(v.text(f).as_deref(), taken(main.as_deref(), f, &all)?.as_deref(), taken(main.as_deref(), f, &stay)?.as_deref(), f).map_err(clash)?;
                texts.insert(f.clone(), t);
            }
        }
        still = stay;
        commits.push((mine::taken_out(s), texts.iter().filter(|(f, t)| was.get(*f) != Some(*t)).map(|(f, t)| (f.clone(), t.clone())).collect()));
    }
    Ok(Some(Back { space: space.to_string(), tip: d.tip, commits, files: texts.into_iter().collect(), v }))
}

/// Everything these moves put on the person's branch taken out again, in every space, or in none. Returns what a publish
/// that stopped half way had put on main already and so stays, in a sentence (empty when nothing had).
pub(super) fn take_out(ws: &Ws, who: &Who, r: &Record, ids: &[String]) -> Result<String, String> {
    let moves: Vec<&Move> = r.moves.iter().filter(|m| ids.contains(&m.id)).collect();
    // what it brought has to be there still
    if let Some((m, on)) = moves.iter().find_map(|m| Some((m, super::publish::moved_on(r, m).filter(|n| !ids.contains(&n.id))?))) {
        return Err(format!("{} moved on from {} to {}: undo that move first (nothing was undone)", m.new_name(), m.to, on.to));
    }
    // the old homes first, the new ones last; a space that is gone has nothing of theirs any more
    let all = moves.iter().filter(|m| !m.merge).map(|m| &m.from).chain(r.pointed.iter().filter(|p| ids.contains(&p.move_id)).map(|p| &p.space)).chain(moves.iter().map(|m| &m.to));
    let mut backs: Vec<Back> = Vec::new();
    let mut seen: Vec<&String> = Vec::new();
    for space in all.filter(|s| ws.dir_of(s).is_ok()) {
        if !seen.contains(&space) {
            seen.push(space);
            backs.extend(back(ws, who, r, &moves, ids, space)?);
        }
    }
    let after: Vec<_> = backs.iter().map(|b| (b.v.dir.clone(), b.v.with(&b.files))).collect();
    for b in &backs {
        let had = crate::compose::on_branch(who.draft, || errors(&b.v.dir, &b.v.with(&[])))?;
        let now = crate::compose::on_branch(who.draft, || crate::compose::as_if_all(&after, || errors(&b.v.dir, &b.v.with(&b.files))))?;
        if let Some(e) = new_errors(&had, &now).first() {
            return Err(format!("In {}, without it: {} {}. What you saved there since needs it: change that first, then undo (nothing was undone)", b.space, e.0, e.1.trim_end_matches('.')));
        }
    }
    let stays = published(ws, &moves, &backs);
    for (i, b) in backs.iter().enumerate() {
        let mut made = String::new();
        let wrote = ws.save(|| {
            let (_, repo) = ws.repo_of(&b.space)?;
            let d = crate::branch::draft(&repo, who.draft)?.ok_or("your branch there is gone")?;
            if d.tip == made {
                return Ok(()); // a bucket may run this again
            }
            if d.tip != b.tip {
                return Err("your branch changed while this was done (another tab, or your AI saved)".into());
            }
            let lock = crate::edit::repo_lock(&repo.top);
            let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
            made = d.tip.clone();
            for (message, files) in &b.commits {
                made = repo.commit(&made, &[&made], files, who.by, None, message)?;
            }
            repo.set(&d.refname, &made, Some(&d.tip))
        });
        if let Err(e) = wrote {
            let done: Vec<&str> = backs[..i].iter().map(|b| b.space.as_str()).collect();
            return Err(if done.is_empty() { format!("{}: look again and try once more (nothing was undone)", e) } else { format!("Undone in {}, not yet in {} ({}): press Undo again, and it goes on from there", done.join(" and "), b.space, e) });
        }
    }
    Ok(stays)
}

/// What a publish that stopped half way put on main at the new home already: undoing the move doesn't take it out.
fn published(ws: &Ws, moves: &[&Move], backs: &[Back]) -> String {
    let mut out: Vec<String> = Vec::new();
    for m in moves.iter().filter(|m| !m.in_save.is_empty()) {
        // still on the branch there: this undoes it
        if backs.iter().any(|b| b.space == m.to && b.commits.iter().any(|(words, _)| words.ends_with(&m.in_save))) {
            continue;
        }
        let Ok(v) = ws.repo_of(&m.to).and_then(|(_, repo)| Ok((repo.head()?, repo))) else { continue };
        let there = text_at(&v.1, &v.0, &m.to_file).and_then(|t| item_in(&t, &m.kind, m.new_name()));
        if there.is_some() {
            out.push(if m.joined { format!("{} of {} in {}", count(m.rows.len(), "row"), m.new_name(), m.to) } else { format!("{} in {}", m.new_name(), m.to) });
        }
    }
    if out.is_empty() { String::new() } else { format!(". Published already, so it stays there until somebody takes it out: {}", out.join(", ")) }
}

/// The record without these moves, and without what waited for them.
fn forget(ws: &Ws, who: &Who, ids: &[String], merged: &[String]) -> Result<(), String> {
    ws.record(who.draft, who.person, |r| {
        r.moves.retain(|m| !ids.contains(&m.id));
        r.pointed.retain(|p| !ids.contains(&p.move_id));
        r.merges.retain(|m| !merged.contains(&m.from));
        let left: Vec<_> = r.moves.iter().map(|m| (m.kind.clone(), m.name.clone(), m.from.clone())).collect();
        r.clashes.retain(|c| left.contains(&(c.kind.clone(), c.name.clone(), c.from.clone())));
        Ok(())
    })?;
    Ok(())
}

/// The ids of the moves `which` takes, each once.
fn ids_of(r: &Record, which: impl Fn(&Move) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in r.moves.iter().filter(|m| which(m)) {
        if !out.contains(&m.id) {
            out.push(m.id.clone());
        }
    }
    out
}

/// Undo one move (every definition moved in that change).
pub fn undo(ws: &Ws, who: &Who, id: &str) -> Result<String, String> {
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch changes no space's structure".into()) };
    let moved: Vec<&Move> = r.moves.iter().filter(|m| m.id == id).collect();
    let Some(first) = moved.first() else { return Err(format!("there is no move {} on your branch", id)) };
    if moved.iter().any(|m| m.merge) {
        return Err("that move is part of a merge: undo the merge instead".into());
    }
    shape::busy(ws, who.draft)?;
    let ids = [id.to_string()];
    let stays = take_out(ws, who, &r, &ids)?;
    forget(ws, who, &ids, &[])?;
    let what = format!("Undid the move of {} from {} to {}", count(moved.len(), "definition"), first.from, first.to);
    Ok(if stays.is_empty() { format!("{}: they are where they were, on your branch too", what) } else { format!("{} on your branch{}", what, stays) })
}

/// Undo a merge: what it moved is taken out of `into` on the branch, and the merge is gone from the record.
pub fn undo_merge(ws: &Ws, who: &Who, from: &str) -> Result<String, String> {
    shape::busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch merges no space".into()) };
    let Some(m) = r.merges.iter().find(|m| m.from == from) else { return Err(format!("your branch doesn't merge {}", from)) };
    let ids = ids_of(&r, |x| x.merge && x.from == from);
    let stays = take_out(ws, who, &r, &ids)?;
    forget(ws, who, &ids, &[from.to_string()])?;
    Ok(format!("Undid the merge of {} into {}{}", from, m.into, stays))
}

/// Undo what moved into or out of a space made on the branch, before it is taken away.
pub(super) fn undo_around(ws: &Ws, who: &Who, r: &Record, space: &str) -> Result<(), String> {
    if let Some(m) = r.merges.iter().find(|m| m.into == space || m.from == space) {
        return Err(format!("{} merges into {}: undo the merge first", m.from, m.into));
    }
    let ids = ids_of(r, |m| m.to == space || m.from == space);
    take_out(ws, who, r, &ids)?;
    forget(ws, who, &ids, &[])
}

/// Undo every change of structure on `who`'s branch: each move and merge undone, each space made on it taken away.
pub fn discard(ws: &Ws, who: &Who) -> Result<String, String> {
    shape::busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Ok("Your branch changes no space's structure".into()) };
    let ids = ids_of(&r, |_| true);
    let stays = take_out(ws, who, &r, &ids)?;
    forget(ws, who, &ids, &r.merges.iter().map(|m| m.from.clone()).collect::<Vec<_>>())?;
    let made: Vec<&String> = r.spaces.iter().filter(|s| !s.live).map(|s| &s.id).collect();
    for s in &made {
        shape::drop_space(ws, who, s)?;
    }
    ws.save(|| match load(ws.records, who.draft)? {
        Some((_, v)) => ws.records.remove(&super::name_of(who.draft), &v).map_err(|e| e.to_string()),
        None => Ok(()),
    })?;
    Ok(format!("Undid your branch's changes of structure: {}, {}, {}{}", count(ids_of(&r, |m| !m.merge).len(), "move"), count(r.merges.len(), "merge"), count(made.len(), "new space"), stays))
}
