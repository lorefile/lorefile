//! A team's other tools on the server (specs/2027-01-01-team-tools-open-source.md): `--team-tools`, the two tools on
//! `/mcp`, and `/api/team-tools…` for the page. What they do is in `team_tools`; here is who asks, and which folder.
//!
//! `/api/team-tools`:
//! - `GET`: for the owner everything the Tools page shows; for one of the people what they may use themselves.
//! - `POST`: add an MCP. `/signs-in`: where one signs in with a client ID and secret. `/stop`: stop or start them all.
//! - `/log` (`GET`): the newest calls and changes.
//! - `/entries/<name>/<what>`: look, show, on, off, key, sign-in, mark, give, take, stop, remove.
//! - `/keys` and `/keys/<name>/<what>`: make an app key; mark, replace, set.
//!
//! None of these, and no `read_with_tool`, runs inside a save of a bucket (`kept_answer`, `Does::Calls`).

use super::*;
use crate::api::{HostWho, TeamTools, TeamToolsLists, TeamToolsLog};
use crate::team_tools::access::{and, crosses, gains, given, group_words, readable, space_words, Gives, May, To, Who};
use crate::team_tools::call::{result, two_tools, Caller as By, NoTools, FIND, KEY_CALLS, LINES, READ};
use crate::team_tools::files::{Files, Shared};
use crate::team_tools::keeper::{From as LockFrom, OwnLock};
use crate::team_tools::keys;
use crate::team_tools::outside::{Allowed, Doors, FROM, MINE};
use crate::team_tools::owner::{New, ASKS};
use crate::team_tools::{visible, Door, Entry, Kept, Memory, Tool, Tools, Why, LOG_DAYS, LOG_PAGE, MOST};

/// Calls to other servers at once: for one workspace, and in the whole process. A host answers every workspace with 16
/// threads: some stay free whatever the other servers do, and no workspace whose MCPs never answer holds them all.
const AT_ONCE: (usize, usize) = (16, 16);
const AT_ONCE_IN_AN_APP: (usize, usize) = (4, 12);
const _: () = assert!(AT_ONCE_IN_AN_APP.0 < AT_ONCE_IN_AN_APP.1 && AT_ONCE_IN_AN_APP.1 < 16);
/// The log's newest lines looked through for those of one caller: each is a file of its own in a bucket.
const LOOKED_THROUGH: usize = 500;

/// What `--team-tools` switches on.
pub(super) struct On {
    /// What an app's own places are asked for; a server's own files need no name.
    ws: String,
    set: TeamTools,
    doors: Arc<Doors>,
    lock: OwnLock,
    memory: Memory,
    at_once: (usize, usize),
}

impl On {
    /// Checked where the server starts. `own`: the names it is reached by.
    pub(super) fn new(set: TeamTools, root: &Path, login: bool, bucket: bool, own: Vec<String>, port: Option<u16>, space: Option<&str>) -> Result<On, String> {
        if !login {
            return Err(crate::team_tools::NEEDS_SIGN_IN.into());
        }
        let (ws, allowed) = fits(&set, space)?;
        let typed_only = space.is_some() || set.lists.is_some();
        Ok(On { ws, set, doors: Arc::new(Doors { allowed, own, port, typed_only }), lock: OwnLock::new(root, bucket), memory: Memory::default(), at_once: if space.is_some() { AT_ONCE_IN_AN_APP } else { AT_ONCE } })
    }
}

/// What an app's places are asked for, and the addresses inside the network; or why these settings can't be used. `space`:
/// the name a host was asked for.
pub(crate) fn fits(set: &TeamTools, space: Option<&str>) -> Result<(String, Vec<Allowed>), String> {
    let allowed = set.allow.iter().map(|a| Allowed::parse(a).map_err(|e| format!("--team-tools-allow: {}", e))).collect::<Result<Vec<_>, _>>()?;
    let ws = match (space, &set.workspace) {
        (Some(s), _) => s.to_string(),
        (None, Some(w)) if !w.trim().is_empty() => w.clone(),
        (None, _) if set.replaced() => return Err("your app keeps some of the team tools' places itself, so say whose they are: TeamTools::workspace(\"acme\")".into()),
        (None, _) => String::new(),
    };
    Ok((ws, allowed))
}

/// The folder's lists on a server with a bucket. `inside`: this request runs in one of the bucket's own reads or saves
/// already, which then has the news in, and saves what is changed.
struct InBucket<'a> {
    ctx: &'a Ctx,
    reg: &'a Mutex<Registry>,
    home: &'a crate::bucket::Home,
    inside: bool,
}

impl Shared for InBucket<'_> {
    fn read(&self, f: &mut dyn FnMut()) {
        if self.inside {
            return f();
        }
        self.home.read_in_now(None, &|moved| folder_moved(moved, self.reg, self.ctx), |_| f())
    }

    fn save(&self, f: &mut dyn FnMut()) -> Result<(), String> {
        if self.inside {
            f();
            return Ok(());
        }
        self.home.write_lists(&|moved| folder_moved(moved, self.reg, self.ctx), |_| f())
    }

    fn put(&self, name: &str, bytes: &[u8], was: Option<u64>) -> Result<u64, String> {
        self.home.note_put(name, bytes, was)
    }

    fn names(&self, folder: &str, after: &str, most: usize) -> Result<Vec<String>, String> {
        self.home.note_names(folder, after, most)
    }

    fn get(&self, names: &[String]) -> Result<Vec<Vec<u8>>, String> {
        self.home.notes(names)
    }

    fn drop(&self, names: &[String]) {
        self.home.note_drop(names)
    }
}

/// The log, which also says what the owner changed, for the events after the answer.
struct Telling<'a> {
    log: &'a dyn TeamToolsLog,
    did: Mutex<Vec<(String, String)>>,
}

impl TeamToolsLog for Telling<'_> {
    fn start(&self, ws: &str, at: i64, line: &str) -> Result<String, String> {
        let id = self.log.start(ws, at, line)?;
        if let Ok(v) = serde_json::from_str::<Json>(line) {
            if let (Some(by), Some(did)) = (v["who"].as_str(), v["did"].as_str()) {
                let mut all = crate::team_tools::lock(&self.did);
                match did.strip_suffix(crate::team_tools::NOT_SAVED) {
                    // what wasn't done after all is no event: not the line that said it, nor this one
                    Some(not) => all.retain(|(_, d)| d != not),
                    None => all.push((by.to_string(), did.to_string())),
                }
            }
        }
        Ok(id)
    }

    fn end(&self, ws: &str, id: &str, at: i64, line: &str) -> Result<(), String> {
        self.log.end(ws, id, at, line)
    }

    fn latest(&self, ws: &str, below: Option<i64>, most: usize) -> Result<Vec<String>, String> {
        self.log.latest(ws, below, most)
    }
}

/// Everything a request needs of the team's tools, and what of it changed told as events.
fn with<T>(on: &On, reg: &Mutex<Registry>, ctx: &Ctx, inside: bool, f: impl FnOnce(&Tools) -> T) -> T {
    let bucket = ctx.home.as_ref().map(|home| InBucket { ctx, reg, home, inside });
    let files = Files::new(&ctx.root, bucket.as_ref().map(|b| b as &dyn Shared));
    let telling = Telling { log: on.set.log.as_deref().map(|l| l as &dyn TeamToolsLog).unwrap_or(&files), did: Mutex::new(Vec::new()) };
    let tools = Tools {
        ws: &on.ws,
        lists: on.set.lists.as_deref().map(|l| l as &dyn TeamToolsLists).unwrap_or(&files),
        lock: on.set.lock.as_deref().map(|l| l as &dyn crate::api::TeamToolsLock).unwrap_or(&on.lock),
        lock_far: on.set.lock.is_some(),
        log: &telling,
        limits: on.set.limits.as_deref().map(|l| l as &dyn crate::api::TeamToolsLimits).unwrap_or(&on.memory),
        doors: Arc::clone(&on.doors),
        memory: &on.memory,
        here_at_once: on.at_once.0,
        most_at_once: on.at_once.1,
    };
    let given = f(&tools);
    let did = std::mem::take(&mut *crate::team_tools::lock(&telling.did));
    for (by, did) in did {
        crate::events::emit(&ctx.root, crate::events::team_tools_changed(&by, &did)); // event: no activity line in a space: it is the workspace's, a line in the team tools' own log
    }
    given
}

/// Change the folder's own list of keys, as `Files` changes its own: saved in the bucket when there is one.
fn save_lists(reg: &Mutex<Registry>, ctx: &Ctx, f: &mut dyn FnMut() -> Result<(), tokens::Fail>) -> Result<(), Why> {
    let Some(home) = &ctx.home else { return keys::here(f) };
    let mut out = Ok(());
    InBucket { ctx, reg, home, inside: false }.save(&mut || out = f()).map_err(|e| (503, e))?;
    out.map_err(keys::why)
}

// ---------------------------------------------------------------------------
// Who asks
// ---------------------------------------------------------------------------

/// The spaces somebody opens, with their role in each: the workspace's own, live ones. Not an archived one, one that is on
/// somebody's branch, or one that is gone: a list may still name those, and they give nobody anything.
fn opens(ctx: &Ctx, reg: &Mutex<Registry>, access: &Access) -> Vec<(String, Role)> {
    let Ok(archived) = archived_ids(ctx) else { return Vec::new() };
    let branch = if ctx.single { Vec::new() } else { structure_routes::on_branch(ctx) };
    let ids: Vec<String> = lock(reg).user_spaces().iter().map(|s| s.id.clone()).collect();
    ids.into_iter().filter(|id| !archived.contains(id) && !branch.contains(id)).filter_map(|id| access.role_in(&id).map(|r| (id, r))).collect()
}

fn person(ctx: &Ctx, reg: &Mutex<Registry>, id: &str) -> Who {
    Who::Person { id: id.to_string(), opens: ctx.team.access_of(id).map(|a| opens(ctx, reg, &a)).unwrap_or_default() }
}

/// Who a caller of `/mcp` is to the team's tools.
enum Is {
    Known(By),
    /// None of them, whatever the lists say: why, their name and id for the log, and the AI app.
    No(NoTools, String, String, String),
    /// To a customer key and a key-making key there are no such tools at all.
    Nothing,
}

fn is(who: &Caller, reg: &Mutex<Registry>, ctx: &Ctx) -> Is {
    let by = |who: Who, name: &str, app: &str| Is::Known(By { who, name: name.to_string(), app: app.to_string(), most: None });
    match who {
        Caller::Owner => Is::No(NoTools::Shared, "the agent token".into(), "agent".into(), String::new()),
        Caller::Token(g) if g.customer || g.makes_keys => Is::Nothing,
        Caller::Token(g) => match &g.person {
            Some((p, app)) if g.team_tools => by(person(ctx, reg, &p.id), &p.name, app),
            Some((p, app)) => Is::No(NoTools::NotOn, p.name.clone(), format!("person {}", p.id), app.clone()),
            None => Is::Known(By { who: Who::Key { id: g.id.clone(), production: g.production }, name: g.name.clone(), app: String::new(), most: Some(g.calls.unwrap_or(KEY_CALLS)) }),
        },
        Caller::Connection(g) => match &g.person {
            Some(p) if g.team_tools => by(person(ctx, reg, &p.id), &p.name, &g.name),
            Some(p) => Is::No(NoTools::NotOn, p.name.clone(), format!("person {}", p.id), g.name.clone()),
            None if g.team_tools => by(Who::Owner, OWNER, &g.name),
            None => Is::No(NoTools::NotOn, OWNER.into(), "owner".into(), g.name.clone()),
        },
        Caller::Host(g) => match g.team_tools.as_ref().and_then(|t| Some((t.who.as_ref()?, t))) {
            Some((is, t)) => {
                let who = match is {
                    HostWho::Owner => Who::Owner,
                    // without a word of the app's on what they open, they are in no group
                    HostWho::Person(id) => Who::Person { id: id.clone(), opens: g.access.as_ref().map(|a| opens(ctx, reg, a)).unwrap_or_default() },
                    HostWho::Key { id, production } => Who::Key { id: id.clone(), production: *production },
                };
                let most = t.calls.or(matches!(is, HostWho::Key { .. }).then_some(KEY_CALLS));
                Is::Known(By { who, name: g.name.clone(), app: t.app.clone(), most })
            }
            None => Is::No(NoTools::App, g.name.clone(), "nobody".into(), String::new()),
        },
    }
}

/// The owner, as the log and the page name them.
const OWNER: &str = "the owner";

/// Whether an AI app may read with the team's other tools now, and so only suggests changes to the definitions: what comes
/// back from another system may hold orders that nobody here gave.
pub(super) fn suggests_only(who: &Caller, ctx: &Ctx) -> bool {
    ctx.team_tools.is_some()
        && match who {
            Caller::Owner => false,
            Caller::Token(g) => g.team_tools || g.production.is_some(),
            Caller::Connection(g) => g.team_tools,
            Caller::Host(g) => g.team_tools.as_ref().is_some_and(|t| t.who.is_some()),
        }
}

// ---------------------------------------------------------------------------
// /mcp
// ---------------------------------------------------------------------------

/// The tool of this name that a message calls.
fn asks_for(m: &Json) -> Option<&'static str> {
    (m["method"] == "tools/call").then(|| [FIND, READ].into_iter().find(|t| m["params"]["name"] == *t)).flatten()
}

/// Whether a request calls another server, or may, or reads the log: it then runs outside every save and read of a bucket.
pub(super) fn calls_out(req: &Asked, ctx: &Ctx) -> bool {
    if ctx.team_tools.is_none() {
        return false;
    }
    // (the log is no part of what a save holds together, and hundreds of small files of a bucket: nobody's save waits)
    if req.method != Method::Post {
        return req.method == Method::Get && req.path == "/api/team-tools/log";
    }
    under(&req.path) || req.path == "/mcp" && serde_json::from_str::<Json>(&req.body).is_ok_and(|b| asks_for(&b) == Some(READ))
}

/// A message to `/mcp` that calls one of the two tools, answered; None: Lorefile's own tools answer it.
pub(super) fn called(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, who: &Caller, msg: &Json) -> Option<Resp> {
    let on = ctx.team_tools.as_ref()?;
    // one of this server's own calls, come back to it: an entry that leads here would go round for ever
    if header_value(req, FROM).is_some_and(|v| v == MINE.as_str()) {
        return Some(json_response_private(403, &json!({ "error": "This is Lorefile calling itself, which it doesn't answer." })));
    }
    if let Some(all) = msg.as_array() {
        return all.iter().any(|m| asks_for(m).is_some()).then(|| json_response(400, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": format!("invalid request: send {} and {} each in a message of its own", FIND, READ) } })));
    }
    let tool = asks_for(msg)?;
    let (is, asked) = (is(who, reg, ctx), &msg["params"]["arguments"]);
    if matches!(is, Is::Nothing) {
        return None;
    }
    // a notification gets no answer, so nothing is asked for it
    let Some(id) = msg.get("id").filter(|i| !i.is_null()) else { return Some(Response::from_string(String::new()).with_status_code(StatusCode(202))) };
    let (said, line) = with(on, reg, ctx, !calls_out(req, ctx), |t| match &is {
        Is::Known(by) if tool == READ => t.read(by, asked),
        Is::Known(by) => (t.find(by, asked), None),
        Is::No(why, name, id, app) => t.none_for(name, id, app, *why, tool),
        Is::Nothing => (result("There is no such tool.".into(), true), None),
    });
    if let Some(line) = line {
        crate::events::emit(&ctx.root, crate::events::team_tool_called(&line)); // event: no activity line in a space: the team tools' own log has it
    }
    Some(json_response(200, &json!({ "jsonrpc": "2.0", "id": id, "result": said })))
}

/// What the two tools add to Lorefile's own answer: to its list of tools, and to its instructions, for a caller who may use
/// one of the team's tools now. Everybody else's answer stays as it is.
pub(super) fn add_to(reg: &Mutex<Registry>, ctx: &Ctx, who: &Caller, reply: &mut Json) {
    let Some(on) = ctx.team_tools.as_ref() else { return };
    // what the house rules say of Lorefile itself has to be true here too, for whoever reads it
    for r in match &mut *reply { Json::Array(all) => all.iter_mut().collect::<Vec<_>>(), one => vec![one] } {
        for at in ["/result/instructions", "/result/content/0/text"] {
            if let Some(Json::String(s)) = r.pointer_mut(at) {
                crate::house_rules::with_team_tools(s);
            }
        }
    }
    let adds = |r: &Json| r.pointer("/result/tools").is_some_and(Json::is_array) || r.pointer("/result/instructions").is_some_and(Json::is_string);
    let mut all: Vec<&mut Json> = match reply {
        Json::Array(all) => all.iter_mut().filter(|r| adds(r)).collect(),
        one if adds(one) => vec![one],
        _ => return,
    };
    let Is::Known(by) = is(who, reg, ctx) else { return };
    if all.is_empty() || !with(on, reg, ctx, true, |t| t.offered(&by.who)) {
        return;
    }
    for r in all.iter_mut() {
        if let Some(tools) = r.pointer_mut("/result/tools").and_then(Json::as_array_mut) {
            tools.extend(two_tools());
        }
        if let Some(Json::String(s)) = r.pointer_mut("/result/instructions") {
            s.push_str(LINES);
        }
    }
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn under(path: &str) -> bool {
    path == "/api/team-tools" || path.starts_with("/api/team-tools/")
}

fn no(w: Why) -> Resp {
    let (status, why) = w;
    let mut j = json!({ "error": why });
    if status == ASKS {
        j["ask"] = json!("different_key");
    }
    json_response_private(status, &j)
}

/// Whether the page's request is the owner's: whoever holds the login, or the one an app says is.
fn owns(req: &Asked, ctx: &Ctx) -> bool {
    match &req.me {
        Me::Owner => ctx.token.is_some(),
        Me::Host(h) => h.team_tools.as_ref().is_some_and(|t| t.who == Some(HostWho::Owner)),
        _ => false,
    }
}

/// `GET` and `POST /api/team-tools…`; None: not this path, or the server has none of it.
pub(super) fn api(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, method: &Method, path: &str, body: &Json) -> Option<Resp> {
    let on = ctx.team_tools.as_ref().filter(|_| under(path))?;
    Some(with(on, reg, ctx, !calls_out(req, ctx), |t| {
        let owner = owns(req, ctx);
        if !matches!(method, Method::Get | Method::Post) {
            return json_response(405, &json!({ "error": "method not allowed" }));
        }
        if *method == Method::Get && !owner {
            return match mine(req, reg, ctx, t) {
                Some(Ok(j)) if path == "/api/team-tools" => json_response_private(200, &j),
                // (why is for the owner alone to read: it may be an app's own sentence)
                Some(Err(_)) => no((502, "The team's tools can't be read just now. Try again, or ask the owner.".into())),
                _ => json_response_private(403, &json!({ "error": ONLY_THE_OWNER })),
            };
        }
        if *method == Method::Post && !write_allowed(req) {
            return json_response_private(403, &json!({ "error": WRITE_REFUSED }));
        }
        if !owner {
            return json_response_private(403, &json!({ "error": ONLY_THE_OWNER }));
        }
        let by = owner_name(req, body);
        let rest: Vec<String> = path.strip_prefix("/api/team-tools").unwrap_or_default().split('/').skip(1).map(percent_decode).collect();
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        if *method == Method::Get {
            return match rest.as_slice() {
                [] => match all(reg, ctx, on, t) {
                    Ok(j) => json_response_private(200, &j),
                    Err(e) => no((502, e)),
                },
                // the keys about to end, for Needs you
                ["ending"] => json_response_private(200, &json!({ "keys": ending(ctx) })),
                ["log"] => match log(t, &req.params) {
                    Ok(j) => json_response_private(200, &j),
                    Err(e) => no((502, e)),
                },
                _ => json_response(404, &json!({ "error": "not found" })),
            };
        }
        let done = match rest.as_slice() {
            ["keys", more @ ..] => key(reg, ctx, t, &by, more, body),
            more => entry(reg, ctx, on, t, &by, more, body),
        };
        match done {
            Ok(mut j) => {
                // whoever's AI app listens looks at its tools again
                ctx.changes.other();
                if j.get("only").is_none() {
                    j["all"] = all(reg, ctx, on, t).unwrap_or(Json::Null);
                }
                j["ok"] = json!(true);
                json_response_private(200, &j)
            }
            Err(w) => no(w),
        }
    }))
}

const ONLY_THE_OWNER: &str = "Only the server's owner adds the team's other tools and says who may use what.";

fn yes(body: &Json, k: &str) -> bool {
    body[k] == true
}

/// What the owner does with the entries.
fn entry(reg: &Mutex<Registry>, ctx: &Ctx, on: &On, t: &Tools, by: &str, rest: &[&str], body: &Json) -> Result<Json, Why> {
    let text = |k: &str| str_field(body, k).to_string();
    let new = |name: &str| New {
        name: name.to_string(),
        address: text("address"),
        production: body["production"].as_bool(),
        how: text("how"),
        header: text("header"),
        key: text("key"),
        given: text("given"),
        client_id: text("client_id"),
        sign_in: text("sign_in"),
        sign_in_at: text("sign_in_at"),
        login_reads: yes(body, "login_reads"),
        different_key: yes(body, "different_key"),
    };
    let flag = |k: &str| body[k].as_bool().ok_or_else(|| (400, format!("send {{\"{}\": true}} or false", k)));
    match rest {
        [] => t.asking(|| t.add(by, &new(&text("name")))).map(|e| json!({ "added": e.name })),
        // what is asked before a client ID and secret go anywhere: where it signs in, as the server says it
        ["signs-in"] => t.asking(|| t.says_sign_in(&text("address"), &text("sign_in"))).map(|at| json!({ "only": true, "signs_in": at.map(|(at, stated)| json!({ "at": at, "stated": stated })) })),
        ["stop"] => t.stop_all(by, flag("stopped")?).map(|_| json!({})),
        ["entries", name, what] => match *what {
            "look" => t.asking(|| t.look_now(name)).map(|_| json!({})),
            "show" => {
                let names = Names::of(ctx, on).map_err(|e| (502, e))?;
                t.asking(|| t.show(name, &text("tool"))).map(|(e, shown)| {
                    // who gets it at once when it is switched on
                    let fits = e.tools.iter().find(|x| x.name == text("tool")).map(|x| crate::team_tools::access::follow(&e, &Tool { says: crate::team_tools::client::Says::Reads, address: !shown["address"].is_null(), ..x.clone() })).unwrap_or_default();
                    // one that changed since it was approved: as it was, beside as it is now
                    let was = e.tools.iter().find(|x| x.name == text("tool") && x.changed.is_some()).map(|x| json!({ "words": visible(&x.words), "args": visible(&serde_json::to_string_pretty(&x.args).unwrap_or_default()), "says": x.says.word() }));
                    json!({ "only": true, "tool": shown, "was": was, "gets": fits.iter().map(|m| names.of_line(&m.to)).collect::<Vec<_>>() })
                })
            }
            "on" => t.asking(|| t.switch_on(by, name, &text("tool"), &text("print"), yes(body, "checked"))).map(|_| json!({})),
            "off" => t.switch_off(by, name, &text("tool")).map(|_| json!({})),
            "key" => t.asking(|| t.replace_key(by, name, &new(name))).map(|_| json!({})),
            "signs-in" => t.asking(|| t.signs_in_now(name)).map(|(now, was)| json!({ "only": true, "now": now, "was": was })),
            "sign-in" => t.asking(|| t.agree_sign_in(by, name, &text("sign_in_at"))).map(|_| json!({})),
            "mark" => t.set_mark(by, name, flag("production")?, yes(body, "different_key")).map(|gone| json!({ "keys_taken_off": gone })),
            "stop" => t.stop(by, name, flag("stopped")?).map(|_| json!({})),
            "remove" => t.remove(by, name).map(|_| json!({})),
            "give" | "take" => {
                let (to, named, key) = to_of(reg, ctx, &Names::of(ctx, on).map_err(|e| (502, e))?, &body["to"])?;
                match *what {
                    "take" => t.take_away(by, name, &to, &named),
                    _ => t.give(by, name, to, &named, key, gives_of(&body["gives"])?),
                }
                .map(|_| json!({}))
            }
            _ => Err((404, "not found".into())),
        },
        _ => Err((404, "not found".into())),
    }
}

/// `"read"`, or the tools' names.
fn gives_of(v: &Json) -> Result<Gives, Why> {
    Gives::parse(v).map_err(|_| (400, "gives is \"read\", or a list of the tools' names".into()))
}

/// Whom a line may name: the people and keys Lorefile keeps itself, and those an app's own lists know.
struct Names {
    people: Vec<(Person, Access)>,
    keys: Vec<tokens::Row>,
    /// An app's own people and keys. None: it keeps the lists itself, and doesn't say who they are.
    app: Option<Vec<crate::TeamToolsWho>>,
}

impl Names {
    fn of(ctx: &Ctx, on: &On) -> Result<Names, String> {
        let app = match &on.set.lists {
            Some(lists) => lists.names(&on.ws)?,
            None => Some(Vec::new()),
        };
        Ok(Names { people: ctx.team.everyone(), keys: rows(ctx), app })
    }

    fn of_app(&self, to: &To) -> Option<&crate::TeamToolsWho> {
        self.app.iter().flatten().find(|w| &w.to == to)
    }

    /// Whoever a line is for, by name. None: somebody who isn't there any more.
    fn known(&self, to: &To) -> Option<String> {
        let untold = |what: &str, id: &str| self.app.is_none().then(|| format!("{} {}", what, visible(id)));
        match to {
            To::Owner => Some(OWNER.into()),
            To::Group(s, r) => Some(group_words(s, *r)),
            To::Person(id) => self.people.iter().find(|(p, _)| &p.id == id).map(|(p, _)| p.name.clone()).or_else(|| self.of_app(to).map(|w| w.name.clone())).or_else(|| untold("person", id)),
            To::Key(id) => self.keys.iter().find(|r| &r.id == id).map(|r| r.name.clone()).or_else(|| self.of_app(to).map(|w| w.name.clone())).or_else(|| untold("key", id)),
        }
    }

    fn of_line(&self, to: &To) -> String {
        self.known(to).unwrap_or_else(|| if matches!(to, To::Key(_)) { A_KEY_GONE.into() } else { SOMEBODY_GONE.into() })
    }
}

/// Who a line is for, as the page sends it: `{"person": "Priya"}`, `{"owner": true}`, `{"space": "acme", "role": "editor"}`
/// or `{"key": "orders-app-qa"}`, each by name, or by the id a line already has (an app's own by the id alone). With their
/// name for the log, and for a key what it is for.
#[allow(clippy::type_complexity)] // who, their name, and a key's mark
fn to_of(reg: &Mutex<Registry>, ctx: &Ctx, names: &Names, v: &Json) -> Result<(To, String, Option<Option<bool>>), Why> {
    let text = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    if v["owner"] == true {
        return Ok((To::Owner, OWNER.into(), None));
    }
    // one who isn't there any more: their line can still be taken away
    let gone = text("gone").is_some();
    if let Some(p) = text("person") {
        if let Some(q) = names.people.iter().map(|(q, _)| q).find(|q| q.id == p).cloned().or_else(|| ctx.team.named(p)) {
            return Ok((To::Person(q.id), q.name, None));
        }
        let to = To::Person(p.to_string());
        return match names.known(&to) {
            Some(name) => Ok((to, name, None)),
            None if gone => Ok((to, SOMEBODY_GONE.into(), None)),
            None => Err((400, format!("nobody named {} is on the team. Add them in Settings › Team first.", p))),
        };
    }
    if let Some(k) = text("key") {
        if let Some(r) = names.keys.iter().find(|r| r.id == k || r.name == k) {
            return Ok((To::Key(r.id.clone()), r.name.clone(), Some(r.production)));
        }
        let to = To::Key(k.to_string());
        return match names.known(&to) {
            Some(name) => {
                let production = names.of_app(&to).and_then(|w| w.production);
                Ok((to, name, Some(production)))
            }
            None if gone => Ok((to, A_KEY_GONE.into(), None)),
            None => Err((400, format!("there is no app key named {}", k))),
        };
    }
    if let Some(s) = text("space") {
        let role = text("role").and_then(Role::parse).ok_or((400, "role is reader, suggester, editor or owner".to_string()))?;
        if !gone && !lock(reg).user_spaces().iter().any(|x| x.id == s) {
            return Err((400, format!("no space named '{}'", s)));
        }
        return Ok((To::Group(s.to_string(), role), group_words(s, role), None));
    }
    Err((400, "say who: {\"person\": \"Priya\"}, {\"space\": \"acme\", \"role\": \"editor\"}, {\"key\": \"orders-app\"} or {\"owner\": true}".into()))
}

const SOMEBODY_GONE: &str = "somebody who left";
const A_KEY_GONE: &str = "a key that was revoked";

fn rows(ctx: &Ctx) -> Vec<tokens::Row> {
    keys::all(&ctx.root)
}

/// What the owner does with app keys.
fn key(reg: &Mutex<Registry>, ctx: &Ctx, t: &Tools, by: &str, rest: &[&str], body: &Json) -> Result<Json, Why> {
    let holder = || -> Result<Option<Person>, Why> {
        match str_field(body, "holder").trim() {
            "" => Ok(None),
            n => ctx.team.named(n).map(Some).ok_or((400, format!("nobody named {} is on the team. Add them in Settings › Team first, or leave it to the owner.", n))),
        }
    };
    let ends = |k: &str| tokens::ends_in(if str_field(body, k).trim().is_empty() { "90d" } else { str_field(body, k) }).map_err(|e| (400, e));
    let what_for = || -> Result<tokens::AppKey, Why> {
        let production = body["production"].as_bool().ok_or((400, "Say whether this key is for production, or not. It stays so for good.".to_string()))?;
        let about = Some(str_field(body, "for").to_string()).filter(|a| !a.trim().is_empty());
        Ok(tokens::AppKey { about, production, holder: holder()?, ends: ends("ends")? })
    };
    let save: keys::Save = &|f| save_lists(reg, ctx, f);
    match rest {
        [] => {
            let (name, app_key) = (str_field(body, "name").trim().to_string(), what_for()?);
            let level = match str_field(body, "level") {
                "" | "read" => tokens::Level::Read,
                "propose" => tokens::Level::Propose,
                other => return Err((400, format!("an app key may read the definitions, or suggest changes to them (propose), not `{}`", other))),
            };
            let spaces: Vec<String> = body["spaces"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect();
            if spaces.is_empty() && !yes(body, "every_space") {
                return Err((400, "Pick the spaces whose definitions it reads, or every space.".into()));
            }
            // what it may use is read before anything is made
            let uses: Vec<(String, Gives)> = body["use"].as_object().into_iter().flatten().map(|(mcp, g)| gives_of(g).map(|g| (mcp.clone(), g))).collect::<Result<_, _>>()?;
            let token = keys::make(t, &ctx.root, save, by, &keys::NewKey { name: &name, level, private: false, acts_as: None, tools: None, spaces: &spaces, is: &app_key, uses: &uses })?;
            Ok(json!({ "made": { "name": name, "token": token } }))
        }
        [name, "mark"] => {
            keys::say(t, &ctx.root, save, by, name, &what_for()?).map(|_| json!({}))
        }
        [name, "replace"] => {
            let now = yes(body, "now");
            let until = if str_field(body, "ends").trim().is_empty() { None } else { Some(ends("ends")?) };
            let older = keys::before(&ctx.root, name).is_some();
            let token = keys::replace(t, &ctx.root, save, by, name, now, until)?;
            Ok(json!({ "made": { "name": name, "token": token, "replaced": true, "old_stops": if now { "now" } else { "in 7 days" }, "older_stopped": older } }))
        }
        [name, "set"] => {
            let calls = match body.get("calls") {
                None => None,
                Some(Json::Null) => Some(None),
                Some(n) => Some(Some(n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or((400, "calls is how many a minute, like 60".to_string()))?)),
            };
            let who = body.get("holder").map(|_| holder()).transpose()?;
            let words: Vec<String> = [calls.map(|c| format!("{} calls a minute", c.unwrap_or(KEY_CALLS))), who.as_ref().map(|w| format!("held by {}", w.as_ref().map(|p| p.name.as_str()).unwrap_or(OWNER)))].into_iter().flatten().collect();
            if words.is_empty() {
                return Err((400, "send calls, or holder".into()));
            }
            t.done(by, &format!("changed the key {}: {}", name, words.join(", ")), || save(&mut || tokens::set_key(&ctx.root, name, calls, who.clone()))).map(|_| json!({}))
        }
        _ => Err((404, "not found".into())),
    }
}

/// What each may reach, for a person's and a key's sheet: the tools they may use now, and where that is from.
fn reaches(entries: &[Entry], who: &Who) -> Json {
    let all: Vec<Json> = entries
        .iter()
        .filter_map(|e| {
            let tools = readable(e, who);
            // given some, though none of them is on now
            if tools.is_empty() && given(e, who).map_or(true, |g| g.is_empty()) {
                return None;
            }
            let own = e.may.iter().any(|m| match (&m.to, who) {
                (To::Person(p), Who::Person { id, .. }) => p == id,
                (To::Key(k), Who::Key { id, .. }) => k == id,
                (To::Owner, Who::Owner) => true,
                _ => false,
            });
            Some(json!({ "mcp": e.name, "production": e.production, "tools": tools.iter().map(|t| visible(&t.name)).collect::<Vec<_>>(), "through": if own { "own" } else { "group" } }))
        })
        .collect();
    json!(all)
}

/// What somebody who isn't the owner sees: what they may use themselves, and nothing else there is.
fn mine(req: &Asked, reg: &Mutex<Registry>, ctx: &Ctx, t: &Tools) -> Option<Result<Json, String>> {
    let who = match &req.me {
        Me::Person(p) => person(ctx, reg, &p.id),
        Me::Host(h) => match h.team_tools.as_ref().and_then(|t| t.who.as_ref())? {
            HostWho::Person(id) => Who::Person { id: id.clone(), opens: h.access.as_ref().map(|a| opens(ctx, reg, a)).unwrap_or_default() },
            _ => return None,
        },
        _ => return None,
    };
    Some(t.usable(&who).map(|all| json!({ "on": true, "owner": false, "mine": reaches(&all, &who) })))
}

/// Everything the owner's Tools page shows. No key, and no end of one: only whether there is one, and from when.
fn all(reg: &Mutex<Registry>, ctx: &Ctx, on: &On, t: &Tools) -> Result<Json, String> {
    let (stopped, entries, names) = (t.lists.stopped(t.ws)?, t.all()?, Names::of(ctx, on)?);
    let spaces: Vec<String> = lock(reg).user_spaces().iter().map(|s| s.id.clone()).collect();
    let line = |m: &May| {
        let mut v = m.json();
        v["name"] = json!(names.of_line(&m.to));
        v["gone"] = json!(match &m.to {
            To::Group(s, _) => !spaces.contains(s),
            to => names.known(to).is_none(),
        });
        // a key of an app's own has no page here
        if matches!(&m.to, To::Key(id) if !names.keys.iter().any(|k| &k.id == id)) {
            v["elsewhere"] = json!(true);
        }
        v
    };
    let when = |at: i64| if at > 0 { json!(at) } else { Json::Null };
    let tool = |e: &Entry, x: &Tool| {
        json!({
            "name": x.name, "shown": visible(&x.name), "words": crate::team_tools::short(&visible(&x.words)), "says": x.says.word(), "on": x.on, "by": x.by, "at": when(x.at), "owner_checked": x.owner_checked,
            "reads": x.reads(),
            // it takes an address, so Read doesn't give it
            "address": x.address,
            "changed": x.changed.as_ref().map(|c| json!({ "at": c.at, "gone": c.gone, "says": c.says.word() })),
            // who gets it, by name: each line that ticks it
            "to": e.may.iter().filter(|m| m.gives.names(x)).map(|m| names.of_line(&m.to)).collect::<Vec<_>>(),
        })
    };
    let listed: Vec<Json> = entries
        .iter()
        .map(|e| {
            let g = &e.read;
            json!({
                "name": e.name, "production": e.production, "mark": e.mark(), "stopped": e.stopped, "broken": e.broken,
                "address": g.address, "how": g.how.word(), "header": g.header, "client_id": g.client_id, "sign_in": if g.sign_in.at.is_empty() { Json::Null } else { json!(g.sign_in.at) },
                "sign_in_moved": e.read.sign_in_moved(),
                "key": match &g.key { Kept::Nowhere => Json::Null, Kept::Sealed(_) => json!({ "typed": true, "at": when(g.key_at), "by": g.key_by }), Kept::Given(n) => json!({ "given": format!("{}{}", crate::team_tools::keeper::GIVEN, n), "at": when(g.key_at), "by": g.key_by }) },
                // (an app's own lock may be far away: it isn't asked for every one of them each time the page opens)
                "no_key": if on.set.lock.is_some() || e.broken.is_some() { None } else { t.no_key(&e.name, g) },
                "looked_at": when(g.looked_at), "more": g.more, "trouble": g.trouble.as_ref().map(|(w, at)| json!({ "what": w, "at": at })),
                "login_reads": e.login_reads.as_ref().map(|(by, at)| json!({ "by": by, "at": at })),
                "tools": e.tools.iter().filter(|x| x.door == Door::Read).map(|x| tool(e, x)).collect::<Vec<_>>(),
                "may": e.may.iter().map(line).collect::<Vec<_>>(),
            })
        })
        .collect();
    let lock_is = if on.set.lock.is_some() {
        json!({ "from": "app" })
    } else {
        match on.lock.ready() {
            Ok(None) if entries.iter().any(|e| matches!(e.read.key, Kept::Sealed(_))) => json!({ "from": null, "why": crate::team_tools::keeper::LOST }),
            Ok(from) => json!({ "from": from.map(|f| if f == LockFrom::Outside { "outside" } else { "beside" }) }),
            Err(why) => json!({ "from": null, "why": why }),
        }
    };
    let theirs = |which: fn(&To) -> bool| -> Vec<Json> {
        names.app.iter().flatten().filter(|w| which(&w.to)).map(|w| json!({ "id": match &w.to { To::Person(id) | To::Key(id) => id.as_str(), _ => "" }, "name": visible(&w.name), "production": w.production })).collect()
    };
    Ok(json!({
        "on": true, "owner": true, "stopped": stopped, "most": MOST, "entries": listed, "lock": lock_is, "spaces": spaces,
        "allowed": on.doors.allowed.iter().map(|a| a.to_string()).collect::<Vec<_>>(), "log_days": LOG_DAYS, "calls": KEY_CALLS,
        "app": on.set.lists.is_some(), "typed_only": on.doors.typed_only,
        // an app's own people and keys: whom a line may be for
        "app_people": theirs(|to| matches!(to, To::Person(_))), "app_keys": theirs(|to| matches!(to, To::Key(_))),
        "owner_reaches": reaches(&entries, &Who::Owner),
        "people": names.people.iter().map(|(p, a)| json!({ "id": p.id, "name": p.name, "reaches": reaches(&entries, &Who::Person { id: p.id.clone(), opens: opens(ctx, reg, a) }) })).collect::<Vec<_>>(),
        "keys": names.keys.iter().map(|k| {
            let mut v = json!(k);
            v["id"] = json!(k.id);
            v["ends_in_days"] = json!(keys::left(k));
            v["reaches"] = reaches(&entries, &Who::Key { id: k.id.clone(), production: k.production });
            v
        }).collect::<Vec<_>>(),
    }))
}

/// `/api/team-tools/log`: `below` (a time in milliseconds), and `who` for one caller's alone (`key <id>`), with how often they
/// called and were refused. `looked`: of so many of the newest lines only, and there may be more further back.
fn log(t: &Tools, params: &HashMap<String, String>) -> Result<Json, String> {
    let below = params.get("below").and_then(|b| b.parse::<i64>().ok());
    let Some(who) = params.get("who").filter(|w| !w.is_empty()) else {
        let lines = t.lines(below, LOG_PAGE)?;
        return Ok(json!({ "more": lines.len() == LOG_PAGE, "lines": lines }));
    };
    let newest = t.lines(below, LOOKED_THROUGH)?;
    let looked = (newest.len() >= LOOKED_THROUGH).then_some(newest.len());
    let mut theirs: Vec<Json> = newest.into_iter().filter(|l| l["id"] == who.as_str()).collect();
    let refused = theirs.iter().filter(|l| l["ended"] == "refused").count();
    let called = theirs.len() - refused;
    theirs.truncate(LOG_PAGE);
    Ok(json!({ "lines": theirs, "more": false, "called": called, "refused": refused, "looked": looked }))
}

/// What is over in the log goes, and what the command line wrote beside a bucket goes in there: as the server starts and
/// every hour, on a thread that ends with the server, or soon after a host closes the space. An app's own log is the app's.
pub(super) fn log_timer(ctx: &Arc<Ctx>, reg: &Arc<Mutex<Registry>>) {
    if ctx.team_tools.as_ref().is_none_or(|on| on.set.log.is_some()) {
        return;
    }
    let (ctx, reg) = (Arc::downgrade(ctx), Arc::downgrade(reg));
    let _ = std::thread::Builder::new().name("lorefile-tools-log".into()).spawn(move || loop {
        let more = {
            let (Some(ctx), Some(reg)) = (ctx.upgrade(), reg.upgrade()) else { return };
            let bucket = ctx.home.as_ref().map(|home| InBucket { ctx: &ctx, reg: &reg, home, inside: false });
            Files::new(&ctx.root, bucket.as_ref().map(|b| b as &dyn Shared)).sweep()
        };
        for _ in 0..if more { 1 } else { 60 } {
            std::thread::sleep(Duration::from_secs(if more { 1 } else { 60 }));
            if ctx.strong_count() == 0 {
                return;
            }
        }
    });
}

// ---------------------------------------------------------------------------
// What the rest of the server asks
// ---------------------------------------------------------------------------

/// Whether the page this server serves has what is for the team's other tools.
pub(super) fn shown(ctx: &Ctx) -> bool {
    ctx.team_tools.is_some()
}

/// The page learns that there is a Tools page, for the owner; an app's people when the app says who they are.
pub(super) fn tell_page(req: &Asked, ctx: &Ctx, j: &mut Json) {
    if ctx.team_tools.is_some() && (owns(req, ctx) || matches!(req.me, Me::Person(_)) || matches!(&req.me, Me::Host(h) if h.team_tools.as_ref().is_some_and(|t| t.who.is_some()))) {
        j["team_tools"] = json!(if owns(req, ctx) { "owner" } else { "person" });
    }
}

/// The entries in the folder, for the rules on who may be given a role, which hold as long as the file is there: a server
/// that runs without `--team-tools` for a day must not open anything for the day it has it again. Or in an app's own lists:
/// they name the people, keys and spaces Lorefile keeps itself too.
fn kept(ctx: &Ctx) -> Result<Vec<Entry>, String> {
    let all = match ctx.team_tools.as_ref().and_then(|on| Some((on.set.lists.as_ref()?, on.ws.as_str()))) {
        // (an app's own sentence is for the owner alone, and this is said to whoever gives a role or makes a space)
        Some((lists, ws)) => lists.all(ws).map_err(|_| "the list gave no answer")?,
        None => Files::new(&ctx.root, None).all("")?,
    };
    let all: Vec<Entry> = all.iter().map(Entry::of).collect();
    // one that can't be read may have been given to anybody: it counts as the whole file does
    match all.iter().find(|e| e.broken.is_some()) {
        Some(e) => Err(format!("the record of {} isn't what this Lorefile writes", e.name)),
        None => Ok(all),
    }
}

/// Why something that gives or takes a role isn't done while nobody can say who may use the team's other tools.
fn unread(why: &str) -> String {
    format!("Who may use the team's other tools can't be read just now ({})", why)
}

/// Why an Owner of `space` can't give, change or take a person's role there: a line of an entry gives the team's other
/// tools to everybody at a role in it, and only the server's owner gives those (Part 4). `new`: the role they would have.
pub(super) fn not_by_a_space_owner(reg: &Mutex<Registry>, ctx: &Ctx, name: &str, space: &str, new: Option<Role>) -> Option<String> {
    let p = ctx.team.named(name)?;
    let access = ctx.team.access_of(&p.id)?;
    let entries = match kept(ctx) {
        Ok(e) => e,
        Err(why) => return Some(format!("{}, so nobody's role can be changed here. Ask the workspace's owner.", unread(&why))),
    };
    let after: Vec<(String, Role)> = {
        let mut o: Vec<(String, Role)> = opens(ctx, reg, &access).into_iter().filter(|(s, _)| s != space).collect();
        o.extend(new.map(|n| (space.to_string(), n)));
        o
    };
    let (before, after) = (Who::Person { id: p.id.clone(), opens: opens(ctx, reg, &access) }, Who::Person { id: p.id.clone(), opens: after });
    entries.iter().any(|e| crosses(e, &before, &after) || gains(e, &before, &after)).then(|| format!("A role in {} also decides who may use some of the team's other tools, so only the workspace's owner can give {} this one.", space, p.name))
}

/// A merge of spaces gives its people their role in the other space, and with it what a line for everybody at that role
/// gives. Only the workspace's owner publishes one (it archives a space), so the card they say yes to names both.
pub(super) fn told_of_a_merge(reg: &Mutex<Registry>, ctx: &Ctx, card: &mut Json) {
    let Some(merges) = card["merges"].as_array_mut() else { return };
    let entries = match kept(ctx) {
        Ok(all) => all,
        Err(why) => {
            merges.iter_mut().filter(|m| m["add_people"] != json!(false)).for_each(|m| m["tools"] = json!(merge_unread(&why)));
            return;
        }
    };
    for m in merges.iter_mut().filter(|m| m["add_people"] != json!(false)) {
        let (from, into) = (m["from"].as_str().unwrap_or_default().to_string(), m["into"].as_str().unwrap_or_default().to_string());
        let mut out = Vec::new();
        for p in m["people"].as_array().into_iter().flatten().filter_map(|n| ctx.team.named(n.as_str()?)) {
            let Some(access) = ctx.team.access_of(&p.id) else { continue };
            let before = opens(ctx, reg, &access);
            let after = before.iter().filter(|(s, _)| *s != from && *s != into).cloned().chain(access.role_in(&from).map(|r| (into.clone(), r))).collect();
            let (before, after) = (Who::Person { id: p.id.clone(), opens: before }, Who::Person { id: p.id.clone(), opens: after });
            let more: Vec<&str> = entries.iter().filter(|e| gains(e, &before, &after)).map(|e| e.name.as_str()).collect();
            if !more.is_empty() {
                out.push(format!("With that role {} could also use {}.", p.name, and(&more)));
            }
        }
        if !out.is_empty() {
            m["tools"] = json!(out.join(" "));
        }
    }
}

fn merge_unread(why: &str) -> String {
    format!("{}, so nobody can say who would get more with this merge. It can't be published until then: look at Tools.", unread(why))
}

/// Why a branch that merges spaces isn't published: its card couldn't say who would get more of the team's other tools.
pub(super) fn merge_waits(ctx: &Ctx) -> Option<String> {
    kept(ctx).err().map(|why| merge_unread(&why))
}

/// The entries with a line for everybody at some role in the space `id`: a new space of that name would open them. Err:
/// nobody can say, and then no space takes the name.
pub(super) fn listing(ctx: &Ctx, id: &str) -> Result<Vec<String>, String> {
    Ok(kept(ctx).map_err(|why| unread(&why))?.into_iter().filter(|e| e.may.iter().any(|m| matches!(&m.to, To::Group(s, _) if s == id))).map(|e| e.name).collect())
}

/// Take lines away that are over: of a key that was revoked, a person who left, a space whose name another takes. Err: some
/// may still be there.
fn forget(reg: &Mutex<Registry>, ctx: &Ctx, by: &str, why: &str, gone: impl Fn(&To) -> bool) -> Result<usize, String> {
    if kept(ctx).map_err(|why| unread(&why))?.iter().all(|e| e.may.iter().all(|m| !gone(&m.to))) {
        return Ok(0);
    }
    // (a server without `--team-tools` keeps the file in order too)
    let at_rest;
    let on = match &ctx.team_tools {
        Some(on) => on,
        None => match On::new(TeamTools::new(), &ctx.root, true, ctx.home.is_some(), Vec::new(), None, None) {
            Ok(o) => {
                at_rest = o;
                &at_rest
            }
            Err(why) => return Err(why),
        },
    };
    with(on, reg, ctx, true, |t| t.clear(by, &gone, why)).map_err(|(_, why)| why)
}

pub(super) fn space_gone(reg: &Mutex<Registry>, ctx: &Ctx, by: &str, id: &str) -> Result<usize, String> {
    forget(reg, ctx, by, &space_words(id), |to| matches!(to, To::Group(s, _) if s == id))
}

// Somebody is taken away all the same when this can't be read or written: their lines give nobody anything any more (no
// other person or key ever gets the id), and the owner sees them under Tools.
pub(super) fn person_gone(reg: &Mutex<Registry>, ctx: &Ctx, by: &str, p: &Person) {
    let _ = forget(reg, ctx, by, &p.name, |to| matches!(to, To::Person(id) if *id == p.id));
}

pub(super) fn key_gone(reg: &Mutex<Registry>, ctx: &Ctx, by: &str, name: &str, id: &str) {
    if !id.is_empty() {
        let _ = forget(reg, ctx, by, name, |to| matches!(to, To::Key(k) if k == id));
    }
}

/// Whether the key `name` is one the Tools page lists, and the request the owner's: whoever may make and replace it there
/// may revoke it, also where an app says who the owner is. Nobody's own AI app, no customer key and no key-making key is.
pub(super) fn ends_key(req: &Asked, ctx: &Ctx, name: &str) -> bool {
    ctx.team_tools.is_some() && owns(req, ctx) && rows(ctx).iter().any(|r| r.name == name)
}

/// What the team's tools know a named token by, before it is revoked.
pub(super) fn key_id(ctx: &Ctx, name: &str) -> String {
    rows(ctx).into_iter().find(|r| r.name == name).map(|r| r.id).unwrap_or_default()
}

/// The start-up lines.
pub(super) fn start_lines(ctx: &Ctx) -> Vec<String> {
    let Some(on) = ctx.team_tools.as_ref() else { return Vec::new() };
    let mut out = Vec::new();
    out.push(match Files::new(&ctx.root, None).all("") {
        Ok(all) if all.is_empty() => "on (--team-tools): no MCP yet. The owner adds one on the page, under Tools".to_string(),
        Ok(all) => format!("on (--team-tools), reading only: {}. This server holds their keys, and calls them for whoever the owner lets", plural_word(all.len(), "MCP")),
        Err(e) => format!("on (--team-tools), and nobody may use one: {}", e),
    });
    match on.lock.ready() {
        Ok(Some(LockFrom::Outside)) => out.push("typed keys are locked with the key this server was given (LOREFILE_LOCK_KEY)".into()),
        Ok(Some(LockFrom::Beside)) => out.push("typed keys are locked with .lorefile/lock.key, which is beside them: for a shared server, give it LOREFILE_LOCK_KEY_FILE instead".into()),
        Ok(None) => {}
        Err(e) => out.push(e),
    }
    if !on.doors.allowed.is_empty() {
        out.push(format!("an MCP may also be at {} (--team-tools-allow)", on.doors.allowed.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(", ")));
    }
    out
}

/// Keys that end within this many days are in Needs you.
const SOON: i64 = 14;

/// The app keys that are about to end, or have, for the owner's Needs you.
fn ending(ctx: &Ctx) -> Vec<Json> {
    rows(ctx)
        .into_iter()
        .filter_map(|r| {
            let left = keys::left(&r).filter(|d| *d < SOON && r.production.is_some())?;
            Some(json!({ "name": r.name, "for": r.about, "holder": r.holder, "ends": r.ends, "ended": r.ended, "days": left }))
        })
        .collect()
}
