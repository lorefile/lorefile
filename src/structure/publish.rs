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
    /// What was accepted: each space's saves on the branch when the publish began (security review, B3). A step
    /// publishes only these; a save added or corrected since stops it ("ask again").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<Pin>,
}

/// One space's saves on the branch, as a publish was accepted: each `<save id> <its last commit>`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub space: String,
    pub saves: Vec<String>,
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

    /// What the steps done put on main, which stays there when it is stopped; empty when none is done.
    pub fn stays(&self) -> String {
        let done: Vec<String> = self.steps.iter().filter(|s| s.done).map(|s| match s.what.as_str() {
            "live" => format!("{} is live", s.space),
            "add" => format!("what moved into {} is there", s.space),
            "remove" => format!("what moved out of {} is gone from it", s.space),
            "archive" => format!("{} is archived", s.space),
            _ => format!("{}'s changes are in", s.space),
        }).collect();
        if done.is_empty() { String::new() } else { format!(", and what is published stays: {}", done.join(", ")) }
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

// ---- archive: the workspace's list of spaces, on a plain folder and a bucket alike (Part 14, slice B) -----------

/// Whether the space `id` is archived; a list that can't be read says yes (fail closed).
pub fn archived(root: &Path, id: &str) -> bool {
    crate::workspace::is_archived(root, id)
}

/// Archive the space `id` (one save): hidden from everybody but the owner, nothing deleted, with a line in the team's
/// log. `workspace::archive` refuses a space another builds on, as `problems` says before the first step.
pub fn archive(root: &Path, id: &str, by: &str) -> Result<String, String> {
    if archived(root, id) {
        return Ok(format!("{} is archived already", id));
    }
    crate::workspace::archive(root, id, by)
}

// ---- before the first step --------------------------------------------------------------------------------------

/// What stops a branch's structure from being published now, each in a sentence (Part 6's "refused before step 1").
pub fn problems(ws: &Ws, r: &Record) -> Vec<String> {
    let mut out: Vec<String> = r.clashes.iter().map(super::update::clash_words).collect();
    for m in &r.merges {
        for s in m.same.iter().filter(|s| s.choice.is_none()) {
            out.push(format!("{} has {} {} too: keep {}'s, take {}'s, or keep both", m.into, super::moves::a_kind(&s.kind), s.name, m.into, m.from));
        }
        let on = crate::workspace::built_on(ws.root, &m.from);
        if !on.is_empty() {
            out.push(format!("{} build{} on {}, which the merge archives: take `uses:` out of {} first, or merge {} too", on.join(", "), if on.len() == 1 { "s" } else { "" }, m.from, if on.len() == 1 { "it" } else { "them" }, if on.len() == 1 { "it" } else { "them" }));
        }
        // how many, never who: the card names them to the workspace's owner and the space's Owners only
        if !m.people.is_empty() && m.add_people.is_none() {
            out.push(format!("{} open{} {} and not {}: give them the same role in {}, or not?", if m.people.len() == 1 { "1 person".to_string() } else { format!("{} people", m.people.len()) }, if m.people.len() == 1 { "s" } else { "" }, m.from, m.into, m.into));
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
    let mut afters = Vec::new();
    for m in &r.moves {
        // what main has or had there under its name is no concern of a thing the branch made itself
        let mains = |_: &String| !ws.repo_of(&m.from).is_ok_and(|(_, repo)| super::update::own_make(&repo, &r.draft, m).is_some());
        if let Some(why) = Some(m).filter(|m| !m.merge).and_then(|m| moved_away(ws, &r.draft, m)).filter(mains) {
            out.push(why);
        } else if let Some(why) = super::update::both_have(ws, &r.draft, m) {
            out.push(why);
        } else if let Some(why) = left_behind(ws, r, m, &mut afters).filter(|w| !out.contains(w)) {
            out.push(why);
        }
    }
    // a save a space's policy holds would stop a step half way: said now, before any step (security review, S5)
    let mut by_space: Vec<(String, usize)> = Vec::new();
    for h in held(ws, r) {
        let space = h["space"].as_str().unwrap_or("").to_string();
        match by_space.iter_mut().find(|(s, _)| *s == space) {
            Some((_, n)) => *n += 1,
            None => by_space.push((space, 1)),
        }
    }
    for (space, n) in by_space {
        out.push(format!("{}'s policy holds {} on your branch (an AI may not change what it guards, or a second person must accept it): take it out (Details › Take out), and publish it in {} on its own afterwards", space, count(n, "save"), space));
    }
    if out.is_empty() {
        out.extend(between(ws, r).err());
    }
    out
}

/// Whether each space that both gains and loses can be what it is between its two steps (`first_half`), the spaces
/// published before it as they are by then. `Err` says why not, before any step.
fn between(ws: &Ws, r: &Record) -> Result<(), String> {
    let mut before: Vec<(String, std::path::PathBuf, crate::loader::Overrides)> = Vec::new();
    for id in plan(ws, r).into_iter().filter(|s| s.what == "add").map(|s| s.space) {
        let (dir, repo) = ws.repo_of(&id)?;
        let Some(d) = branch::draft(&repo, &r.draft)? else { continue };
        if !loses(r, &id) {
            before.push((id, dir, d.overrides()));
            continue;
        }
        let half: crate::loader::Overrides = first_half(r, &repo, &d, &id)?.files.into_iter().collect();
        let others: Vec<_> = before.iter().map(|(_, dir, files)| (dir.clone(), files.clone())).collect();
        let (was, now) = (super::errors(&dir, &Default::default())?, crate::compose::as_if_all(&others, || super::errors(&dir, &half))?);
        if let Some(e) = super::new_errors(&was, &now).first() {
            return Err(format!("{} both gains and loses, and in between it wouldn't check ({} {}): undo your moves from the last back to the one into {}, publish, then make them again", id, e.0, e.1.trim_end_matches('.'), id));
        }
        before.push((id, dir, half));
    }
    Ok(())
}

/// The saves on the branch, in each space its change of structure publishes, that the space's policy holds from a
/// Publish: `{space, save, who, summary}`.
pub fn held(ws: &Ws, r: &Record) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for id in r.touched() {
        let Ok(v) = View::of(ws, &id, &r.draft) else { continue };
        let Some(d) = &v.draft else { continue };
        let Ok(all) = crate::mine::saves(&v.repo, d) else { continue };
        let main = crate::edit::compile_many(&v.dir, &Default::default()).ok();
        for c in crate::mine::cards(&v.repo, d, &all, main.as_ref().unwrap_or(&v.ont)).iter().filter(|c| c["out"] != true && c["published"] != true && crate::mine::held_from_publish(c)) {
            out.push(serde_json::json!({ "space": id, "save": c["id"], "who": c["who"], "summary": c["summary"] }));
        }
    }
    out
}

/// The live saves on `draft`'s branch in each of these spaces, as a publish pins them: `<id> <last commit>`.
fn pin(ws: &Ws, draft: &str, spaces: &[String]) -> Vec<Pin> {
    let mut out = Vec::new();
    for id in spaces {
        let Ok((_, repo)) = ws.repo_of(id) else { continue };
        let Ok(Some(d)) = branch::draft(&repo, draft) else { continue };
        let saves = crate::mine::saves(&repo, &d).unwrap_or_default().into_iter().filter(|s| s.live()).map(|s| format!("{} {}", s.id, s.commits.last().cloned().unwrap_or_default())).collect();
        out.push(Pin { space: id.clone(), saves });
    }
    out
}

/// What a reviewer sees of a branch, in one short word (`seen`): its saves in every space its change of structure
/// touches. Accept with an older one is refused ("look again").
pub fn seen(ws: &Ws, r: &Record) -> String {
    use sha2::Digest;
    let pins = pin(ws, &r.draft, &r.touched());
    let text = pins.iter().map(|p| format!("{}:{}", p.space, p.saves.join(","))).collect::<Vec<_>>().join(";");
    sha2::Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

/// A save the structure's own code put on the branch in `space` (`commit`: Update my branch following a move, or a
/// clash settled with main's text) during a publish of it in progress: pinned with the rest, so Finish goes on. Only
/// that commit: whatever else is on the branch stays as it was pinned.
pub fn pin_made(ws: &Ws, draft: &str, space: &str, commit: &str) -> Result<(), String> {
    let Some((mut p, _)) = current(ws)? else { return Ok(()) };
    if p.draft != draft {
        return Ok(());
    }
    let entry = format!("{} {}", crate::mine::id_of(commit), commit);
    match p.pins.iter_mut().find(|x| x.space == space) {
        Some(x) if !x.saves.contains(&entry) => x.saves.push(entry),
        Some(_) => return Ok(()),
        None => p.pins.push(Pin { space: space.to_string(), saves: vec![entry] }),
    }
    ws.save(|| rewrite(ws, &p))
}

/// Stop the publish in progress (the branch's person, or the workspace's owner): the steps done stay done, nothing
/// is ever in neither place (every add came before its remove), and Publish, or a review, begins it again.
pub fn cancel(ws: &Ws) -> Result<Publishing, String> {
    let Some((p, _)) = current(ws)? else { return Err("no publish is in progress".into()) };
    ws.save(|| {
        if let Some((_, v)) = current(ws)? {
            ws.records.remove(NAME, &v).map_err(|e| e.to_string())?;
        }
        Ok(())
    })?;
    Ok(p)
}

/// Whether main no longer has a moved definition where this branch took it from, though it had it when the
/// branch began: somebody else's branch moved it (or took it out) and was published first.
pub fn moved_away(ws: &Ws, draft: &str, m: &super::Move) -> Option<String> {
    let (_, repo) = ws.repo_of(&m.from).ok()?;
    let d = branch::draft(&repo, draft).ok()??;
    // by its name, whatever file main has it in now
    let at = |rev: &str, since: &str| super::update::item_on(&repo, rev, m, since).map(|(_, i)| i);
    let (then, now) = (at(&d.base, ""), at(&d.head, &d.base));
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

/// Whether main would still have what a move took out after the last step, which Update my branch takes out: main added it
/// after the branch began. `afters`: each space as it will be, read once.
fn left_behind(ws: &Ws, r: &Record, m: &super::Move, afters: &mut Vec<(String, Option<super::update::After>)>) -> Option<String> {
    if m.merge || back_home(r, m) {
        return None;
    }
    let (_, repo) = ws.repo_of(&m.from).ok()?;
    if !afters.iter().any(|(id, _)| *id == m.from) {
        afters.push((m.from.clone(), super::update::after(&repo, &r.draft)));
    }
    let after = afters.iter().find(|(id, _)| *id == m.from)?.1.as_ref()?;
    let stays = super::update::stays(&repo, after, m)?;
    // what main has under the name of something the branch made itself is somebody else's
    if super::update::own_make(&repo, &r.draft, m).is_some() {
        return None;
    }
    Some(if stays.changed {
        format!("{} has {} again, which main added there since your branch began, and your branch changed it there after the move: take it out of {}, or undo the move", m.from, m.name, m.from)
    } else {
        format!("{} would still have {} afterwards, as main changed there since your branch began: press Update my branch, then publish again", m.from, m.name)
    })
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
    // where things go, before where they come from
    fn out_of(r: &Record, space: &String, order: &mut Vec<String>, on_way: &mut Vec<String>) {
        if order.contains(space) || on_way.contains(space) {
            return;
        }
        on_way.push(space.clone());
        for m in r.moves.iter().filter(|m| m.from == *space) {
            out_of(r, &m.to, order, on_way);
        }
        order.push(space.clone());
    }
    let into: Vec<&String> = r.moves.iter().filter(|m| moved_on(r, m).is_none()).map(|m| &m.to).chain(r.merges.iter().map(|m| &m.into)).collect();
    let mut order = Vec::new();
    for s in into.iter().copied().chain(r.moves.iter().filter(|m| !m.merge).map(|m| &m.from)) {
        out_of(r, s, &mut order, &mut Vec::new());
    }
    // nothing is taken out at these steps, so all their order must keep is a space's bases before it
    let mut adds: Vec<&String> = order.iter().filter(|s| into.contains(s)).collect();
    let bases: std::collections::HashMap<&String, Vec<String>> = adds.iter().map(|s| (*s, ws.dir_of(s).map(|d| crate::compose::base_dirs(&d)).unwrap_or_default().iter().filter_map(|b| Some(b.file_name()?.to_str()?.to_string())).collect())).collect();
    while !adds.is_empty() {
        let next = adds.iter().position(|s| !adds.iter().any(|b| b != s && bases[*s].contains(b))).unwrap_or(0);
        put("add", adds.remove(next), &mut steps);
    }
    for f in order.iter().filter(|s| loses(r, s)) {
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
    // only in a space the change of structure touches (security review, B2): a rename anywhere else is that space's
    // own edit, published there by somebody who may
    let touched = r.touched();
    for (id, _) in ws.own().into_iter().filter(|(id, _)| touched.contains(id)) {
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
pub fn start(ws: &Ws, draft: &str, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig, may: &dyn Fn(&str) -> bool) -> Result<Publishing, String> {
    if let Some((p, _)) = current(ws)? {
        if p.draft != draft {
            return Err(format!("{} is publishing {}'s branch now ({} of {} steps): this one waits until it is finished", p.by, p.person, p.done(), p.steps.len()));
        }
        return finish(ws, by, cfg_for, may);
    }
    super::moves::finish(ws, draft)?;
    let Some((r, _)) = load(ws.records, draft)? else { return Err("this branch changes no space's structure: there is nothing to publish as one".into()) };
    let stops = problems(ws, &r);
    if let Some(first) = stops.first() {
        return Err(if stops.len() == 1 { format!("Not published: {}.", first) } else { format!("Not published, {} things first: {}.", stops.len(), stops.join("; ")) });
    }
    let steps = plan(ws, &r);
    // whoever publishes may publish in every space it writes (security review, B2): Editor or better there
    if let Some(no) = steps.iter().find(|s| !may(&s.space)) {
        return Err(format!("Publishing it needs an Editor or an Owner in {}: ask for a review", no.space));
    }
    let spaces: Vec<String> = steps.iter().filter(|s| !matches!(s.what.as_str(), "live" | "archive")).map(|s| s.space.clone()).fold(Vec::new(), |mut v, s| {
        if !v.contains(&s) {
            v.push(s);
        }
        v
    });
    let pins = pin(ws, draft, &spaces);
    let p = Publishing { version: super::VERSION, draft: draft.to_string(), person: r.person.clone(), by: by.to_string(), started: crate::proposals::now(), steps, stopped: None, pins };
    ws.save(|| match save(ws, &p, None) {
        Ok(_) => Ok(()),
        Err(Swap::Moved) => Err("another publish began at the same moment: look again".into()),
        Err(Swap::Failed(e)) => Err(e),
    })?;
    finish(ws, by, cfg_for, may)
}

/// Finish the publish in progress, from its first step not done (any server, any time): each step is checked
/// against what is there first, each is one save, and the record of it is written after each in a save of its own.
/// `Err` with the sentence of the step refused; the record stays for the next try. At the end the branch's record and
/// the publish's go, and a `structure_published` event says what changed.
pub fn finish(ws: &Ws, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig, may: &dyn Fn(&str) -> bool) -> Result<Publishing, String> {
    let Some((mut p, _)) = current(ws)? else { return Err("no publish is in progress".into()) };
    let rec = load(ws.records, &p.draft)?.map(|(r, _)| r);
    let renamed = rec.as_ref().map(|r| renames(ws, r)).unwrap_or_default();
    for i in 0..p.steps.len() {
        let step = p.steps[i].clone();
        if step.done && !again(ws, &p.draft, rec.as_ref(), &step) {
            continue;
        }
        let ran = if is_done(ws, &p.draft, rec.as_ref(), &step) {
            Ok(())
        } else if !may(&step.space) {
            Err(format!("{} may not publish in {}: an Editor or an Owner there finishes it", crate::trust::who_said(by), step.space))
        } else if let Some((why, choice)) = rec.as_ref().and_then(|r| waits_for(ws, r, &step)) {
            // main changed what this step takes out, or has one of its own where it goes: it waits, whatever is done
            Err(if choice { format!("{}. Cancel the publish, choose, then publish again", why) } else { why })
        } else {
            ws.save(|| run(ws, &p, rec.as_ref(), &step, by, cfg_for))
        };
        match ran {
            Ok(()) => {
                p.steps[i].done = true;
                p.stopped = None;
                // what is left on the branch there is what the next step of that space publishes: pinned as it is now
                if !matches!(step.what.as_str(), "live" | "archive") {
                    let now = pin(ws, &p.draft, std::slice::from_ref(&step.space));
                    p.pins.retain(|x| x.space != step.space);
                    p.pins.extend(now);
                }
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

/// What one step waits for, and whether it is a choice to make: Update my branch may have asked for one half way, and what
/// main changed goes with the old home.
fn waits_for(ws: &Ws, r: &Record, step: &Step) -> Option<(String, bool)> {
    let goes = matches!(step.what.as_str(), "remove" | "archive");
    let choice = r.clashes.iter().find(|c| goes && c.from == step.space).map(|c| (super::update::clash_words(c), true));
    let mut afters = Vec::new();
    choice
        .or_else(|| r.moves.iter().filter(|m| step.what == "add" && m.to == step.space).find_map(|m| super::update::both_have(ws, &r.draft, m)).map(|w| (w, false)))
        .or_else(|| r.moves.iter().filter(|m| step.what == "remove" && m.from == step.space).find_map(|m| left_behind(ws, r, m, &mut afters)).map(|w| (w, false)))
}

/// Whether Update my branch wrote at a new home after its step was done (a change on main in the old one followed it): that
/// is on main there before anything is taken out of the old home, where it is main's.
fn again(ws: &Ws, draft: &str, rec: Option<&Record>, step: &Step) -> bool {
    let Some(r) = rec.filter(|_| step.what == "add") else { return false };
    let ids: Vec<String> = r.moves.iter().filter(|m| m.to == step.space).map(|m| m.id.clone()).collect();
    let waits = || -> Result<bool, String> {
        let (_, repo) = ws.repo_of(&step.space)?;
        let Some(d) = branch::draft(&repo, draft)? else { return Ok(false) };
        let made = super::undo::made_for(&repo, &d, &ids)?;
        Ok(crate::mine::saves(&repo, &d)?.iter().any(|s| s.live() && made.iter().any(|(id, _)| *id == s.id)) && !is_done(ws, draft, rec, step))
    };
    waits().unwrap_or(true)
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
                // step 2 of a space that also loses: done once main has all it writes
                Ok(Some(d)) => rec.filter(|r| step.what == "add" && loses(r, &step.space)).is_some_and(|r| first_half(r, &repo, &d, &step.space).is_ok_and(|h| h.files.is_empty())),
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
        // step 2 in a space that also loses: nothing is taken out of it before step 3
        "add" => publish_space(ws, p, rec, &step.space, by, cfg_for),
        _ => publish_space(ws, p, None, &step.space, by, cfg_for),
    }
}

/// The move that took on what this one brought, on the same branch: nobody ever reads it there.
pub(super) fn moved_on<'r>(r: &'r Record, m: &super::Move) -> Option<&'r super::Move> {
    r.moves.iter().skip_while(|n| !std::ptr::eq(*n, m)).skip(1).find(|n| !n.merge && n.from == m.to && n.kind == m.kind && n.name == m.new_name())
}

/// Whether what a move took out came home again on the same branch.
pub(super) fn back_home(r: &Record, m: &super::Move) -> bool {
    std::iter::successors(moved_on(r, m), |n| moved_on(r, n)).any(|n| n.to == m.from && n.new_name() == m.name)
}

/// Whether the branch takes something out of this space.
fn loses(r: &Record, space: &str) -> bool {
    r.moves.iter().any(|m| m.from == space && !m.merge)
}

/// A space that both gains and loses, at its step 2.
struct Half {
    /// What the step writes on main.
    files: Files,
    /// The branch's own texts, which step 3 publishes.
    last: Files,
    /// The files the two don't agree on.
    waits: Vec<String>,
}

type Files = Vec<(String, Option<String>)>;

/// What step 2 writes in a space that things leave too: the space as the branch has it, but nothing taken away yet. What
/// main has and the branch moves out, leaves a stub of or deletes stays as main has it until step 3, word for word; what
/// the branch made there and moved out is never on main there. By what the files hold and not by saves, so it doesn't
/// matter which save changed what (0.4.38).
fn first_half(r: &Record, repo: &branch::Repo, d: &branch::Draft, space: &str) -> Result<Half, String> {
    if let Some(f) = branch::conflicts(repo, d)?.first() {
        return Err(format!("{} changed on main in {} since your branch began: press Update my branch, then publish again", f, space));
    }
    let last: Files = branch::lined_up(repo, d)?.files.into_iter().filter(|(f, _)| !crate::edit::is_trust_file(f)).collect();
    let all: Vec<String> = last.iter().map(|(f, _)| f.clone()).collect();
    let main = repo.read(&d.head, &all)?;
    let holds: Vec<(&String, Vec<_>)> = last.iter().map(|(f, t)| (f, crate::lineup::things(t.as_deref().unwrap_or_default()))).collect();
    if d.behind() {
        // a file main renamed since: what the branch takes out of the old one would stay in the new one
        let began: Vec<_> = repo.read(&d.base, &all)?.into_values().flatten().flat_map(|t| crate::lineup::things(&t)).filter(|x| !holds.iter().any(|(_, h)| h.contains(x))).collect();
        let new: Vec<String> = repo.changed(&d.base, &d.head)?.into_iter().filter(|(f, gone)| !gone && !all.contains(f) && (f.ends_with(".yaml") || f.ends_with(".yml"))).map(|(f, _)| f).collect();
        for (f, t) in repo.read(&d.head, &new)? {
            if let Some((_, name)) = crate::lineup::things(t.as_deref().unwrap_or_default()).iter().find(|x| began.contains(x)) {
                return Err(format!("main has {} of {} in another file since your branch began, {}: press Update my branch, then publish again", name.replace('\u{1f}', "."), space, f));
            }
        }
    }
    // what a move takes out for good: whatever the branch has under that name now (a stub, a new thing) waits for step 3
    let leaves = |list: &str, name: &str| r.moves.iter().any(|m| m.from == space && !m.merge && super::moves::kind_of(&m.kind).is_ok_and(|k| k.1 == list) && crate::lineup::called(list, name, &m.name) && !back_home(r, m));
    let leaving: std::collections::HashSet<_> = main.values().flatten().flat_map(|t| crate::lineup::things(t)).filter(|(l, n)| leaves(l, n)).collect();
    let mut half = Half { files: Vec::new(), last: Vec::new(), waits: Vec::new() };
    for ((f, t), (_, has)) in last.iter().zip(&holds) {
        let was = main.get(f).cloned().flatten();
        let had = was.as_deref().map(crate::lineup::things).unwrap_or_default();
        let text = match &was {
            _ if has.iter().any(|x| leaving.contains(x) && !had.contains(x)) => was.clone(),
            Some(w) if f.ends_with(".yaml") || f.ends_with(".yml") => {
                let elsewhere: Vec<_> = holds.iter().filter(|(g, _)| *g != f).flat_map(|(_, h)| h.iter().filter(|x| !leaving.contains(x)).map(|(l, n)| (*l, n.clone()))).collect();
                crate::lineup::nothing_gone(w, t.as_deref(), &elsewhere, &leaves).map_err(|e| format!("{} in {}: {}", f, space, e))?
            }
            Some(w) if t.is_none() => Some(w.clone()),
            _ => t.clone(),
        };
        if text != *t {
            half.waits.push(f.clone());
        }
        if text != was {
            half.files.push((f.clone(), text));
        }
    }
    half.last = last;
    Ok(half)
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
    // on a bucket its list entry goes from `branch` to `live`, with the same save; a plain folder's list names live
    // spaces not at all
    if crate::bucket::listed(ws.root)?.is_some_and(|l| l.iter().any(|x| x.id == id && x.state == crate::bucket::State::Branch)) {
        crate::bucket::relist(ws.root, id, |l| {
            l.state = crate::bucket::State::Live;
            l.by = None;
        })?;
    } else if !ws.listed() {
        super::list_branch(ws.root, id, None)?;
    }
    super::change(ws.records, &p.draft, &p.person, |r| {
        if let Some(s) = r.spaces.iter_mut().find(|s| s.id == id) {
            s.live = true;
        }
        Ok(())
    })?;
    // back to version 1 when no space is on a branch any more (nothing else asks for 2)
    crate::team::write_again(ws.root);
    Ok(())
}

fn fail_words(f: crate::tokens::Fail) -> String {
    f.to_string()
}

/// Steps 2 to 4 for one space: the person's branch there, published as one merge commit by `by`; at step 2 (`rec`) of one
/// that things leave too, its first half.
fn publish_space(ws: &Ws, p: &Publishing, rec: Option<&Record>, id: &str, by: &str, cfg_for: &dyn Fn(&Path) -> EditConfig) -> Result<(), String> {
    let draft = p.draft.as_str();
    let slot = ws.reg.lock().unwrap_or_else(|e| e.into_inner()).slot(id).map_err(|e| format!("{:#}", e))?;
    let mut w = slot.write().map_err(|e| format!("{} could not be loaded: {:#}", id, e))?;
    let repo = match branch::Repo::of(&w.dir, ws.root) {
        Ok(Some(r)) => r,
        Ok(None) => return Err(format!("{} has no history of its own", id)),
        Err(e) => return Err(e),
    };
    let Some(d) = branch::draft(&repo, draft)? else { return Ok(()) };
    let all = crate::mine::saves(&repo, &d).unwrap_or_default();
    // only what was accepted (security review, B3): every save on the branch here now is one the publish pinned, with
    // the same last commit; one added or corrected since stops the step
    if let Some(pinned) = p.pins.iter().find(|x| x.space == id) {
        let new: Vec<&crate::mine::Save> = all.iter().filter(|s| s.live() && !pinned.saves.contains(&format!("{} {}", s.id, s.commits.last().cloned().unwrap_or_default()))).collect();
        if !new.is_empty() {
            return Err(format!("{}'s branch in {} changed since this publish began ({} added or corrected: {}): Cancel the publish, then publish it again or ask for a review again", p.person, id, count(new.len(), "save"), new.iter().map(|s| s.summary.as_str()).collect::<Vec<_>>().join("; ")));
        }
    } else if all.iter().any(|s| s.live()) {
        return Err(format!("{}'s branch in {} wasn't part of this publish when it began: Cancel the publish, then publish it again", p.person, id));
    }
    // what the space's policy holds (an AI may not change it, or a second person must accept it) stays on the
    // branch in a per-space Publish; here the whole branch goes as one, so the step waits instead (My branch, Part 4)
    let held = crate::mine::cards(&repo, &d, &all, &w.ont).iter().filter(|c| c["out"] != true && c["published"] != true && crate::mine::held_from_publish(c)).count();
    if held > 0 {
        return Err(format!("{}'s policy holds {} on the branch (an AI may not change what it guards, or a second person must accept it): take it out (Details › Take out), then Finish; or Cancel the publish", id, count(held, "save")));
    }
    let cfg = cfg_for(&w.dir);
    let live: Vec<&crate::mine::Save> = all.iter().filter(|s| s.live()).collect();
    if live.is_empty() {
        return Ok(());
    }
    let (mut out, n) = if let Some(r) = rec.filter(|r| loses(r, id)) {
        let half = first_half(r, &repo, &d, id)?;
        if half.files.is_empty() {
            return Ok(());
        }
        // a save is in whole when it has nothing to do with what leaves: any other stays on the branch, to be undone too
        let ids: Vec<String> = r.moves.iter().filter(|m| m.from == id || (m.to == id && moved_on(r, m).is_some())).map(|m| m.id.clone()).collect();
        let moves = super::undo::made_for(&repo, &d, &ids)?;
        let held: Vec<&String> = live.iter().filter(|s| moves.iter().any(|(m, _)| *m == s.id)).flat_map(|s| &s.files).chain(&half.waits).collect();
        let goes = |s: &&crate::mine::Save| s.files.iter().any(|f| half.files.iter().any(|(g, _)| g == f));
        let whole: Vec<&crate::mine::Save> = live.iter().copied().filter(goes).filter(|s| !s.files.iter().any(|f| held.contains(&f))).collect();
        let named = if whole.is_empty() { live.iter().copied().filter(goes).collect() } else { whole.clone() };
        let (n, whole) = (named.len(), whole.iter().map(|s| s.id.clone()).collect::<Vec<_>>());
        (crate::mine::publish_texts(&w.dir, cfg, &repo, &d, &half.files, &half.last, &named, &whole, &w.report, by, &w.ont, &format!("Publish {}", count(n, "save"))), n)
    } else {
        (crate::edit::publish_branch(&w.dir, cfg, &repo, &d, &w.report, by, &w.ont, live.len(), &crate::mine::said_of(&live, &w.ont)), live.len())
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
