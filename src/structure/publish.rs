//! Publish, in an order that never loses anything (Part 6, decision 10): new spaces go live; moved definitions
//! are added at their new homes; they are taken out of their old ones; renames and the rest; merged-away spaces
//! are archived. Each step is one space's save. A "publish in progress" record at the workspace's level
//! (`publishing.json`) is written before the first step and after each one, so any server can finish a publish
//! another began: each step is checked against what is there before it runs again.

use super::{count, load, records::Swap, Record, View, Ws};
use crate::api::Role;
use crate::branch;
use crate::edit::EditConfig;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The record of a publish in progress.
pub const NAME: &str = "publishing.json";

/// A publish in progress: whose branch, who publishes it, and its steps.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Publishing {
    pub version: u32,
    pub draft: String,
    pub person: String,
    /// Who publishes it: the person, or whoever accepted it.
    pub by: String,
    pub started: String,
    pub steps: Vec<Step>,
    /// Why it stopped, the last time a step was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

/// One step: one space's save.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// `live`, `add`, `remove`, `rest`, `archive`
    pub what: String,
    pub space: String,
    #[serde(default)]
    pub done: bool,
}

impl Step {
    pub fn words(&self) -> String {
        match self.what.as_str() {
            "live" => format!("{} goes live", self.space),
            "add" => format!("add what moves into {}", self.space),
            "remove" => format!("take what moved out of {}", self.space),
            "archive" => format!("archive {}", self.space),
            _ => format!("publish {}", self.space),
        }
    }
}

impl Publishing {
    pub fn done(&self) -> usize {
        self.steps.iter().filter(|s| s.done).count()
    }

    /// "Publishing… 2 of 4 steps".
    pub fn words(&self) -> String {
        format!("Publishing {}'s branch… {} of {} steps", self.person, self.done(), self.steps.len())
    }
}

/// The publish in progress, and its version.
pub fn current(ws: &Ws) -> Result<Option<(Publishing, String)>, String> {
    let Some((text, v)) = ws.records.read(NAME)? else { return Ok(None) };
    let p: Publishing = serde_json::from_str(&text).map_err(|e| format!("the publish in progress could not be read: {}", e))?;
    Ok(Some((p, v)))
}

fn save(ws: &Ws, p: &Publishing, was: Option<&str>) -> Result<String, Swap> {
    let text = serde_json::to_string_pretty(p).map_err(|e| Swap::Failed(e.to_string()))? + "\n";
    ws.records.write(NAME, &text, was)
}

// ---- archive: the access lane's (Part 14), or a bucket's list (slice B) ---------------------------------------
//
// On a workspace kept in a bucket the list of spaces says which is archived (`bucket::listed`, state `archived`); on a
// plain folder the access lane's list does (`workspace::is_archived`). The two must not be read for each other: on a
// bucket `.lorefile/spaces.json` is slice B's list.

/// Whether the space `id` is archived; a list that can't be read says yes (fail closed).
pub fn archived(root: &Path, id: &str) -> bool {
    match crate::bucket::listed(root) {
        Some(list) => list.iter().any(|l| l.id == id && l.state == crate::bucket::State::Archived),
        None => crate::workspace::is_archived(root, id),
    }
}

/// Archive the space `id` (one save): hidden from everybody but the owner, nothing deleted. On a bucket its list
/// entry says so; on a plain folder the access lane's `workspace::archive` (with its log line), which refuses a space
/// another builds on, as `problems` says before the first step.
pub fn archive(root: &Path, id: &str, by: &str) -> Result<String, String> {
    if archived(root, id) {
        return Ok(format!("{} is archived already", id));
    }
    if crate::bucket::listed(root).is_some() {
        crate::bucket::relist(root, id, |l| {
            l.state = crate::bucket::State::Archived;
            l.by = None;
        })?;
        return Ok(format!("archived {}", id));
    }
    crate::workspace::archive(root, id, by)
}

// ---- before the first step --------------------------------------------------------------------------------------

/// What stops a branch's structure from being published now, each in a sentence (Part 6's "refused before step 1").
pub fn problems(ws: &Ws, r: &Record) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in &r.clashes {
        out.push(format!("{} was changed on main in {} and on your branch in {}: keep yours, or take main's", c.name, c.from, c.to));
    }
    for m in &r.merges {
        for s in m.same.iter().filter(|s| s.choice.is_none()) {
            out.push(format!("{} has a {} {} too: keep {}'s, take {}'s, or keep both", m.into, super::kind_words(&s.kind), s.name, m.into, m.from));
        }
        let on = crate::workspace::built_on(ws.root, &m.from);
        if !on.is_empty() {
            out.push(format!("{} build{} on {}, which the merge archives: take `uses:` out of {} first, or merge {} too", on.join(", "), if on.len() == 1 { "s" } else { "" }, m.from, if on.len() == 1 { "it" } else { "them" }, if on.len() == 1 { "it" } else { "them" }));
        }
        if !m.people.is_empty() && m.add_people.is_none() {
            out.push(format!("{} open{} {} and not {}: give them the same role in {}, or not?", m.people.join(", "), if m.people.len() == 1 { "s" } else { "" }, m.from, m.into, m.into));
        }
        if let Ok(v) = View::of(ws, &m.from, &r.draft) {
            let moved: Vec<(&str, &str)> = r.moves.iter().filter(|x| x.merge && x.from == m.from).map(|x| (x.kind.as_str(), x.name.as_str())).collect();
            let new: Vec<String> = super::moves::own(&v.ont).into_iter().filter(|(k, n, _)| !moved.contains(&(k.as_str(), n.as_str())) && !m.same.iter().any(|s| s.kind == *k && s.name == *n)).map(|(_, n, _)| n).collect();
            if !new.is_empty() {
                out.push(format!("{} has {} since your last Update my branch ({}): update first, so they move too", m.from, count(new.len(), "new thing"), new.join(", ")));
            }
        }
    }
    let mut seen: Vec<String> = Vec::new();
    for to in r.moves.iter().map(|m| m.to.clone()).chain(r.merges.iter().map(|m| m.into.clone())) {
        if seen.contains(&to) {
            continue;
        }
        seen.push(to.clone());
        if ws.dir_of(&to).is_err() {
            out.push(format!("{} is gone since your branch began: undo the moves into it, or move them somewhere else", to));
        } else if archived(ws.root, &to) && !r.makes(&to) {
            out.push(format!("{} was archived after your branch began: restore it, or move what goes there somewhere else", to));
        }
    }
    // a definition another branch moved away first: the second to publish gets the clash (Part 8)
    for m in r.moves.iter().filter(|m| !m.merge) {
        if let Some(why) = moved_away(ws, &r.draft, m) {
            out.push(why);
        }
    }
    out
}

/// Whether main no longer has a moved definition where this branch took it from, though it had it when the
/// branch began: somebody else's branch moved it (or took it out) and was published first.
pub fn moved_away(ws: &Ws, draft: &str, m: &super::Move) -> Option<String> {
    let (_, repo) = ws.repo_of(&m.from).ok()?;
    let d = branch::draft(&repo, draft).ok()??;
    let at = |rev: &str| repo.read(rev, std::slice::from_ref(&m.file)).ok().and_then(|mut t| t.remove(&m.file).flatten()).and_then(|t| super::moves::item_in(&t, &m.kind, &m.name));
    let (then, now) = (at(&d.base), at(&d.head));
    then.as_ref()?;
    match now {
        None => Some(format!("{} was taken out of {} on main since your branch began: undo your move of it, or make it again from where it is now", m.name, m.from)),
        Some(item) => {
            let gone_to = item.get("retired").and_then(|r| r.get("use")).and_then(|u| u.as_str()).map(str::to_string)?;
            if gone_to.split(':').next() == Some(m.to.as_str()) {
                return None;
            }
            Some(format!("{} was moved to {} by another branch, published since yours began; yours moves it to {}: undo your move, or move it on from there", m.name, gone_to.split(':').next().unwrap_or(&gone_to), m.to))
        }
    }
}

/// The steps of a branch's Publish, in their order.
pub fn plan(ws: &Ws, r: &Record) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    // a space is published once (its first step wins), but a space that both gains and loses on the branch is
    // published in two: what comes in at step 2, what leaves at step 3; going live and archiving are steps of their own
    fn put(what: &str, space: &str, steps: &mut Vec<Step>) {
        let both = |a: &str, b: &str| matches!((a, b), ("add", "remove") | ("remove", "add"));
        let saves = |w: &str| matches!(w, "add" | "remove" | "rest");
        if steps.iter().any(|s| s.space == space && (s.what == what || (saves(what) && saves(&s.what) && !both(what, &s.what)))) {
            return;
        }
        steps.push(Step { what: what.into(), space: space.into(), done: false });
    }
    for s in r.spaces.iter().filter(|s| !s.live) {
        put("live", &s.id, &mut steps);
    }
    for t in r.moves.iter().map(|m| &m.to).chain(r.merges.iter().map(|m| &m.into)) {
        put("add", t, &mut steps);
    }
    for f in r.moves.iter().filter(|m| !m.merge).map(|m| &m.from) {
        put("remove", f, &mut steps);
    }
    for s in r.spaces.iter().map(|s| &s.id).chain(r.pointed.iter().map(|p| &p.space)) {
        put("rest", s, &mut steps);
    }
    for id in renames(ws, r).into_iter().map(|(id, _, _)| id) {
        put("rest", &id, &mut steps);
    }
    for m in &r.merges {
        put("archive", &m.from, &mut steps);
    }
    steps
}

/// The spaces whose manifest's `name:` the branch changes: (id, main's name, the branch's).
pub fn renames(ws: &Ws, r: &Record) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (id, _) in ws.own() {
        let Ok((_, repo)) = ws.repo_of(&id) else { continue };
        let Ok(Some(d)) = branch::draft(&repo, &r.draft) else { continue };
        let Some((f, Some(mine))) = d.files.iter().find(|(f, _)| f == "ontology.yaml" || f == "ontology.yml") else { continue };
        let main = repo.read(&d.head, std::slice::from_ref(f)).ok().and_then(|mut m| m.remove(f).flatten()).unwrap_or_default();
        let name = |t: &str| serde_yaml::from_str::<serde_yaml::Value>(t).ok().and_then(|y| y.get("name").and_then(|n| n.as_str()).map(|n| n.trim().to_string())).unwrap_or_default();
        let (was, now) = (name(&main), name(mine));
        if !now.is_empty() && was != now && !r.makes(&id) {
            out.push((id, was, now));
        }
    }
    out
}

// ---- the steps --------------------------------------------------------------------------------------------------

/// Begin publishing `draft`'s branch, by `by`, and run it to the end or the first step refused. A publish of
/// another branch in progress refuses this one; one of the same branch is finished. A move of the branch's person
/// still under way is finished first.
pub fn start(ws: &Ws, draft: &str, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig) -> Result<Publishing, String> {
    if let Some((p, _)) = current(ws)? {
        if p.draft != draft {
            return Err(format!("{} is publishing {}'s branch now ({} of {} steps): this one waits until it is finished", p.by, p.person, p.done(), p.steps.len()));
        }
        return finish(ws, by, cfg_for);
    }
    super::moves::finish(ws, draft)?;
    let Some((r, _)) = load(ws.records, draft)? else { return Err("this branch changes no space's structure: there is nothing to publish as one".into()) };
    let stops = problems(ws, &r);
    if let Some(first) = stops.first() {
        return Err(if stops.len() == 1 { format!("Not published: {}.", first) } else { format!("Not published, {} things first: {}.", stops.len(), stops.join("; ")) });
    }
    let p = Publishing { version: super::VERSION, draft: draft.to_string(), person: r.person.clone(), by: by.to_string(), started: crate::proposals::now(), steps: plan(ws, &r), stopped: None };
    ws.save(|| match save(ws, &p, None) {
        Ok(_) => Ok(()),
        Err(Swap::Moved) => Err("another publish began at the same moment: look again".into()),
        Err(Swap::Failed(e)) => Err(e),
    })?;
    finish(ws, by, cfg_for)
}

/// Finish the publish in progress, from its first step not done (any server, any time): each step is checked
/// against what is there first, each is one save, and the record of it is written after each in a save of its own.
/// `Err` with the sentence of the step refused; the record stays for the next try. At the end the branch's record and
/// the publish's go, and a `structure_published` event says what changed.
pub fn finish(ws: &Ws, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig) -> Result<Publishing, String> {
    let Some((mut p, _)) = current(ws)? else { return Err("no publish is in progress".into()) };
    let rec = load(ws.records, &p.draft)?.map(|(r, _)| r);
    let renamed = rec.as_ref().map(|r| renames(ws, r)).unwrap_or_default();
    for i in 0..p.steps.len() {
        if p.steps[i].done {
            continue;
        }
        let step = p.steps[i].clone();
        let ran = if is_done(ws, &p.draft, rec.as_ref(), &step) { Ok(()) } else { ws.save(|| run(ws, &p, rec.as_ref(), &step, by, cfg_for)) };
        match ran {
            Ok(()) => {
                p.steps[i].done = true;
                p.stopped = None;
            }
            Err(e) => {
                let words = format!("Step {} of {} ({}) was refused: {}", i + 1, p.steps.len(), step.words(), e.trim_end_matches('.'));
                p.stopped = Some(words.clone());
                let _ = ws.save(|| rewrite(ws, &p));
                return Err(words);
            }
        }
        ws.save(|| rewrite(ws, &p))?;
    }
    // done: the branch's record and the publish's go, in one save of the workspace's own files
    ws.save(|| {
        if let Some((_, rv)) = load(ws.records, &p.draft)? {
            ws.records.remove(&super::name_of(&p.draft), &rv).map_err(|e| e.to_string())?;
        }
        if let Some((_, v)) = current(ws)? {
            ws.records.remove(NAME, &v).map_err(|e| e.to_string())?;
        }
        Ok(())
    })?;
    ws.reg.lock().unwrap_or_else(|e| e.into_inner()).rescan();
    if let Some(r) = &rec {
        crate::events::emit(ws.root, crate::events::structure_published(r, &renamed, by));
    }
    Ok(p)
}

/// The publish in progress written again as it is now (its steps done, why it stopped).
fn rewrite(ws: &Ws, p: &Publishing) -> Result<(), String> {
    let was = current(ws)?.map(|(_, v)| v);
    match save(ws, p, was.as_deref()) {
        Ok(_) => Ok(()),
        Err(Swap::Moved) => Err("another server is finishing this publish at the same moment: look again".into()),
        Err(Swap::Failed(e)) => Err(e),
    }
}

/// Whether a step's save is in already (a server stopped after it, before the record said so).
fn is_done(ws: &Ws, draft: &str, rec: Option<&Record>, step: &Step) -> bool {
    match step.what.as_str() {
        "live" => rec.is_none_or(|r| r.spaces.iter().find(|s| s.id == step.space).is_none_or(|s| s.live)),
        "archive" => archived(ws.root, &step.space),
        _ => match ws.repo_of(&step.space) {
            Ok((_, repo)) => match branch::draft(&repo, draft) {
                Ok(None) => true,
                // step 2 of a space that also loses: done once only what moves out is left on the branch
                Ok(Some(d)) if step.what == "add" => {
                    let outs = leaving(rec, &step.space);
                    !outs.is_empty() && crate::mine::saves(&repo, &d).is_ok_and(|all| all.iter().filter(|s| s.live()).all(|s| outs.contains(&s.id)))
                }
                _ => false,
            },
            Err(_) => false,
        },
    }
}

fn run(ws: &Ws, p: &Publishing, rec: Option<&Record>, step: &Step, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig) -> Result<(), String> {
    match step.what.as_str() {
        "live" => live(ws, p, rec, &step.space, by),
        "archive" => {
            // a merge's people, when the review said yes: the same role in the space it went into
            if let Some(m) = rec.and_then(|r| r.merges.iter().find(|m| m.from == step.space)).filter(|m| m.add_people == Some(true)) {
                let rows = crate::team::list(ws.root).unwrap_or_default();
                for name in &m.people {
                    let Some(row) = rows.iter().find(|r| r.name == *name) else { continue };
                    let Some(role) = row.access.role_in(&m.from) else { continue };
                    if row.access.every_role().is_some() || row.access.role_in(&m.into).is_some_and(|r| r >= role) {
                        continue;
                    }
                    crate::team::set_role(ws.root, &row.name, &m.into, Some(role), by, false).map_err(|e| format!("{} could not be given {}: {}", row.name, m.into, fail_words(e)))?;
                }
            }
            archive(ws.root, &step.space, by).map(|_| ())
        }
        // step 2 in a space that also loses: everything but what moves out of it, which goes at step 3
        "add" => publish_space(ws, &p.draft, &step.space, by, cfg_for, &leaving(rec, &step.space)),
        _ => publish_space(ws, &p.draft, &step.space, by, cfg_for, &[]),
    }
}

/// The saves on the branch in `space` that take a moved definition out of it (`Moved out`): what step 3 publishes.
fn leaving(rec: Option<&Record>, space: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in rec.into_iter().flat_map(|r| r.moves.iter()).filter(|m| m.from == space && !m.merge && !m.out_save.is_empty()) {
        if !out.contains(&m.out_save) {
            out.push(m.out_save.clone());
        }
    }
    out
}

/// Step 1 for one space: it goes live, and each person its "who opens it" names gets that role there.
fn live(ws: &Ws, p: &Publishing, rec: Option<&Record>, id: &str, by: &str) -> Result<(), String> {
    let open = rec.and_then(|r| r.spaces.iter().find(|s| s.id == id)).map(|s| s.open.clone()).unwrap_or_default();
    let rows = crate::team::list(ws.root).unwrap_or_default();
    for o in &open {
        // somebody set to every space opens it already; somebody no longer on the team is left out
        let Some(row) = rows.iter().find(|r| crate::team::same_person(&r.name, &o.name)) else { continue };
        if row.access.every_role().is_some() || row.access.role_in(id).is_some_and(|r| r >= o.role) {
            continue;
        }
        crate::team::set_role(ws.root, &row.name, id, Some(o.role), by, false).map_err(|e| format!("{} could not be given {}: {}", row.name, id, fail_words(e)))?;
    }
    // on a bucket its list entry goes from `branch` to `live`, with the same save
    if crate::bucket::listed(ws.root).is_some_and(|l| l.iter().any(|x| x.id == id && x.state == crate::bucket::State::Branch)) {
        crate::bucket::relist(ws.root, id, |l| {
            l.state = crate::bucket::State::Live;
            l.by = None;
        })?;
    }
    super::change(ws.records, &p.draft, &p.person, |r| {
        if let Some(s) = r.spaces.iter_mut().find(|s| s.id == id) {
            s.live = true;
        }
        Ok(())
    })?;
    Ok(())
}

fn fail_words(f: crate::tokens::Fail) -> String {
    f.to_string()
}

/// Steps 2 to 4 for one space: the person's branch there, published as one merge commit by `by`.
fn publish_space(ws: &Ws, draft: &str, id: &str, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig, hold: &[String]) -> Result<(), String> {
    let slot = ws.reg.lock().unwrap_or_else(|e| e.into_inner()).slot(id).map_err(|e| format!("{:#}", e))?;
    let mut w = slot.write().map_err(|e| format!("{} could not be loaded: {:#}", id, e))?;
    let repo = match branch::Repo::of(&w.dir, ws.root) {
        Ok(Some(r)) => r,
        Ok(None) => return Err(format!("{} has no history of its own", id)),
        Err(e) => return Err(e),
    };
    let Some(d) = branch::draft(&repo, draft)? else { return Ok(()) };
    let all = crate::mine::saves(&repo, &d).unwrap_or_default();
    // what the space's policy holds (an AI may not change it, or a second person must accept it) stays on the
    // branch in a per-space Publish; here the whole branch goes as one, so the step waits instead (My branch, Part 4)
    let held = crate::mine::cards(&repo, &d, &all, &w.ont).iter().filter(|c| crate::mine::held_from_publish(c)).count();
    if held > 0 {
        return Err(format!("{}'s policy holds {} on the branch (an AI may not change what it guards, or a second person must accept it): make it your own by editing it on the page, or take it out, then Finish", id, count(held, "save")));
    }
    let cfg = cfg_for(&w.dir);
    let keep: Vec<String> = all.iter().filter(|s| s.live() && !hold.contains(&s.id)).map(|s| s.id.clone()).collect();
    let held_back = all.iter().any(|s| s.live() && hold.contains(&s.id));
    if keep.is_empty() {
        return Ok(());
    }
    let n = keep.len();
    let mut out = if held_back {
        // part of the branch: what comes in now, what leaves at step 3
        let line = format!("Publish {}", count(n, "save"));
        crate::mine::publish_some(&w.dir, cfg, &repo, &d, &all, &keep, &w.report, by, by, &w.ont, &line)
    } else {
        crate::edit::publish_branch(&w.dir, cfg, &repo, &d, &w.report, by, &w.ont, n)
    };
    if !out.written {
        let why = out.refused.clone().or_else(|| out.diagnostics.iter().find(|x| x.level == crate::validate::Level::Error).map(|x| format!("{} {}", x.code, x.message))).unwrap_or_else(|| "it was not saved".into());
        // nothing on the branch differed from main: the branch was closed, which is done
        if why.starts_with("nothing to publish") {
            return Ok(());
        }
        return Err(why);
    }
    crate::proposals::log(&w.dir, by, &format!("{} published {} from {}'s branch, as part of one change of spaces", crate::edit::sentence(&crate::trust::who_said(by)), count(n, "save"), draft), &out.file);
    w.take_saved(out.state.take());
    Ok(())
}

/// Whether `role` in every space a branch touches lets somebody accept it (Part 7): Editor or better; a merge needs
/// the workspace's owner (decision 8), which a caller says with `owner`.
pub fn may_accept(r: &Record, owner: bool, role_in: &dyn Fn(&str) -> Option<Role>) -> bool {
    if owner {
        return true;
    }
    r.merges.is_empty() && r.touched().iter().all(|id| role_in(id).is_some_and(|x| x >= Role::Editor))
}
