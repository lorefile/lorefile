//! The page's routes for changing a workspace's spaces on a branch (specs/2026-12-18-changing-spaces-on-your-branch.md),
//! `/api/structure…`, and who sees a space made on somebody's branch. A child of `serve`, so it uses the server's
//! own sign-in, names and answers; the work itself is `crate::structure`'s.

use super::*;
use crate::structure::{self, moves::Who, records::Folder, Viewer, Ws};

/// The most spaces the switcher counts what waits in (0.4.31): past it, "+ N more spaces".
const PENDING_SPACES: usize = 50;

/// `GET /api/spaces/pending` (0.4.31): what waits for this person in each space they open, for the space switcher,
/// worked out when it opens, never on a page load. Short counts, left out when zero: `to_publish` (saves on their own
/// branch there, not published), `suggestions` (waiting for a person, only where they may accept: Editor or better),
/// `questions` (open questions) and `space_change` (a suggested move, split or merge touching it, or their branch's
/// change of structure). Only spaces they open; the first `PENDING_SPACES`, then how many more.
pub(super) fn spaces_pending(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx) -> Json {
    let reach = req.reach(ctx);
    let by = usable_name(&Json::Null, req);
    let draft = by.as_deref().map(|b| draft_key(req, b));
    let listed: Vec<(String, std::path::PathBuf)> = lock(reg).user_spaces().iter().filter(|s| reach.lists(&s.id) && reach.open_as(&s.id).is_some()).map(|s| (s.id.clone(), s.dir.clone())).collect();
    let recs = records(ctx);
    let suggested = crate::structure::suggest::all(&recs);
    let touched: Vec<String> = draft.as_deref().and_then(|d| structure::load(&recs, d).ok().flatten()).map(|(r, _)| r.touched()).unwrap_or_default();
    let mut out: Vec<Json> = Vec::new();
    for (id, dir) in listed.iter().take(PENDING_SPACES) {
        let role = reach.open_as(id);
        let mut j = json!({ "id": id });
        if let Some(d) = &draft {
            let saves = crate::branch::Repo::of(dir, &ctx.root).ok().flatten().and_then(|repo| crate::branch::draft(&repo, d).ok().flatten().and_then(|dr| crate::mine::saves(&repo, &dr).ok()));
            let n = saves.map(|s| crate::mine::unpublished(&s)).unwrap_or(0);
            if n > 0 {
                j["to_publish"] = json!(n);
            }
        }
        if role.is_some_and(|r| r >= Role::Editor) {
            let n = crate::proposals::waiting_count(dir);
            if n > 0 {
                j["suggestions"] = json!(n);
            }
        }
        let slot = lock(reg).slot(id);
        if let Some(l) = slot.ok().and_then(|s| s.read().ok().map(|(l, _)| l)) {
            let n = crate::decisions::to_settle(&l.ont).len();
            if n > 0 {
                j["questions"] = json!(n);
            }
        }
        let changes = touched.iter().any(|t| t == id) || by.as_deref().is_some_and(|b| suggested.iter().any(|s| (s.space == *id || s.to == *id) && may_see(s, b, reach.may_make_space(), &|x: &str| reach.open_as(x))));
        if changes {
            j["space_change"] = json!(true);
        }
        out.push(j);
    }
    json!({ "spaces": out, "more": listed.len().saturating_sub(PENDING_SPACES) })
}

/// The workspace's records of branches' structure: its own files beside `team.json` (`workspace-*.json`), which a
/// workspace kept in a bucket saves with its lists. Another store fills the same interface (`structure::records::Records`).
pub(super) fn records(ctx: &Ctx) -> Folder {
    Folder::new(&ctx.root)
}

/// One save on a workspace kept in a bucket: one `home.write`, which saves one space, or the first space with the
/// team and the workspace's own files (slice B, decision 12). It may run `f` again after another server saved first.
struct BucketSaves<'a> {
    home: &'a crate::bucket::Home,
    told: &'a dyn Fn(crate::bucket::Moved),
}

impl structure::Saves for BucketSaves<'_> {
    fn save(&self, f: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        self.home.write(self.told, |_| f()).and_then(|r| r)
    }
}

/// The spaces on somebody else's branch a page request must not see (Part 2).
pub(super) fn hidden_on_page(req: &Asked, ctx: &Ctx, r: &Reach) -> Vec<String> {
    if ctx.single {
        return Vec::new();
    }
    let recs = records(ctx);
    let listed = on_branch(ctx);
    match &req.me {
        Me::Owner | Me::Nobody => structure::hidden(&recs, Viewer::Owner),
        Me::Person(p) => structure::hidden_listed(&recs, Viewer::Person { draft: &crate::branch::draft_id(&p.name), access: &r.access }, &listed),
        Me::Host(h) => structure::hidden_listed(&recs, Viewer::Person { draft: &h.draft, access: &r.access }, &listed),
    }
}

/// The spaces the workspace's list says are on somebody's branch (a list that can't be read is answered 503
/// elsewhere, before anything is shown).
pub(super) fn on_branch(ctx: &Ctx) -> Vec<String> {
    crate::space_list::read(&ctx.root).map(|l| l.spaces.iter().filter(|(_, e)| e.state == crate::space_list::State::Branch).map(|(k, _)| k.clone()).collect()).unwrap_or_default()
}

/// The spaces on a branch an AI must not see: all but its own person's (Part 2).
pub(super) fn hidden_for_ai(who: &Caller, ctx: &Ctx) -> Vec<String> {
    if ctx.single {
        return Vec::new();
    }
    let key: Option<String> = match who {
        Caller::Owner => None,
        Caller::Token(g) => g.person.as_ref().map(|(p, _)| crate::branch::draft_id(&p.name)),
        Caller::Connection(g) => match (&g.person, &g.whose) {
            (Some(p), _) => Some(crate::branch::draft_id(&p.name)),
            (None, Some(w)) => Some(crate::branch::draft_id(w)),
            _ => None,
        },
        Caller::Host(g) => g.person_of.as_ref().map(|s| crate::branch::host_draft_id(&g.name, s)),
    };
    structure::hidden_listed(&records(ctx), Viewer::Ai { draft: key.as_deref() }, &on_branch(ctx))
}

/// The sentence a per-space Publish, Discard or Take out gets when the person's branch changes structure in that
/// space (decision 9).
pub(super) fn guard(ctx: &Ctx, draft: &str, space: &str) -> Option<Resp> {
    if ctx.single {
        return None;
    }
    structure::guard(&records(ctx), draft, space).map(|why| json_response_private(409, &json!({ "error": why, "structure": true })))
}

fn fail(status: u16, why: impl Into<String>) -> Resp {
    json_response_private(status, &json!({ "error": why.into() }))
}

/// The names a body lists: `names: [{kind, name}]`.
fn names(body: &Json) -> Vec<(String, String)> {
    body.get("names").and_then(|n| n.as_array()).into_iter().flatten().filter_map(|x| Some((x.get("kind")?.as_str()?.trim().to_string(), x.get("name")?.as_str()?.trim().to_string()))).filter(|(k, n)| !k.is_empty() && !n.is_empty()).collect()
}

/// Who opens a new space, from `open: [{name, role}]`: each a person on the team, each role a word.
fn opens(ctx: &Ctx, body: &Json) -> Result<Vec<structure::Open>, String> {
    let rows = crate::team::list(&ctx.root).unwrap_or_default();
    let mut out = Vec::new();
    for o in body.get("open").and_then(|o| o.as_array()).into_iter().flatten() {
        let name = o.get("name").and_then(|n| n.as_str()).map(str::trim).unwrap_or("");
        let role = o.get("role").and_then(|r| r.as_str()).and_then(Role::parse).ok_or_else(|| format!("`{}` is not a role: reader, suggester, editor or owner", o.get("role").and_then(|r| r.as_str()).unwrap_or("")))?;
        let row = rows.iter().find(|r| crate::team::same_person(&r.name, name)).ok_or_else(|| format!("{} is not on the team", name))?;
        out.push(structure::Open { name: row.name.clone(), role });
    }
    Ok(out)
}

/// `/api/structure…`: the caller's branch's structure, the review cards asked of them and the publish in progress
/// (GET); and every change of structure (POST).
#[allow(clippy::too_many_arguments)] // the request's parts, as the other routes take them
pub(super) fn api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json, json_body: bool, here: Option<&str>) -> Resp {
    let recs = records(ctx);
    // a workspace kept in a bucket: each step of a change of structure is one save of one space (this request is not
    // wrapped in a save of its own, `Does::Steps`); a plain folder just does it
    let told = |moved: crate::bucket::Moved| folder_moved(moved, reg, ctx);
    let bucket = ctx.home.as_ref().map(|home| BucketSaves { home, told: &told });
    let saves: &dyn structure::Saves = match &bucket {
        Some(b) => b,
        None => &structure::Plain,
    };
    let ws = Ws { root: &ctx.root, reg, records: &recs, saves };
    let reach = req.reach(ctx);
    let owner = matches!(req.me, Me::Owner | Me::Nobody);
    let name = usable_name(body, req);
    let on = !ctx.single && ctx.edit.allow && ctx.edit.policy != crate::edit::CommitPolicy::Never;
    let role_in = |id: &str| reach.open_as(id);
    // who opens a space is told to the workspace's owner and the space's Owners only
    let sees_people = |id: &str| owner || role_in(id) == Some(Role::Owner);
    // a publish in progress is told to its branch's person, the workspace's owner and whoever may accept it; to
    // anybody else there is none (security review, B4)
    let sees = |p: &structure::publish::Publishing, draft: &str| owner || p.draft == draft || structure::load(&recs, &p.draft).ok().flatten().is_some_and(|(r, _)| structure::publish::may_accept(&r, owner, &role_in));
    if *method == Method::Get && path == "/api/structure" {
        let Some(by) = name else { return json_response(200, &json!({ "on": on, "mine": null })) };
        let draft = draft_key(req, &by);
        let mut mine = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| structure::card::card(&ws, &r, structure::publish::may_accept(&r, owner, &role_in), true, ctx.require_review, &sees_people));
        let mut asked: Vec<Json> = structure::all(&recs).into_iter().filter(|(r, _)| r.draft != draft && r.asked.is_some() && structure::publish::may_accept(r, owner, &role_in)).map(|(r, _)| structure::card::card(&ws, &r, true, false, ctx.require_review, &sees_people)).collect();
        if owner {
            mine.iter_mut().chain(asked.iter_mut()).for_each(|c| team_tools_routes::told_of_a_merge(reg, ctx, c));
        }
        let publishing = structure::publish::current(&ws).ok().flatten().map(|(p, _)| p).filter(|p| sees(p, &draft)).map(|p| structure::card::publishing_json(&p));
        let suggested: Vec<Json> = suggestions(ctx).into_iter().filter(|s| may_see(s, &by, reach.may_make_space(), &role_in)).map(|s| s.json()).collect();
        let mut spaces: Vec<Json> = Vec::new();
        for s in lock(reg).user_spaces() {
            if let Some(r) = role_in(&s.id) {
                spaces.push(json!({ "id": s.id, "role": r.word(), "may_move": r >= Role::Suggester }));
            }
        }
        let may_cancel = structure::publish::current(&ws).ok().flatten().is_some_and(|(p, _)| sees(&p, &draft));
        return json_response_private(200, &json!({ "on": on, "mine": mine, "asked_of_me": asked, "publishing": publishing, "may_cancel": may_cancel, "suggested": suggested, "spaces": spaces, "may_make_space": reach.may_make_space(), "review_required": ctx.require_review }));
    }
    if *method != Method::Post {
        return json_response(405, &json!({ "error": "method not allowed" }));
    }
    if !write_allowed(req) {
        return fail(403, WRITE_REFUSED);
    }
    if !json_body {
        return fail(415, "send the body as application/json");
    }
    if !on {
        return fail(403, if ctx.single { "this server serves one space: changing spaces needs a workspace of several (lorefile workspace make)" } else { "edit mode is off, or edits aren't committed: changing spaces needs a branch in each space" });
    }
    let Some(by) = name else { return json_response_private(400, &json!({ "error": SAY_WHO, "name_needed": true })) };
    // somebody who may only read, everywhere, changes no space (security review, B3); what more each change needs
    // (Suggester in the spaces it names, Editor to accept) is asked by the change itself
    let may_some = owner || lock(reg).user_spaces().iter().any(|s| role_in(&s.id).is_some_and(|r| r >= Role::Suggester));
    if !may_some {
        return fail(403, "You can read here, not change spaces: an Owner of a space, or the workspace's owner, can let you suggest.");
    }
    let person = crate::trust::who_said(&by);
    let draft = draft_key(req, &by);
    // where whoever publishes may publish: Editor or better, or the workspace's owner (security review, B2)
    let may_publish = |id: &str| owner || role_in(id).is_some_and(|r| r >= Role::Editor);
    let who = Who { draft: &draft, person: &person, by: &by, role: &role_in, private: true };
    // a space made on disk since: found before the change looks for it
    lock(reg).rescan();
    // what an AI's suggested change of spaces would do, nothing written (0.4.31, "Look first"): to whoever sees it
    if path == "/api/structure/suggested/look" {
        return match read_suggestion(ctx, &by, str_field(body, "id"), reach.may_make_space(), &role_in) {
            // a new space holds nothing yet: what it would be made with (0.4.38)
            Ok((s, _)) if s.op == "make_space" => json_response_private(200, &json!({ "ok": true, "id": s.id, "op": s.op, "words": s.words(), "new_space": s.new_space, "description": s.description, "builds_on": s.builds_on, "template": s.template, "internal": s.internal })),
            Ok((s, _)) => {
                let opens = if s.op == "split_space" { format!("{} opens for you (its Owner, on your branch), the workspace's owner and everybody set to every space; it goes live at Publish", crate::spaces::slug(&s.new_space)) } else { String::new() };
                let mut j = structure::moves::look(&ws, &who, &s.op, &s.space, &s.to, &s.new_space, &s.names, &opens, s.as_base);
                j["id"] = json!(s.id);
                j["words"] = json!(s.words());
                json_response_private(200, &j)
            }
            Err(e) => json_response_private(404, &json!({ "error": e })),
        };
    }
    let space = str_field(body, "space").trim().to_string();
    let space = if space.is_empty() { here.map(str::to_string).unwrap_or_default() } else { space };
    let cfg_for = |dir: &Path| ctx.edit.for_space(dir, &ctx.root);
    let touched_before = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| r.touched()).unwrap_or_default();
    // what a move answers besides its words: its id (for Undo) and how many it moved and pointed
    let mut extra = json!({});
    // a new space whose id is still on somebody's list asks first (access per space, Part 10; security review, S3);
    // only the workspace's owner keeps those lists
    if matches!(path, "/api/structure/space" | "/api/structure/split") {
        let id = crate::spaces::slug(str_field(body, "name"));
        if !id.is_empty() && !lock(reg).spaces.contains_key(&id) {
            if str_field(body, "listed") == "keep" && !owner {
                return fail(403, "Only the workspace's owner keeps the lists that still name an old space's id: clear them, or give the new space another name.");
            }
            if let Some(ask) = still_listed(req, ctx, &id, body) {
                return ask;
            }
        }
    }
    let done: Result<String, String> = match path {
        "/api/structure/space" => opens(ctx, body).and_then(|o| super::bases_named(reg, &reach, body).map(|b| (o, b))).and_then(|(o, b)| structure::shape::make_space(&ws, &who, str_field(body, "name"), o, reach.may_make_space(), str_field(body, "from"), &b)).and_then(|s| {
            let keys = cleared(req, reg, ctx, &ws, &who, &s.id, body)?;
            Ok(format!("Made {} on your branch: you, the workspace's owner and whoever could accept your branch see it; it goes live at Publish{}", s.id, keys))
        }),
        // what a move would do, nothing written (the page's preview sheet)
        "/api/structure/preview" => {
            extra = structure::moves::preview(&ws, &who, &names(body), &space, str_field(body, "to"));
            Ok(extra["words"].as_str().or_else(|| extra["problem"].as_str()).unwrap_or("").to_string())
        }
        "/api/structure/move" => structure::moves::move_defs(&ws, &who, &names(body), &space, str_field(body, "to"), &Default::default()).map(|d| {
            extra = json!({ "move": d.id, "moved": d.moved.len(), "pointed": d.pointed.len(), "stubs": d.moved.iter().filter(|m| m.stub).count() });
            d.said
        }),
        "/api/structure/split" => opens(ctx, body).and_then(|o| structure::shape::split(&ws, &who, &space, str_field(body, "name"), o, &names(body), reach.may_make_space(), Some(str_field(body, "description")), body.get("as_base").and_then(|v| v.as_bool()).unwrap_or(false))).and_then(|(s, d)| {
            let keys = cleared(req, reg, ctx, &ws, &who, &s.id, body)?;
            Ok(format!("Split {}: {} is new on your branch. {}{}", space, s.id, d.said, keys))
        }),
        "/api/structure/merge" => structure::shape::merge(&ws, &who, &space, str_field(body, "into")),
        "/api/structure/choose" => structure::shape::choose(&ws, &who, &space, str_field(body, "kind"), str_field(body, "name"), str_field(body, "choice"), body.get("rename").and_then(|r| r.as_str())),
        "/api/structure/people" => structure::shape::people(&ws, &who, &space, body.get("add").and_then(|a| a.as_bool()).unwrap_or(false)),
        "/api/structure/undo" => {
            if let Some(m) = body.get("move").and_then(|m| m.as_str()) {
                structure::undo::undo(&ws, &who, m)
            } else if let Some(f) = body.get("merge").and_then(|m| m.as_str()) {
                structure::undo::undo_merge(&ws, &who, f)
            } else if let Some(s) = body.get("new_space").and_then(|m| m.as_str()) {
                structure::shape::drop_space(&ws, &who, s)
            } else {
                Err("say what to undo: move, merge or new_space".into())
            }
        }
        "/api/structure/discard" => structure::undo::discard(&ws, &who),
        "/api/structure/update" => structure::update::update(&ws, &who).map(|u| u.words()),
        "/api/structure/settle" => structure::update::settle(&ws, &who, str_field(body, "name"), str_field(body, "kind"), str_field(body, "from"), str_field(body, "take")),
        "/api/structure/ask" => {
            let says: String = str_field(body, "says").trim().chars().take(500).collect();
            // what the reviewer accepts is what the branch is now
            let seen = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| structure::publish::seen(&ws, &r)).unwrap_or_default();
            // one save of the workspace's own files, as every structure write (engineering review, B2)
            ws.record(&draft, &person, |r| {
                if r.is_empty() {
                    return Err("your branch changes no space's structure: there is nothing to review".to_string());
                }
                r.asked = Some(structure::Asked { by: person.clone(), at: crate::proposals::now(), says: says.clone(), seen: seen.clone() });
                r.not_now = None;
                Ok(())
            })
            .map(|_| "Asked for a review: it waits in the Needs you of whoever may accept it".to_string())
        }
        // Cancel a publish in progress: its branch's person, the workspace's owner, or whoever may accept the branch
        // (who may have begun it by accepting it: security review S5 and its re-check); to anybody else there is none
        "/api/structure/cancel" => match structure::publish::current(&ws).ok().flatten() {
            Some((p, _)) if sees(&p, &draft) => structure::publish::cancel(&ws).map(|p| format!("Stopped publishing {}'s branch after {} of {} steps{}. Nothing is in neither place, and Publish (or an Accept) begins it again", p.person, p.done(), p.steps.len(), p.stays())),
            _ => Err("no publish is in progress".into()),
        },
        // a save on the person's own branch, in a space its structure touches, taken out from the banner (a save the
        // space's policy holds, security review S5): never one of the change of structure's own
        "/api/structure/take_out" => match structure::load(&recs, &draft).ok().flatten() {
            Some((r, _)) => structure::shape::take_out(&ws, &who, &r, &space, str_field(body, "save")),
            None => Err("your branch changes no space's structure: take it out in the space, on its Publish screen".into()),
        },
        // Finish: the publish in progress, never a branch the body names, by its person, the workspace's owner or
        // whoever may accept it; anybody else is told there is none (security review, B3)
        "/api/structure/finish" => match structure::publish::current(&ws).ok().flatten() {
            Some((p, _)) if sees(&p, &draft) => structure::publish::finish(&ws, &by, &cfg_for, &may_publish).map(|p| format!("Published {}'s branch: {} steps, every space live", p.person, p.steps.len())),
            _ => Err("no publish is in progress".into()),
        },
        "/api/structure/publish" | "/api/structure/accept" | "/api/structure/not_now" => {
            let whose = if path == "/api/structure/publish" { draft.clone() } else { str_field(body, "draft").trim().to_string() };
            let rec = structure::load(&recs, &whose).ok().flatten().map(|(r, _)| r);
            let own = whose == draft;
            // a branch somebody may not accept is answered as one that changes nothing
            let rec = rec.filter(|r| own || structure::publish::may_accept(r, owner, &role_in));
            match (path, rec) {
                (_, None) => Err("that branch changes no space's structure".into()),
                ("/api/structure/not_now", Some(r)) => {
                    if own {
                        Err("only somebody who may accept another person's branch says Not now on it".into())
                    } else {
                        let says: String = str_field(body, "says").trim().chars().take(500).collect();
                        ws.record(&whose, &r.person, |x| {
                            x.not_now = Some(structure::Asked { by: person.clone(), at: crate::proposals::now(), says: says.clone(), seen: String::new() });
                            x.asked = None;
                            Ok(())
                        })
                        .map(|_| format!("Not now on {}'s branch: it stays on their branch, with your reason", r.person))
                    }
                }
                (p, Some(r)) => {
                    let seen_now = structure::publish::seen(&ws, &r);
                    let seen = str_field(body, "seen").trim();
                    if p == "/api/structure/publish" && ctx.require_review {
                        Err(REVIEW_FIRST.to_string())
                    } else if let Some(no) = (p == "/api/structure/accept").then(|| own_structure(req, ctx, &r, &draft)).flatten() {
                        Err(no)
                    } else if !structure::publish::may_accept(&r, owner, &role_in) {
                        Err(if r.merges.is_empty() { "Publishing it needs an Editor or an Owner in every space it touches, or the workspace's owner: Ask for review".to_string() } else { "A merge archives a space, which the workspace's owner does: Ask for review".to_string() })
                    } else if p == "/api/structure/accept" && !seen.is_empty() && seen != seen_now {
                        Err(format!("{}'s branch changed since you opened it: look at it again, then Accept", r.person))
                    } else if p == "/api/structure/accept" && seen.is_empty() && r.asked.as_ref().is_some_and(|a| !a.seen.is_empty() && a.seen != seen_now) {
                        Err(format!("{}'s branch changed since they asked for a review: look at it again, then Accept", r.person))
                    } else if structure::publish::current(&ws).ok().flatten().is_some_and(|(b, _)| b.draft != whose && !sees(&b, &draft)) {
                        // another branch's publish, which this caller may not see: no names, no branch, no steps
                        // (security re-check, N2)
                        Err("Another publish is in progress in this workspace: try again shortly.".to_string())
                    } else if let Some(no) = r.merges.iter().any(|m| m.add_people != Some(false)).then(|| team_tools_routes::merge_waits(ctx)).flatten() {
                        Err(no)
                    } else {
                        let look = structure::card::said_at_publish(&ws, &whose);
                        structure::publish::start(&ws, &whose, &by, &cfg_for, &may_publish).map(|p| format!("Published {}'s branch in {} steps: every agent reads it now{}", p.person, p.steps.len(), look))
                    }
                }
            }
        }
        "/api/structure/suggested/accept" | "/api/structure/suggested/not_now" => suggested(ctx, &ws, &who, path.ends_with("accept"), str_field(body, "id"), reach.may_make_space(), &role_in),
        _ => return json_response(404, &json!({ "error": "not found" })),
    };
    // each space whose branch changed: its drafts are read again
    let mut touched = touched_before;
    touched.extend(structure::load(&recs, &draft).ok().flatten().map(|(r, _)| r.touched()).unwrap_or_default());
    if !space.is_empty() {
        touched.push(space.clone());
    }
    for id in &touched {
        forget_drafts(ctx, id);
    }
    ctx.changes.other();
    match done {
        Ok(words) => {
            let mine = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| structure::card::card(&ws, &r, structure::publish::may_accept(&r, owner, &role_in), true, ctx.require_review, &sees_people));
            let mut j = json!({ "ok": true, "written": true, "summary": words, "mine": mine });
            if let (Some(o), Some(e)) = (j.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            json_response_private(200, &j)
        }
        Err(e) => {
            let publishing = structure::publish::current(&ws).ok().flatten().map(|(p, _)| p).filter(|p| sees(p, &draft)).map(|p| structure::card::publishing_json(&p));
            json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "publishing": publishing }))
        }
    }
}

// ---- an AI's suggested move, merge or split (Part 10) -------------------------------------------------------

use crate::structure::suggest::Suggestion;

fn suggestions(ctx: &Ctx) -> Vec<Suggestion> {
    crate::structure::suggest::all(&records(ctx))
}

/// Whether somebody sees an AI's suggestion: it is for them (or for nobody in particular), and they may suggest in
/// its space.
/// A space an AI suggested (0.4.38, `make_space`) is in no space yet: whoever may make one sees it, and the person whose
/// AI asked.
fn may_see(s: &Suggestion, by: &str, may_make: bool, role_in: &dyn Fn(&str) -> Option<Role>) -> bool {
    if s.op == MAKE_SPACE {
        return may_make || s.person.as_deref().is_some_and(|p| crate::team::same_person(p, &crate::trust::who_said(by)));
    }
    s.person.as_deref().is_none_or(|p| crate::team::same_person(p, &crate::trust::who_said(by))) && role_in(&s.space).is_some_and(|r| r >= Role::Suggester)
}

/// An AI's suggestion by its id, and the name of its record, to somebody who sees it: one they can't see is answered
/// as one that isn't there (security review, S4).
fn read_suggestion(ctx: &Ctx, by: &str, id: &str, may_make: bool, role_in: &dyn Fn(&str) -> Option<Role>) -> Result<(Suggestion, String), String> {
    use crate::structure::records::Records;
    let recs = records(ctx);
    let name = format!("suggested-{}.json", id.trim());
    let none = || format!("there is no suggestion {} waiting", id.trim());
    if !crate::structure::records::ok_name(&name) {
        return Err(none());
    }
    let Some((text, _)) = recs.read(&name)? else { return Err(none()) };
    let s: Suggestion = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if !may_see(&s, by, may_make, role_in) {
        return Err(none());
    }
    Ok((s, name))
}

/// The op of a space an AI suggested.
const MAKE_SPACE: &str = "make_space";

/// The space an AI suggested is made (New space, 0.4.38): its suggestion goes, and any other that asked for the same one.
pub(super) fn made_suggested(req: &Asked, ctx: &Ctx, by: &str, id: &str, made: &str) {
    use crate::structure::records::Records;
    let recs = records(ctx);
    let reach = req.reach(ctx);
    for s in suggestions(ctx).into_iter().filter(|s| s.op == MAKE_SPACE && (s.id == id || crate::spaces::slug(&s.new_space) == made)) {
        if may_see(&s, by, reach.may_make_space(), &|x: &str| reach.open_as(x)) {
            let name = format!("suggested-{}.json", s.id);
            if let Ok(Some((_, v))) = recs.read(&name) {
                let _ = recs.remove(&name, &v);
            }
        }
    }
}

/// Accept (on the accepter's own branch) or set aside an AI's suggestion: one somebody can't see is answered as one
/// that isn't there (security review, S4).
fn suggested(ctx: &Ctx, ws: &Ws, who: &Who, accept: bool, id: &str, may_make: bool, role_in: &dyn Fn(&str) -> Option<Role>) -> Result<String, String> {
    use crate::structure::records::Records;
    let recs = records(ctx);
    let (s, name) = read_suggestion(ctx, who.by, id, may_make, role_in)?;
    if accept && s.op == MAKE_SPACE {
        return Err(format!("Make {} on New space, where you see who opens it: it is filled in from this suggestion", s.new_space));
    }
    let words = if accept {
        let done = match s.op.as_str() {
            "merge_space" => structure::shape::merge(ws, who, &s.space, &s.to),
            "split_space" => structure::shape::split(ws, who, &s.space, &s.new_space, Vec::new(), &s.names, may_make, Some(if s.description.trim().is_empty() { s.reason.as_str() } else { s.description.as_str() }), s.as_base).map(|(n, d)| format!("Split {}: {} is new on your branch. {}", s.space, n.id, d.said)),
            _ => structure::moves::move_defs(ws, who, &s.names, &s.space, &s.to, &Default::default()).map(|d| d.said),
        }?;
        format!("Accepted onto your branch: {}", done)
    } else {
        format!("Set aside: {}", s.words())
    };
    // one save of the workspace's own files (engineering review, B2)
    ws.save(|| match recs.read(&name)? {
        Some((_, v)) => recs.remove(&name, &v).map_err(|e| e.to_string()),
        None => Ok(()),
    })?;
    Ok(words)
}

/// Whether accepting `r` would be accepting one's own branch (security review, S2), as a per-space draft's Accept
/// says it (`own_draft`): by the branch, by the person signed in, and for the owner's login token, a branch whose
/// person is nobody on the team is the owner's own, whatever name was typed.
fn own_structure(req: &Asked, ctx: &Ctx, r: &structure::Record, draft: &str) -> Option<String> {
    let own = "Nobody accepts their own branch: Publish it, or Ask for review".to_string();
    if r.draft == draft {
        return Some(own);
    }
    if let Some(p) = req.me.person() {
        return crate::team::same_person(&p.name, &r.person).then_some(own);
    }
    if req.me.host().is_some() {
        return None;
    }
    if ctx.person_named(&r.person).is_some() {
        return None;
    }
    Some(format!("{}'s branch was made with the login token, and everybody who signs in with it counts as one person here, the owner. One of the people on the team accepts it (Settings › Team).", r.person))
}

/// A new space's id, cleared from the lists that still named it when its maker said so (`listed: clear`), as New
/// space does (`open_new_space`): one save of the workspace's own files. The customer keys it revoked, as the end of the
/// answer's sentence. When somebody would still be on a list, the space is taken off the branch again.
fn cleared(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, ws: &Ws, who: &Who, id: &str, body: &Json) -> Result<String, String> {
    if str_field(body, "listed") != "clear" {
        return Ok(String::new());
    }
    let mut did = json!(null);
    let saved = ws.save(|| {
        did = clear_listed(req, reg, ctx, id, body)?;
        Ok(())
    });
    if let Err(why) = saved {
        let _ = structure::shape::drop_space(ws, who, id);
        return Err(why);
    }
    Ok(match did["keys_revoked"].as_u64() {
        None => String::new(),
        Some(1) => ". It revoked the customer key that read the old one".into(),
        Some(n) => format!(". It revoked the {} customer keys that read the old one", n),
    })
}
