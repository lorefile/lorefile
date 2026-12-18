//! The page's routes for changing a workspace's spaces on a branch (specs/2026-12-18-changing-spaces-on-your-branch.md),
//! `/api/structure…`, and who sees a space made on somebody's branch. A child of `serve`, so it uses the server's
//! own sign-in, names and answers; the work itself is `crate::structure`'s.

use super::*;
use crate::structure::{self, moves::Who, records::Folder, Viewer, Ws};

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
    match &req.me {
        Me::Owner | Me::Nobody => structure::hidden(&recs, Viewer::Owner),
        Me::Person(p) => structure::hidden(&recs, Viewer::Person { draft: &crate::branch::draft_id(&p.name), access: &r.access }),
        Me::Host(h) => structure::hidden(&recs, Viewer::Person { draft: &h.draft, access: &r.access }),
    }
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
    structure::hidden(&records(ctx), Viewer::Ai { draft: key.as_deref() })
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
    if *method == Method::Get && path == "/api/structure" {
        let Some(by) = name else { return json_response(200, &json!({ "on": on, "mine": null })) };
        let draft = draft_key(req, &by);
        let mine = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| structure::card::card(&ws, &r, structure::publish::may_accept(&r, owner, &role_in), true, ctx.require_review));
        let asked: Vec<Json> = structure::all(&recs).into_iter().filter(|(r, _)| r.draft != draft && r.asked.is_some() && structure::publish::may_accept(r, owner, &role_in)).map(|(r, _)| structure::card::card(&ws, &r, true, false, ctx.require_review)).collect();
        let publishing = structure::publish::current(&ws).ok().flatten().map(|(p, _)| p).filter(|p| p.draft == draft || structure::load(&recs, &p.draft).ok().flatten().is_none_or(|(r, _)| structure::publish::may_accept(&r, owner, &role_in))).map(|p| structure::card::publishing_json(&p));
        let suggested: Vec<Json> = suggestions(ctx).into_iter().filter(|s| s.person.as_deref().is_none_or(|p| crate::team::same_person(p, &crate::trust::who_said(&by))) && role_in(&s.space).is_some_and(|r| r >= Role::Suggester)).map(|s| s.json()).collect();
        let mut spaces: Vec<Json> = Vec::new();
        for s in lock(reg).user_spaces() {
            if let Some(r) = role_in(&s.id) {
                spaces.push(json!({ "id": s.id, "role": r.word(), "may_move": r >= Role::Suggester }));
            }
        }
        return json_response_private(200, &json!({ "on": on, "mine": mine, "asked_of_me": asked, "publishing": publishing, "suggested": suggested, "spaces": spaces, "may_make_space": reach.may_make_space(), "review_required": ctx.require_review }));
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
    let person = crate::trust::who_said(&by);
    let draft = draft_key(req, &by);
    let who = Who { draft: &draft, person: &person, by: &by, role: &role_in, private: true };
    // a space made on disk since: found before the change looks for it
    lock(reg).rescan();
    let space = str_field(body, "space").trim().to_string();
    let space = if space.is_empty() { here.map(str::to_string).unwrap_or_default() } else { space };
    let cfg_for = |dir: &Path| ctx.edit.for_space(dir, &ctx.root);
    let touched_before = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| r.touched()).unwrap_or_default();
    // what a move answers besides its words: its id (for Undo) and how many it moved and pointed
    let mut extra = json!({});
    let done: Result<String, String> = match path {
        "/api/structure/space" => opens(ctx, body).and_then(|o| structure::shape::make_space(&ws, &who, str_field(body, "name"), o, reach.may_make_space(), str_field(body, "from"))).map(|s| format!("Made {} on your branch: you, the workspace's owner and whoever could accept your branch see it; it goes live at Publish", s.id)),
        // what a move would do, nothing written (the page's preview sheet)
        "/api/structure/preview" => {
            extra = structure::moves::preview(&ws, &who, &names(body), &space, str_field(body, "to"));
            Ok(extra["words"].as_str().or_else(|| extra["problem"].as_str()).unwrap_or("").to_string())
        }
        "/api/structure/move" => structure::moves::move_defs(&ws, &who, &names(body), &space, str_field(body, "to"), &Default::default()).map(|d| {
            extra = json!({ "move": d.id, "moved": d.moved.len(), "pointed": d.pointed.len(), "stubs": d.moved.iter().filter(|m| m.stub).count() });
            d.said
        }),
        "/api/structure/split" => opens(ctx, body).and_then(|o| structure::shape::split(&ws, &who, &space, str_field(body, "name"), o, &names(body), reach.may_make_space())).map(|(s, d)| format!("Split {}: {} is new on your branch. {}", space, s.id, d.said)),
        "/api/structure/merge" => structure::shape::merge(&ws, &who, &space, str_field(body, "into")),
        "/api/structure/choose" => structure::shape::choose(&ws, &who, &space, str_field(body, "kind"), str_field(body, "name"), str_field(body, "choice"), body.get("rename").and_then(|r| r.as_str())),
        "/api/structure/people" => structure::shape::people(&ws, &who, &space, body.get("add").and_then(|a| a.as_bool()).unwrap_or(false)),
        "/api/structure/undo" => {
            if let Some(m) = body.get("move").and_then(|m| m.as_str()) {
                structure::moves::undo(&ws, &who, m)
            } else if let Some(f) = body.get("merge").and_then(|m| m.as_str()) {
                structure::shape::undo_merge(&ws, &who, f)
            } else if let Some(s) = body.get("new_space").and_then(|m| m.as_str()) {
                structure::shape::drop_space(&ws, &who, s)
            } else {
                Err("say what to undo: move, merge or new_space".into())
            }
        }
        "/api/structure/discard" => structure::shape::discard(&ws, &who),
        "/api/structure/update" => structure::update::update(&ws, &who).map(|u| u.words()),
        "/api/structure/settle" => structure::update::settle(&ws, &who, str_field(body, "name"), str_field(body, "take")),
        "/api/structure/ask" => {
            let says: String = str_field(body, "says").trim().chars().take(500).collect();
            structure::change(&recs, &draft, &person, |r| {
                if r.is_empty() {
                    return Err("your branch changes no space's structure: there is nothing to review".to_string());
                }
                r.asked = Some(structure::Asked { by: person.clone(), at: crate::proposals::now(), says: says.clone() });
                r.not_now = None;
                Ok(())
            })
            .map(|_| "Asked for a review: it waits in the Needs you of whoever may accept it".to_string())
        }
        "/api/structure/publish" | "/api/structure/accept" | "/api/structure/finish" | "/api/structure/not_now" => {
            let whose = if path == "/api/structure/publish" { draft.clone() } else { str_field(body, "draft").trim().to_string() };
            let in_progress = structure::publish::current(&ws).ok().flatten().map(|(p, _)| p);
            let whose = if path == "/api/structure/finish" && whose.is_empty() { in_progress.as_ref().map(|p| p.draft.clone()).unwrap_or_default() } else { whose };
            let rec = structure::load(&recs, &whose).ok().flatten().map(|(r, _)| r);
            let own = whose == draft;
            match (path, rec) {
                ("/api/structure/finish", r) => {
                    let ok = own || r.as_ref().is_none_or(|r| structure::publish::may_accept(r, owner, &role_in));
                    if !ok {
                        Err("only its person or whoever may accept it finishes this publish".into())
                    } else {
                        structure::publish::finish(&ws, &by, &cfg_for).map(|p| format!("Published {}'s branch: {} steps, every space live", p.person, p.steps.len()))
                    }
                }
                (_, None) => Err("that branch changes no space's structure".into()),
                ("/api/structure/not_now", Some(r)) => {
                    if own || !structure::publish::may_accept(&r, owner, &role_in) {
                        Err("only somebody who may accept another person's branch says Not now on it".into())
                    } else {
                        let says: String = str_field(body, "says").trim().chars().take(500).collect();
                        structure::change(&recs, &whose, &r.person, |x| {
                            x.not_now = Some(structure::Asked { by: person.clone(), at: crate::proposals::now(), says: says.clone() });
                            x.asked = None;
                            Ok(())
                        })
                        .map(|_| format!("Not now on {}'s branch: it stays on their branch, with your reason", r.person))
                    }
                }
                (p, Some(r)) => {
                    if p == "/api/structure/publish" && ctx.require_review {
                        Err(REVIEW_FIRST.to_string())
                    } else if p == "/api/structure/accept" && own {
                        Err("Nobody accepts their own branch: Publish it, or Ask for review".to_string())
                    } else if !structure::publish::may_accept(&r, owner, &role_in) {
                        Err(if r.merges.is_empty() { "Publishing it needs an Editor or an Owner in every space it touches, or the workspace's owner: Ask for review".to_string() } else { "A merge archives a space, which the workspace's owner does: Ask for review".to_string() })
                    } else {
                        structure::publish::start(&ws, &whose, &by, &cfg_for).map(|p| format!("Published {}'s branch in {} steps: every agent reads it now", p.person, p.steps.len()))
                    }
                }
            }
        }
        "/api/structure/suggested/accept" | "/api/structure/suggested/not_now" => suggested(ctx, &ws, &who, path.ends_with("accept"), str_field(body, "id"), reach.may_make_space()),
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
            let mine = structure::load(&recs, &draft).ok().flatten().map(|(r, _)| structure::card::card(&ws, &r, structure::publish::may_accept(&r, owner, &role_in), true, ctx.require_review));
            let mut j = json!({ "ok": true, "written": true, "summary": words, "mine": mine });
            if let (Some(o), Some(e)) = (j.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            json_response_private(200, &j)
        }
        Err(e) => {
            let publishing = structure::publish::current(&ws).ok().flatten().map(|(p, _)| structure::card::publishing_json(&p));
            json_response_private(409, &json!({ "error": if edit::is_silent(&e) { edit::git_silent_save() } else { e }, "publishing": publishing }))
        }
    }
}

// ---- an AI's suggested move, merge or split (Part 10) -------------------------------------------------------

use crate::structure::suggest::Suggestion;

fn suggestions(ctx: &Ctx) -> Vec<Suggestion> {
    crate::structure::suggest::all(&records(ctx))
}

/// Accept (on the accepter's own branch) or set aside an AI's suggestion.
fn suggested(ctx: &Ctx, ws: &Ws, who: &Who, accept: bool, id: &str, may_make: bool) -> Result<String, String> {
    use crate::structure::records::Records;
    let recs = records(ctx);
    let name = format!("suggested-{}.json", id.trim());
    let Some((text, v)) = recs.read(&name)? else { return Err(format!("there is no suggestion {} waiting", id)) };
    let s: Suggestion = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let words = if accept {
        let done = match s.op.as_str() {
            "merge_space" => structure::shape::merge(ws, who, &s.space, &s.to),
            "split_space" => structure::shape::split(ws, who, &s.space, &s.new_space, Vec::new(), &s.names, may_make).map(|(n, d)| format!("Split {}: {} is new on your branch. {}", s.space, n.id, d.said)),
            _ => structure::moves::move_defs(ws, who, &s.names, &s.space, &s.to, &Default::default()).map(|d| d.said),
        }?;
        format!("Accepted onto your branch: {}", done)
    } else {
        format!("Set aside: {}", s.words())
    };
    recs.remove(&name, &v).map_err(|e| e.to_string())?;
    Ok(words)
}
