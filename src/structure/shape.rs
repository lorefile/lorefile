//! A new space on a branch (Part 2), a split (Part 5) and a merge (Part 4), with the choices a merge waits for;
//! and undoing any of them, or the whole branch's structure.

use super::moves::{self, How, Who};
use super::{count, kind_words, load, Merge, NewSpace, Open, Same, View, Ws};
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
/// space. `from`: `blank`, or `template:saas,services` (the business templates), whose files go on the person's
/// branch there in the same save. `may_make`: access decision 14, worked out by the caller.
///
/// Two saves: the record first (so the space is never seen by others before it says it is on a branch), then the
/// space itself; on a workspace kept in a bucket its list entry says `branch` and whose.
pub fn make_space(ws: &Ws, who: &Who, name: &str, open: Vec<Open>, may_make: bool, from: &str, builds_on: &[String]) -> Result<NewSpace, String> {
    if !may_make {
        return Err(crate::access::NO_NEW_SPACE.into());
    }
    busy(ws, who.draft)?;
    moves::finish(ws, who.draft)?;
    let from = from.trim();
    let templates = match from {
        "" | "blank" => None,
        t if t.starts_with("template:") => Some(crate::templates::parse_text(t)?),
        other => return Err(format!("a space on a branch starts blank or from templates (template:saas,services), not `{}`", other)),
    };
    let id = crate::spaces::slug(name);
    {
        let r = ws.reg.lock().unwrap_or_else(|e| e.into_inner());
        if id.is_empty() || r.info(&id).is_some() || ws.root.join(&id).exists() {
            return Err(format!("a space called '{}' already exists", id));
        }
        // what it builds on: spaces of this workspace (the page and the AI's routes check who opens them first)
        let archived = |b: &str| crate::workspace::is_archived(ws.root, b);
        if let Some(b) = builds_on.iter().find(|b| r.info(b.trim()).is_none() || archived(b.trim()) || crate::compose::beside(&ws.root.join(&id), b.trim()).is_none()) {
            return Err(format!("nothing to build on: no space named '{}' beside it", b.trim()));
        }
    }
    let made = NewSpace { id: id.clone(), name: name.trim().to_string(), open, live: false };
    ws.record(who.draft, who.person, |r| {
        if !r.spaces.iter().any(|s| s.id == made.id) {
            r.spaces.push(made.clone());
        }
        r.not_now = None;
        Ok(())
    })?;
    let listed = ws.listed();
    let made_it = ws.save(|| {
        // a bucket's retry finds the folder taken back out: look again before planning it
        ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
        if listed {
            crate::bucket::relist(ws.root, &id, |l| {
                l.state = crate::bucket::State::Branch;
                l.by = Some(who.person.to_string());
            })?;
        } else {
            // a plain folder's list says so too (one list, one meaning): a record that can't be read then hides the
            // space, never shows it (engineering review S3, security review S7)
            super::list_branch(ws.root, &id, Some(who.person))?;
        }
        // what it builds on ("Builds on", 0.4.32), on main with the space, as its name is
        let planned = ws.reg.lock().unwrap_or_else(|e| e.into_inner()).plan_space(name, "blank")?.building_on(builds_on);
        let space = planned.make_by(who.by)?;
        if space.history.as_deref() != Some("on") {
            let _ = std::fs::remove_dir_all(&space.dir);
            return Err(format!("{} could not start a history of its own ({}), and a space on a branch needs one: nothing was made", space.id, space.history.clone().unwrap_or_default()));
        }
        // called what the person typed, on main with the space (its id stays its folder's)
        if crate::spaces::titled(&space.dir, name).map_err(|e| format!("{:#}", e))? {
            crate::edit::join_history(&space.dir, who.by, &format!("Named {}", name.trim()))?;
        }
        ws.reg.lock().unwrap_or_else(|e| e.into_inner()).add_space(space.clone());
        // a template's files: on the person's branch in the new space, one commit, in this same save (one space)
        if let Some(names) = &templates {
            let mut files = template_files(&space.id, name.trim(), names)?;
            // a template writes its own ontology.yaml: it builds on what was asked too (reviews of 0.4.32)
            if !builds_on.is_empty() {
                for (f, t) in files.iter_mut() {
                    if f == "ontology.yaml" {
                        *t = t.as_deref().map(|t| crate::spaces::builds_on_first(t, builds_on));
                    }
                }
            }
            let (_, repo) = ws.repo_of(&space.id)?;
            super::commit_in(&repo, who.draft, &files, who.by, &format!("Started from the templates {}", names.join(" and ")))?;
        }
        Ok(())
    });
    if let Err(e) = made_it {
        let _ = ws.record(who.draft, who.person, |r| {
            r.spaces.retain(|s| s.id != id);
            Ok(())
        });
        let _ = std::fs::remove_dir_all(ws.root.join(&id));
        if !listed {
            let _ = super::list_branch(ws.root, &id, None);
        }
        ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
        return Err(e);
    }
    // team.json says version 2 while a branch makes a space, so an older Lorefile signs nobody in but the owner
    // (engineering review, S6)
    let _ = ws.save(|| {
        crate::team::write_again(ws.root);
        Ok(())
    });
    Ok(made)
}

/// The files the business templates `names` start a space with (`templates::write_new`, into a folder of its own).
fn template_files(id: &str, title: &str, names: &[String]) -> Result<Vec<(String, Option<String>)>, String> {
    let tmp = std::env::temp_dir().join(format!("lorefile-structure-template-{}-{}", std::process::id(), super::new_id("t")));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let out = crate::templates::write_new(&tmp, id, title, names).map_err(|e| format!("{:#}", e)).and_then(|rels| rels.into_iter().map(|rel| std::fs::read_to_string(tmp.join(&rel)).map(|t| (rel, Some(t))).map_err(|e| e.to_string())).collect::<Result<Vec<_>, String>>());
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

/// Take away a space made on `who`'s branch: every move into it undone first, then its folder, which nobody else
/// ever saw (on a bucket: archived, then taken off the list, which keeps its files and never uses its folder again).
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
    if ws.listed() {
        ws.save(|| {
            crate::bucket::relist(ws.root, id, |l| {
                l.state = crate::bucket::State::Archived;
                l.by = None;
            })
        })?;
        ws.save(|| crate::bucket::unlist(ws.root, id))?;
    } else if let Ok(dir) = ws.dir_of(id) {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{} could not be removed: {}", dir.display(), e))?;
        super::list_branch(ws.root, id, None)?;
    }
    ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
    ws.record(who.draft, who.person, |r| {
        r.spaces.retain(|s| s.id != id);
        Ok(())
    })?;
    let _ = ws.save(|| {
        crate::team::write_again(ws.root);
        Ok(())
    });
    Ok(format!("Took {} away: it was on your branch only, so nobody else ever saw it", id))
}

/// Split (Part 5): a new space on the branch plus moves of the definitions named. Nothing is left made when the
/// move is refused. `about`: one line on what the new space holds, its description (0.4.31); without one, where it
/// was split from. Its areas come with what moves, so it starts with none of its own.
#[allow(clippy::too_many_arguments)]
pub fn split(ws: &Ws, who: &Who, from: &str, name: &str, open: Vec<Open>, items: &[(String, String)], may_make: bool, about: Option<&str>, as_base: bool) -> Result<(NewSpace, moves::Done), String> {
    if items.is_empty() {
        return Err("say which definitions go to the new space (names: [{kind, name}])".into());
    }
    if let Some(no) = who.refusal(from, "split") {
        return Err(no);
    }
    ws.dir_of(from)?;
    // a shared base split out of an internal space makes what moves readable by a customer key: only an owner of that
    // space accepts it (reviews of 0.4.32)
    if as_base && (who.role)(from) != Some(crate::api::Role::Owner) && crate::workspace::internal(ws.root).unwrap_or_default().iter().any(|i| i == from) {
        return Err(format!("Only an owner of {} accepts a shared base split out of it, since a customer key may read what moves into the base. (nothing was written)", from));
    }
    let made = make_space(ws, who, name, open, may_make, "blank", &[])?;
    // what it holds, said in its description in place of a blank space's placeholder (0.4.31); a split that can't say
    // it still goes
    let about = about.map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).unwrap_or_else(|| format!("Split from {}.", from.trim()));
    let _ = ws.save(|| {
        let dir = ws.dir_of(&made.id)?;
        if crate::spaces::described_for_split(&dir, &about).map_err(|e| format!("{:#}", e))? {
            crate::edit::join_history(&dir, who.by, &format!("Described {}", made.id))?;
        }
        Ok(())
    });
    // the new space is theirs: on their own branch
    let role = |id: &str| if id == made.id { Some(crate::api::Role::Owner) } else { (who.role)(id) };
    let who2 = Who { draft: who.draft, person: who.person, by: who.by, role: &role, private: who.private };
    // a shared base split out (0.4.32): `from` builds on the new space, first, and keeps no stub of what moved
    match moves::move_defs(ws, &who2, items, from, &made.id, &How { as_base, ..Default::default() }) {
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
            same.push(Same { kind: k.clone(), name: n.clone(), choice: None, rename: None, move_id: None });
        } else {
            go.push((k.clone(), n.clone()));
        }
    }
    let people: Vec<String> = crate::team::list(ws.root).unwrap_or_default().into_iter().filter(|r| r.access.every_role().is_none() && r.access.role_in(from).is_some() && r.access.role_in(into).is_none()).map(|r| r.name).collect();
    moves::finish(ws, who.draft)?;
    let done = if go.is_empty() { None } else { Some(moves::move_defs(ws, who, &go, from, into, &How { merge: true, ..Default::default() })?) };
    // its sources are copied into `into` (those `into` has of the same name are its own); what stays in the archive
    let copied: Vec<String> = done.as_ref().map(|d| d.moved.iter().flat_map(|m| m.copied.clone()).collect()).unwrap_or_default();
    let left = vf.ont.sources.values().filter(|s| vf.ont.layer_of(&s.file).is_none() && !copied.contains(&s.connection) && !vt.ont.sources.contains_key(&s.connection)).count();
    let mut stays: Vec<String> = Vec::new();
    for (n, one) in [(left, "source"), (vf.ont.questions.len(), "known question"), (vf.ont.field_sets.len(), "field set")] {
        if n > 0 {
            stays.push(count(n, one));
        }
    }
    let merge = Merge { from: from.into(), into: into.into(), same: same.clone(), people: people.clone(), add_people: None, stays: stays.clone(), base };
    ws.record(who.draft, who.person, |r| {
        if !r.merges.iter().any(|m| m.from == merge.from) {
            r.merges.push(merge.clone());
        }
        Ok(())
    })?;
    let mut said = vec![format!("Merged {} into {} on your branch: {} move{}", from, into, count(go.len(), "definition"), if done.is_some() { "" } else { " (nothing to move)" })];
    if !copied.is_empty() {
        said.push(format!("The source{} {} {} copied into {}", if copied.len() == 1 { "" } else { "s" }, copied.join(", "), if copied.len() == 1 { "is" } else { "are" }, into));
    }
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
/// `both` (`from`'s moves as `rename`). It may be changed until Publish: the move an earlier choice made is taken back
/// out first.
pub fn choose(ws: &Ws, who: &Who, from: &str, kind: &str, name: &str, choice: &str, rename: Option<&str>) -> Result<String, String> {
    busy(ws, who.draft)?;
    moves::finish(ws, who.draft)?;
    let Some((r, _)) = load(ws.records, who.draft)? else { return Err("your branch merges no space".into()) };
    let Some(m) = r.merges.iter().find(|m| m.from == from) else { return Err(format!("your branch doesn't merge {}", from)) };
    let Some(s) = m.same.iter().find(|s| s.kind == kind && s.name == name).cloned() else { return Err(format!("{} has no {} {} that {} has too", from, kind_words(kind), name, m.into)) };
    if !matches!(choice, "keep" | "take" | "both") {
        return Err(format!("choose keep, take or both, not `{}`", choice));
    }
    let new = rename.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    if choice == "both" && new.is_none() {
        return Err("keep both needs the new name for the one that moves (rename)".into());
    }
    if s.choice.as_deref() == Some(choice) && (choice != "both" || s.rename == new) {
        return Ok(format!("{} is chosen that way already", name));
    }
    let into = m.into.clone();
    let key = (kind.to_string(), name.to_string());
    // an earlier choice that moved it: taken back out of `into` first, one save
    if let Some(earlier) = s.move_id.clone() {
        let save = r.moves.iter().find(|x| x.id == earlier).map(|x| x.in_save.clone()).unwrap_or_default();
        if !save.is_empty() {
            ws.save(|| {
                let (_, repo) = ws.repo_of(&into)?;
                let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Ok(()) };
                if crate::mine::saves(&repo, &d)?.iter().any(|x| x.id == save && x.live()) {
                    crate::mine::take_out(&repo, &d, &save, who.by)?;
                }
                Ok(())
            })?;
        }
        ws.record(who.draft, who.person, |r| {
            r.moves.retain(|x| x.id != earlier);
            r.pointed.retain(|p| p.move_id != earlier);
            Ok(())
        })?;
    }
    let (words, moved) = match choice {
        "keep" => (format!("{} keeps its own {}; {}'s stays in the archived {}", into, name, from, from), None),
        "take" => {
            let d = moves::move_defs(ws, who, std::slice::from_ref(&key), from, &into, &How { merge: true, replaces: vec![key.clone()], ..Default::default() })?;
            (format!("{}'s {} replaces {}'s on your branch", from, name, into), Some(d.id))
        }
        _ => {
            let n = new.clone().unwrap_or_default();
            let mut renames = HashMap::new();
            renames.insert(key.clone(), n.clone());
            let d = moves::move_defs(ws, who, std::slice::from_ref(&key), from, &into, &How { merge: true, renames, ..Default::default() })?;
            (format!("{}'s {} moves into {} as {}", from, name, into, n), Some(d.id))
        }
    };
    ws.record(who.draft, who.person, |r| {
        if let Some(s) = r.merges.iter_mut().find(|m| m.from == from).and_then(|m| m.same.iter_mut().find(|s| s.kind == kind && s.name == name)) {
            s.choice = Some(choice.to_string());
            s.rename = new.clone().filter(|_| choice == "both");
            s.move_id = moved.clone();
        }
        Ok(())
    })?;
    Ok(edit_sentence(&words))
}

/// Take a save out of `who`'s own branch in `space`, from the banner (a save the space's policy holds would stop a
/// Publish half way: security review, S5). Only in a space its change of structure touches, and never one of the
/// change's own saves (a move's, a pointed rule's, Update's).
pub fn take_out(ws: &Ws, who: &Who, r: &super::Record, space: &str, save: &str) -> Result<String, String> {
    let save = save.trim();
    if !r.touched().iter().any(|s| s == space) || !crate::mine::is_id(save) {
        return Err(format!("there is no save {} on your branch in a space your change of spaces touches", save));
    }
    let ours = r.moves.iter().any(|m| m.in_save == save || m.out_save == save) || r.pointed.iter().any(|p| p.save == save);
    let (_, repo) = ws.repo_of(space)?;
    let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Err(format!("you have no branch in {}", space)) };
    let all = crate::mine::saves(&repo, &d)?;
    let Some(s) = all.iter().find(|s| s.id == save && s.live()) else { return Err(format!("there is no save {} on your branch in {}", save, space)) };
    if ours || super::card::ours(&s.summary) {
        return Err("that save is part of your change of spaces: undo the move instead".into());
    }
    let words = s.summary.clone();
    ws.save(|| {
        let (_, repo) = ws.repo_of(space)?;
        let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Ok(()) };
        if crate::mine::saves(&repo, &d)?.iter().any(|x| x.id == save && x.live()) {
            crate::mine::take_out(&repo, &d, save, who.by)?;
        }
        Ok(())
    })?;
    // the publish in progress, if any, goes on without it
    Ok(format!("Took \u{201c}{}\u{201d} out of your branch in {}: it stays there, out of what is published; bring it back on {}'s Publish screen once your change of spaces is published", words, space, space))
}

fn edit_sentence(s: &str) -> String {
    crate::edit::sentence(s)
}

/// The answer to a merge's people question.
pub fn people(ws: &Ws, who: &Who, from: &str, yes: bool) -> Result<String, String> {
    busy(ws, who.draft)?;
    let ((names, into), _) = ws.record(who.draft, who.person, |r| {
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
    // the latest first, so none needs another taken out before it; one save each
    for save in saves.iter().rev() {
        ws.save(|| {
            let (_, repo) = ws.repo_of(&m.into)?;
            let Some(d) = crate::branch::draft(&repo, who.draft)? else { return Ok(()) };
            if crate::mine::saves(&repo, &d)?.iter().any(|s| s.id == *save && s.live()) {
                crate::mine::take_out(&repo, &d, save, who.by)?;
            }
            Ok(())
        })?;
    }
    let ids: Vec<String> = r.moves.iter().filter(|x| x.merge && x.from == from).map(|x| x.id.clone()).collect();
    ws.record(who.draft, who.person, |r| {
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
    ws.save(|| match load(ws.records, who.draft)? {
        Some((_, v)) => ws.records.remove(&super::name_of(who.draft), &v).map_err(|e| e.to_string()),
        None => Ok(()),
    })?;
    Ok(format!("Undid your branch's changes of structure: {}, {}, {}", count(groups.len(), "move"), count(r.merges.len(), "merge"), count(r.spaces.iter().filter(|s| !s.live).count(), "new space")))
}
