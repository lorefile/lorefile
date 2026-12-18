//! A new space on a branch (Part 2), a split (Part 5) and a merge (Part 4), with the choices a merge waits for;
//! and undoing any of them, or the whole branch's structure.

use super::moves::{self, How, Who};
use super::{change, count, kind_words, load, Merge, NewSpace, Open, Same, View, Ws};
use std::collections::HashMap;

/// Refused while this branch is being published: nothing changes under a publish.
pub fn busy(ws: &Ws, draft: &str) -> Result<(), String> {
    match super::publish::current(ws)? {
        Some((p, _)) if p.draft == draft => Err(format!("{}: change nothing on it until it is finished", p.words())),
        _ => Ok(()),
    }
}

/// Make a space on `who`'s branch (Part 2): its folder with a blank manifest and its history begun, listed as on
/// their branch; it goes live at Publish, opened by `open` besides its maker, the owner and everybody set to every
/// space. `may_make`: access decision 14, worked out by the caller.
pub fn make_space(ws: &Ws, who: &Who, name: &str, open: Vec<Open>, may_make: bool) -> Result<NewSpace, String> {
    if !may_make {
        return Err(crate::access::NO_NEW_SPACE.into());
    }
    busy(ws, who.draft)?;
    let planned = ws.reg.lock().unwrap_or_else(|e| e.into_inner()).plan_space(name, "blank")?;
    let space = planned.make_by(who.by)?;
    if space.history.as_deref() != Some("on") {
        let _ = std::fs::remove_dir_all(&space.dir);
        return Err(format!("{} could not start a history of its own ({}), and a space on a branch needs one: nothing was made", space.id, space.history.clone().unwrap_or_default()));
    }
    let made = NewSpace { id: space.id.clone(), name: name.trim().to_string(), open, live: false };
    ws.reg.lock().unwrap_or_else(|e| e.into_inner()).add_space(space.clone());
    if let Err(e) = change(ws.records, who.draft, who.person, |r| {
        r.spaces.push(made.clone());
        r.not_now = None;
        Ok(())
    }) {
        let _ = std::fs::remove_dir_all(&space.dir);
        ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
        return Err(e);
    }
    Ok(made)
}

/// Take away a space made on `who`'s branch: every move into it undone first, then its folder, which nobody else
/// ever saw.
pub fn drop_space(ws: &Ws, who: &Who, id: &str) -> Result<String, String> {
    busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err(format!("{} is not on your branch", id)) };
    if !r.makes(id) {
        return Err(format!("{} is not a space made on your branch", id));
    }
    let groups: Vec<String> = r.moves.iter().filter(|m| m.to == id || m.from == id).map(|m| m.id.clone()).fold(Vec::new(), |mut v, g| {
        if !v.contains(&g) {
            v.push(g);
        }
        v
    });
    for g in groups {
        moves::undo(ws, who, &g)?;
    }
    let dir = ws.dir_of(id)?;
    change(ws.records, who.draft, who.person, |r| {
        r.spaces.retain(|s| s.id != id);
        Ok(())
    })?;
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{} could not be removed: {}", dir.display(), e))?;
    ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
    Ok(format!("Took {} away: it was on your branch only, so nobody else ever saw it", id))
}

/// Split (Part 5): a new space on the branch plus moves of the definitions named. Nothing is left made when the
/// move is refused.
pub fn split(ws: &Ws, who: &Who, from: &str, name: &str, open: Vec<Open>, items: &[(String, String)], may_make: bool) -> Result<(NewSpace, moves::Done), String> {
    if items.is_empty() {
        return Err("say which definitions go to the new space (names: [{kind, name}])".into());
    }
    if let Some(no) = who.refusal(from, "split") {
        return Err(no);
    }
    ws.dir_of(from)?;
    let made = make_space(ws, who, name, open, may_make)?;
    // the new space is theirs: on their own branch
    let role = |id: &str| if id == made.id { Some(crate::api::Role::Owner) } else { (who.role)(id) };
    let who2 = Who { draft: who.draft, person: who.person, by: who.by, role: &role, private: who.private };
    match moves::move_defs(ws, &who2, items, from, &made.id, &How::default()) {
        Ok(d) => Ok((made, d)),
        Err(e) => {
            let _ = drop_space(ws, &who2, &made.id);
            Err(e)
        }
    }
}

/// Merge `from` into `into` on `who`'s branch (Part 4): every definition of `from`'s own that `into` hasn't moves
/// now; each name both have waits for a choice; the people who open `from` and not `into` wait for a yes or no;
/// `from` is archived whole at Publish.
pub fn merge(ws: &Ws, who: &Who, from: &str, into: &str) -> Result<String, String> {
    let (from, into) = (from.trim(), into.trim());
    busy(ws, who.draft)?;
    if from == into {
        return Err("a space can't be merged into itself".into());
    }
    for id in [from, into] {
        if let Some(no) = who.refusal(id, "merged") {
            return Err(no);
        }
        ws.dir_of(id)?;
    }
    if super::publish::archived(ws.root, into) {
        return Err(format!("{} is archived: restore it first (nothing was written)", into));
    }
    if let Some((r, _)) = load(ws.records, who.draft)? {
        if r.merges.iter().any(|m| m.from == from) {
            return Err(format!("{} is merged already on your branch", from));
        }
        if r.makes(from) {
            return Err(format!("{} was made on your branch: take it away instead", from));
        }
        if r.moves.iter().any(|m| m.to == from) || r.merges.iter().any(|m| m.into == from) {
            return Err(format!("your branch moves things into {}: undo that first, then merge it", from));
        }
    }
    let vf = View::of(ws, from, who.draft)?;
    let vt = View::of(ws, into, who.draft)?;
    let base = vf.repo.head()?;
    let mine = moves::own(&vf.ont);
    let mut same: Vec<Same> = Vec::new();
    let mut go: Vec<(String, String)> = Vec::new();
    for (k, n, _) in &mine {
        if moves::find(&vt.ont, k, n).is_some() {
            same.push(Same { kind: k.clone(), name: n.clone(), choice: None, rename: None });
        } else {
            go.push((k.clone(), n.clone()));
        }
    }
    let people: Vec<String> = crate::team::list(ws.root).unwrap_or_default().into_iter().filter(|r| r.access.every_role().is_none() && r.access.role_in(from).is_some() && r.access.role_in(into).is_none()).map(|r| r.name).collect();
    let mut stays: Vec<String> = Vec::new();
    for (n, one) in [(vf.ont.sources.len(), "source"), (vf.ont.questions.len(), "known question"), (vf.ont.field_sets.len(), "field set")] {
        if n > 0 {
            stays.push(count(n, one));
        }
    }
    let done = if go.is_empty() { None } else { Some(moves::move_defs(ws, who, &go, from, into, &How { merge: true, ..Default::default() })?) };
    let merge = Merge { from: from.into(), into: into.into(), same: same.clone(), people: people.clone(), add_people: None, stays: stays.clone(), base };
    change(ws.records, who.draft, who.person, |r| {
        r.merges.push(merge.clone());
        Ok(())
    })?;
    let mut said = vec![format!("Merged {} into {} on your branch: {} move{}", from, into, count(go.len(), "definition"), if done.is_some() { "" } else { " (nothing to move)" })];
    if !same.is_empty() {
        said.push(format!("{} in both wait for your choice ({})", count(same.len(), "name"), same.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if !people.is_empty() {
        said.push(format!("{} open{} {} and not {}: say whether they get the same role there", people.join(", "), if people.len() == 1 { "s" } else { "" }, from, into));
    }
    if !stays.is_empty() {
        said.push(format!("{} stay in {} when it is archived at Publish", stays.join(", "), from));
    }
    Ok(said.join(". ") + ".")
}

/// A choice for one name both spaces of a merge have: `keep` (`into`'s stays), `take` (`from`'s replaces it), or
/// `both` (`from`'s moves as `rename`). Made once; undo the merge to choose again.
pub fn choose(ws: &Ws, who: &Who, from: &str, kind: &str, name: &str, choice: &str, rename: Option<&str>) -> Result<String, String> {
    busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch merges no space".into()) };
    let Some(m) = r.merges.iter().find(|m| m.from == from) else { return Err(format!("your branch doesn't merge {}", from)) };
    let Some(s) = m.same.iter().find(|s| s.kind == kind && s.name == name) else { return Err(format!("{} has no {} {} that {} has too", from, kind_words(kind), name, m.into)) };
    if s.choice.is_some() {
        return Err(format!("you chose for {} already: undo the merge to choose again", name));
    }
    let into = m.into.clone();
    let key = (kind.to_string(), name.to_string());
    let words = match choice {
        "keep" => format!("{} keeps its own {}; {}'s stays in the archived {}", into, name, from, from),
        "take" => {
            moves::move_defs(ws, who, std::slice::from_ref(&key), from, &into, &How { merge: true, replaces: vec![key.clone()], ..Default::default() })?;
            format!("{}'s {} replaces {}'s on your branch", from, name, into)
        }
        "both" => {
            let new = rename.map(str::trim).filter(|n| !n.is_empty()).ok_or("keep both needs the new name for the one that moves (rename)")?;
            let mut renames = HashMap::new();
            renames.insert(key.clone(), new.to_string());
            moves::move_defs(ws, who, std::slice::from_ref(&key), from, &into, &How { merge: true, renames, ..Default::default() })?;
            format!("{}'s {} moves into {} as {}", from, name, into, new)
        }
        other => return Err(format!("choose keep, take or both, not `{}`", other)),
    };
    change(ws.records, who.draft, who.person, |r| {
        if let Some(s) = r.merges.iter_mut().find(|m| m.from == from).and_then(|m| m.same.iter_mut().find(|s| s.kind == kind && s.name == name)) {
            s.choice = Some(choice.to_string());
            s.rename = rename.map(str::to_string).filter(|_| choice == "both");
        }
        Ok(())
    })?;
    Ok(edit_sentence(&words))
}

fn edit_sentence(s: &str) -> String {
    crate::edit::sentence(s)
}

/// The answer to a merge's people question.
pub fn people(ws: &Ws, who: &Who, from: &str, yes: bool) -> Result<String, String> {
    busy(ws, who.draft)?;
    let ((names, into), _) = change(ws.records, who.draft, who.person, |r| {
        let m = r.merges.iter_mut().find(|m| m.from == from).ok_or_else(|| format!("your branch doesn't merge {}", from))?;
        m.add_people = Some(yes);
        Ok((m.people.clone(), m.into.clone()))
    })?;
    Ok(if yes { format!("At Publish, {} get{} the same role in {} as in {}", names.join(", "), if names.len() == 1 { "s" } else { "" }, into, from) } else { format!("{} won't be added to {}", names.join(", "), into) })
}

/// Undo a merge: what it moved is taken out of `into` on the branch, and the merge is gone from the record.
pub fn undo_merge(ws: &Ws, who: &Who, from: &str) -> Result<String, String> {
    busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch merges no space".into()) };
    let Some(m) = r.merges.iter().find(|m| m.from == from).cloned() else { return Err(format!("your branch doesn't merge {}", from)) };
    let mut saves: Vec<String> = Vec::new();
    for x in r.moves.iter().filter(|x| x.merge && x.from == from && !x.in_save.is_empty()) {
        if !saves.contains(&x.in_save) {
            saves.push(x.in_save.clone());
        }
    }
    // the latest first, so none needs another taken out before it
    for save in saves.iter().rev() {
        let v = View::of(ws, &m.into, who.draft)?;
        let Some(d) = &v.draft else { break };
        let all = crate::mine::saves(&v.repo, d)?;
        if all.iter().any(|s| s.id == *save && s.live()) {
            crate::mine::take_out(&v.repo, d, save, who.by)?;
        }
    }
    let ids: Vec<String> = r.moves.iter().filter(|x| x.merge && x.from == from).map(|x| x.id.clone()).collect();
    change(ws.records, who.draft, who.person, |r| {
        r.merges.retain(|x| x.from != from);
        r.moves.retain(|x| !(x.merge && x.from == from));
        r.pointed.retain(|p| !ids.contains(&p.move_id));
        Ok(())
    })?;
    Ok(format!("Undid the merge of {} into {}", from, m.into))
}

/// Undo every change of structure on `who`'s branch: each move and merge undone, each space made on it taken away.
pub fn discard(ws: &Ws, who: &Who) -> Result<String, String> {
    busy(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Ok("Your branch changes no space's structure".into()) };
    for m in &r.merges {
        undo_merge(ws, who, &m.from)?;
    }
    let mut groups: Vec<String> = Vec::new();
    for m in r.moves.iter().filter(|m| !m.merge).rev() {
        if !groups.contains(&m.id) {
            groups.push(m.id.clone());
        }
    }
    for g in &groups {
        moves::undo(ws, who, g)?;
    }
    for s in r.spaces.iter().filter(|s| !s.live) {
        drop_space(ws, who, &s.id)?;
    }
    if let Some((_, v)) = load(ws.records, who.draft)? {
        let _ = ws.records.remove(&super::name_of(who.draft), &v);
    }
    Ok(format!("Undid your branch's changes of structure: {}, {}, {}", count(groups.len(), "move"), count(r.merges.len(), "merge"), count(r.spaces.iter().filter(|s| !s.live).count(), "new space")))
}
