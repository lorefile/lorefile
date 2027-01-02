//! The team's other tools in an app that embeds Lorefile (`ServeOptions::team_tools`, specs/2027-01-01-team-tools-open-source.md,
//! Part 9): a stand-in app with two workspaces that keeps the lists, the lock, the log and the limits itself, and says for
//! each caller who they are. Each place is asked for the workspace a request is about, and nothing is kept beside it.
#![cfg(all(feature = "serve", feature = "team-tools"))]

#[path = "support/mcp.rs"]
mod mcp;

use lorefile::{Access, Ask, Error, Host, HostCaller, Role, ServeOptions, Server, TeamTools, TeamToolsCaller, TeamToolsGives, TeamToolsLimits, TeamToolsLists, TeamToolsLock, TeamToolsLog, TeamToolsRecord, TeamToolsWho, TokenLevel, Verified};
use mcp::{Mcp, Rules};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

const LOGIN: &str = "host-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "host-test-agent-token-0123456789abcdefghijklmn";
const WORD: &str = "made-up-database-word";

/// The app's own database, key service and counters.
#[derive(Default)]
struct Kept {
    n: u64,
    lists: BTreeMap<(String, String), TeamToolsRecord>,
    stopped: BTreeSet<String>,
    /// What was locked: the workspace, the tie, the key. The text it gives is only the number of it.
    locked: Vec<(String, String, String)>,
    log: Vec<(String, i64, String)>,
    counted: BTreeMap<(String, String, i64), u32>,
    /// Its own people and keys, once it says who they are.
    names: Option<Vec<TeamToolsWho>>,
    /// The spaces of each workspace, once it says them.
    spaces: Option<Vec<String>>,
    /// Why its database doesn't answer, in its own words.
    down: Option<String>,
}

#[derive(Clone, Default)]
struct App(Arc<Mutex<Kept>>);

impl App {
    fn db(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap()
    }

    fn up(&self) -> Result<(), String> {
        self.db().down.clone().map_or(Ok(()), Err)
    }
}

impl TeamToolsLists for App {
    fn all(&self, ws: &str) -> Result<Vec<TeamToolsRecord>, String> {
        self.up()?;
        Ok(self.db().lists.iter().filter(|((w, _), _)| w == ws).map(|(_, r)| r.clone()).collect())
    }
    fn one(&self, ws: &str, name: &str) -> Result<Option<TeamToolsRecord>, String> {
        self.up()?;
        Ok(self.db().lists.get(&(ws.into(), name.into())).cloned())
    }
    fn save(&self, ws: &str, name: &str, text: Option<&str>, version: Option<&str>) -> Result<bool, String> {
        let mut db = self.db();
        let at = (ws.to_string(), name.to_string());
        if db.lists.get(&at).map(|r| r.version.as_str()) != version {
            return Ok(false);
        }
        db.n += 1;
        let n = db.n.to_string();
        match text {
            Some(t) => db.lists.insert(at, TeamToolsRecord::new(name, t, &n)),
            None => db.lists.remove(&at),
        };
        Ok(true)
    }
    fn stopped(&self, ws: &str) -> Result<bool, String> {
        Ok(self.db().stopped.contains(ws))
    }
    fn stop(&self, ws: &str, stopped: bool) -> Result<(), String> {
        let mut db = self.db();
        if stopped { db.stopped.insert(ws.into()) } else { db.stopped.remove(ws) };
        Ok(())
    }
    /// A number that never changes, as an app has one for each workspace.
    fn id(&self, ws: &str) -> Result<String, String> {
        Ok(format!("ws-{}", ws))
    }
    fn names(&self, _: &str) -> Result<Option<Vec<TeamToolsWho>>, String> {
        Ok(self.db().names.clone())
    }
    fn spaces(&self, _: &str) -> Result<Option<Vec<String>>, String> {
        Ok(self.db().spaces.clone())
    }
}

impl TeamToolsLock for App {
    fn lock(&self, ws: &str, tie: &str, key: &str) -> Result<String, String> {
        let mut db = self.db();
        db.locked.push((ws.into(), tie.into(), key.into()));
        Ok(format!("app-lock:{}", db.locked.len() - 1))
    }
    fn unlock(&self, ws: &str, tie: &str, locked: &str) -> Result<String, String> {
        let db = self.db();
        let l = locked.strip_prefix("app-lock:").and_then(|n| n.parse::<usize>().ok()).and_then(|n| db.locked.get(n));
        l.filter(|(w, t, _)| w == ws && t == tie).map(|(.., k)| k.clone()).ok_or_else(|| "it doesn't open here".to_string())
    }
}

impl TeamToolsLog for App {
    fn start(&self, ws: &str, at: i64, line: &str) -> Result<String, String> {
        let mut db = self.db();
        db.log.push((ws.into(), at, line.into()));
        Ok((db.log.len() - 1).to_string())
    }
    fn end(&self, ws: &str, id: &str, _: i64, line: &str) -> Result<(), String> {
        let mut db = self.db();
        let l = id.parse::<usize>().ok().and_then(|n| db.log.get_mut(n)).filter(|l| l.0 == ws).ok_or("no such line")?;
        l.2 = line.into();
        Ok(())
    }
    fn latest(&self, ws: &str, below: Option<i64>, most: usize) -> Result<Vec<String>, String> {
        Ok(self.db().log.iter().rev().filter(|(w, at, _)| w == ws && below.is_none_or(|b| *at < b)).take(most).map(|(.., l)| l.clone()).collect())
    }
}

impl TeamToolsLimits for App {
    fn count(&self, ws: &str, who: &str, minute: i64) -> Result<u32, String> {
        let mut db = self.db();
        let n = db.counted.entry((ws.into(), who.into(), minute)).or_default();
        *n += 1;
        Ok(*n)
    }
}

/// The app's sign-in: who the header names, and how much of the team's tools this connection may use.
fn sign_in(name: &str) -> Option<HostCaller> {
    let who = |level: TokenLevel| Some(HostCaller::new(Verified::new(name, "acme-sign-in").ok()?, level));
    let at = |role: Role| Access::only([("shop", role)]);
    match name {
        "Dana" => Some(who(TokenLevel::Direct)?.team_tools(TeamToolsCaller::owner())),
        "Priya" => Some(who(TokenLevel::Propose)?.access(at(Role::Editor)).team_tools(TeamToolsCaller::person("m-7").app("Claude"))),
        "Sam" => Some(who(TokenLevel::Propose)?.access(at(Role::Reader)).team_tools(TeamToolsCaller::person("m-8"))),
        "orders-app" => Some(who(TokenLevel::Read)?.team_tools(TeamToolsCaller::key("k-1", false).calls(3))),
        "orders-app-prod" => Some(who(TokenLevel::Read)?.team_tools(TeamToolsCaller::key("k-2", true))),
        // a workspace that didn't pay, and somebody the app says nothing of
        "Paused" => Some(who(TokenLevel::Direct)?.access(at(Role::Owner)).team_tools(TeamToolsCaller::none())),
        "Lee" => Some(who(TokenLevel::Direct)?.access(at(Role::Owner))),
        _ => None,
    }
}

struct Up {
    at: PathBuf,
    app: App,
    db: Mcp,
    host: Host,
    /// What the app gave its options, for what it does itself.
    tools: TeamTools,
}

impl Drop for Up {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.at);
    }
}

fn places(app: &App, tools: TeamTools) -> TeamTools {
    tools.lists(app.clone()).lock(app.clone()).log(app.clone()).limits(app.clone())
}

fn options(app: &App, tools: TeamTools) -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT).team_tools(places(app, tools)).identify(|req| sign_in(req.header("X-Acme-User")?))
}

impl Up {
    fn new(tag: &str) -> Up {
        let at = std::env::temp_dir().join(format!("lorefile-team-tools-host-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&at);
        for ws in ["acme", "globex"] {
            let d = at.join(ws).join("shop");
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
            fs::write(d.join("types.yaml"), "entities:\n  - entity: Invoice\n    description: What a client pays.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
        }
        let (app, db) = (App::default(), Mcp::here(Rules { key: Some(("authorization".into(), format!("Bearer {}", WORD))), ..Default::default() }));
        let host = Host::new(&options(&app, TeamTools::new().allow(&db.address())));
        let tools = places(&app, TeamTools::new());
        Up { at, app, db, host, tools }
    }

    fn ask(&self, ws: &str, who: &str, method: &str, path: &str, body: Option<Json>) -> (u16, Json) {
        let mut ask = Ask::new(method, path).header("X-Acme-User", who).header("X-Lorefile", "page");
        if let Some(b) = body {
            let b = b.to_string();
            ask = ask.header("Content-Type", "application/json").body(Some(b.len() as u64), std::io::Cursor::new(b.into_bytes()));
        }
        let reply = self.host.answer(ws, self.at.join(ws).join("shop"), None, ask).unwrap();
        let (status, mut text) = (reply.status, String::new());
        reply.into_reader().read_to_string(&mut text).unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Json::String(text)))
    }

    fn ok(&self, ws: &str, path: &str, body: Json) -> Json {
        let (st, j) = self.ask(ws, "Dana", "POST", &format!("/api/team-tools{}", path), Some(body));
        assert_eq!(st, 200, "{}: {}", path, j);
        j
    }

    fn adds(&self, ws: &str, production: bool) {
        self.ok(ws, "", json!({ "name": "acme-mongodb", "address": self.db.address(), "production": production, "how": "key", "key": WORD, "login_reads": true }));
        let print = self.ok(ws, "/entries/acme-mongodb/show", json!({ "tool": "find" }))["tool"]["print"].clone();
        self.ok(ws, "/entries/acme-mongodb/on", json!({ "tool": "find", "print": print }));
    }

    fn reads(&self, ws: &str, who: &str) -> (String, bool) {
        let (st, j) = self.ask(ws, who, "POST", "/mcp", Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read_with_tool", "arguments": { "mcp": "acme-mongodb", "tool": "find", "args": { "collection": "orders" } } } })));
        assert_eq!(st, 200, "{}", j);
        (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string(), j["result"]["isError"] == true)
    }

    fn offered(&self, ws: &str, who: &str) -> bool {
        let (_, j) = self.ask(ws, who, "POST", "/mcp", Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })));
        j["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "read_with_tool")
    }
}

/// Two workspaces in one host: what the owner adds and gives in one is nowhere in the other, and every place of the app's
/// was asked by the workspace's own name.
#[test]
fn an_apps_own_places_are_asked_for_each_workspace() {
    let u = Up::new("places");
    u.adds("acme", false);
    u.ok("acme", "/entries/acme-mongodb/give", json!({ "to": { "space": "shop", "role": "editor" }, "gives": "read" }));
    u.db.asked();
    let (text, failed) = u.reads("acme", "Priya");
    assert!(!failed && text.contains("212"), "{}", text);
    assert!(u.db.asked().iter().all(|r| r.headers["authorization"] == format!("Bearer {}", WORD)));
    assert!(u.offered("acme", "Priya") && !u.offered("globex", "Priya"));
    assert_eq!(u.reads("globex", "Priya"), ("You can't use acme-mongodb.".into(), true));
    assert_eq!(u.ask("globex", "Dana", "GET", "/api/team-tools", None).1["entries"], json!([]));
    assert!(u.db.asked().is_empty());
    {
        let db = u.app.db();
        assert!(db.lists.keys().all(|(w, _)| w == "acme") && db.lists.len() == 1);
        let text = &db.lists.values().next().unwrap().text;
        assert!(!text.contains(WORD) && text.contains("app-lock:"), "{}", text);
        // the lock is tied to the workspace's id, which the app says
        assert!(db.locked.iter().all(|(w, tie, _)| w == "acme" && *tie == format!("lorefile-team-tool:v1:ws-acme:acme-mongodb:{}", u.db.address())), "{:?}", db.locked.iter().map(|l| &l.1).collect::<Vec<_>>());
        // the log: what the owner did and the call in acme's, the refused one in globex's, and nobody's key
        let calls = |ws: &str| db.log.iter().filter(|(w, _, l)| w == ws && !l.contains("\"did\"")).map(|(.., l)| serde_json::from_str::<Json>(l).unwrap()).collect::<Vec<_>>();
        let (acme, globex) = (calls("acme"), calls("globex"));
        assert_eq!(acme.iter().map(|l| (l["who"].as_str().unwrap(), l["app"].as_str().unwrap(), l["ended"].as_str().unwrap())).collect::<Vec<_>>(), [("Priya", "Claude", "went through")], "{:?}", acme);
        assert!(globex.iter().all(|l| l["ended"] == "refused") && !globex.is_empty());
        assert!(!db.log.iter().any(|l| l.2.contains(WORD)));
        assert!(db.counted.keys().all(|(w, ..)| w == "acme" || w == "globex"));
    }
    // nothing of it is beside the workspace: no list, no lock, no log
    for ws in ["acme", "globex"] {
        let left: Vec<String> = fs::read_dir(u.at.join(ws).join("shop/.lorefile")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains("team-tools") || n.contains("lock.key")).collect()).unwrap_or_default();
        assert!(left.is_empty(), "{:?}", left);
    }
    // stopped in one, and not in the other
    u.adds("globex", false);
    u.ok("globex", "/entries/acme-mongodb/give", json!({ "to": { "space": "shop", "role": "reader" }, "gives": "read" }));
    u.ok("acme", "/stop", json!({ "stopped": true }));
    assert!(u.reads("acme", "Priya").0.contains("are stopped"));
    assert!(!u.reads("globex", "Priya").1);
    // a locked key put into another workspace's record opens nowhere
    {
        let mut db = u.app.db();
        let mut theirs: Json = serde_json::from_str(&db.lists[&("acme".to_string(), "acme-mongodb".to_string())].text).unwrap();
        theirs["may"] = json!([{ "space": "shop", "role": "reader", "gives": "read" }]);
        db.lists.insert(("globex".into(), "acme-mongodb".into()), TeamToolsRecord::new("acme-mongodb", &theirs.to_string(), "copied"));
    }
    u.db.asked();
    let (text, failed) = u.reads("globex", "Priya");
    assert!(failed && !text.contains(WORD), "{}", text);
    assert!(u.db.methods().is_empty());
}

/// Who a caller is, is the app's word on every request: a person by what they open, a key by its mark, and nothing for a
/// caller it says none of, or nothing about.
#[test]
fn the_app_says_who_calls() {
    let u = Up::new("who");
    u.adds("acme", false);
    u.ok("acme", "/entries/acme-mongodb/give", json!({ "to": { "space": "shop", "role": "editor" }, "gives": "read" }));
    assert!(!u.reads("acme", "Priya").1 && u.reads("acme", "Sam").1, "an Editor, and a Reader");
    for nobody in ["Paused", "Lee"] {
        assert_eq!(u.reads("acme", nobody), ("You can't use the team's other tools here.".into(), true), "{}", nobody);
        assert!(!u.offered("acme", nobody));
        // an Owner of the space they are, and the owner of the tools they aren't
        let (st, _) = u.ask("acme", nobody, "POST", "/api/team-tools/entries/acme-mongodb/give", Some(json!({ "to": { "space": "shop", "role": "reader" }, "gives": "read" })));
        assert_ne!(st, 200, "{}", nobody);
    }
    // the app's own keys: a line with the id the app gives, and the mark on each call
    u.tools.give("acme", "Dana", "acme-mongodb", &TeamToolsWho::key("k-1", "orders-app", false), &TeamToolsGives::Tools(vec!["find".into()])).unwrap();
    assert!(!u.reads("acme", "orders-app").1);
    assert_eq!(u.reads("acme", "orders-app-prod"), ("To this key, acme-mongodb isn't there.".into(), true));
    // a person sees their own, the owner all, and nobody else the page
    let (_, mine) = u.ask("acme", "Priya", "GET", "/api/team-tools", None);
    assert_eq!(mine["mine"][0]["tools"], json!(["find"]), "{}", mine);
    assert_eq!(u.ask("acme", "Dana", "GET", "/api/team-tools", None).1["entries"].as_array().unwrap().len(), 1);
    assert_ne!(u.ask("acme", "Lee", "GET", "/api/team-tools", None).0, 200);
}

/// What an app does with its own lists beside a request: it gives, takes and forgets a line, and asks what a role would open.
/// Each is refused as it is on the page, and is in the log.
#[test]
fn the_app_gives_takes_and_forgets() {
    let u = Up::new("gives");
    u.adds("acme", false);
    let (t, mcp) = (&u.tools, "acme-mongodb");
    let (priya, sam, app) = (TeamToolsWho::person("m-7", "Priya"), TeamToolsWho::person("m-8", "Sam"), TeamToolsWho::key("k-1", "orders-app", false));
    let refused = |r: Result<(), Error>| match r {
        Err(Error::Refused { message }) => message,
        r => panic!("{:?}", r),
    };
    assert!(u.reads("acme", "Priya").1);
    t.give("acme", "Dana", mcp, &priya, &TeamToolsGives::Read).unwrap();
    t.give("acme", "Dana", mcp, &app, &TeamToolsGives::Tools(vec!["find".into()])).unwrap();
    assert!(!u.reads("acme", "Priya").1 && !u.reads("acme", "orders-app").1 && u.reads("acme", "Sam").1 && u.reads("globex", "Priya").1);
    // given again, it is in the place of the first
    t.give("acme", "Dana", mcp, &priya, &TeamToolsGives::Tools(Vec::new())).unwrap();
    assert!(u.reads("acme", "Priya").1);
    t.give("acme", "Dana", mcp, &priya, &TeamToolsGives::Read).unwrap();
    // what the page refuses
    assert!(refused(t.give("acme", "Dana", mcp, &TeamToolsWho::key("k-2", "orders-app-prod", true), &TeamToolsGives::Read)).contains("is for production"));
    assert!(refused(t.give("acme", "Dana", mcp, &sam, &TeamToolsGives::Tools(vec!["drop".into()]))).contains("isn't switched on"));
    assert!(refused(t.give("acme", "Dana", "ghost", &sam, &TeamToolsGives::Read)).contains("never here"));
    assert!(refused(t.give("globex", "Dana", mcp, &sam, &TeamToolsGives::Read)).contains("never here"));
    // an id that is empty, or longer than any: a line with one would make the whole record unreadable
    for bad in ["".to_string(), " ".into(), "m".repeat(256)] {
        for who in [TeamToolsWho::person(&bad, "Sam"), TeamToolsWho::key(&bad, "orders-app", false), TeamToolsWho::space(&bad, Role::Reader)] {
            for r in [t.give("acme", "Dana", mcp, &who, &TeamToolsGives::Read), t.take("acme", "Dana", mcp, &who), t.forget("acme", "Dana", &who).map(|_| ())] {
                assert!(refused(r).contains("id is "), "{:?}", who);
            }
        }
        assert!(refused(t.forget_space("acme", "Dana", &bad).map(|_| ())).contains("id is "));
    }
    assert!(!u.reads("acme", "Priya").1, "and nobody lost anything");
    // and without an app's own lists and log there is the page
    assert!(refused(TeamTools::new().give("acme", "Dana", mcp, &sam, &TeamToolsGives::Read)).contains("TeamTools::lists"));

    // a key's own limit, which the app says with each call
    assert_eq!((0..3).map(|_| u.reads("acme", "orders-app")).filter(|(text, failed)| *failed && text == "This key may make 3 calls a minute. Wait a minute.").count(), 1);

    // on the page: by id while the app says no names, then by name, and somebody it doesn't name has left
    let lines = || u.ask("acme", "Dana", "GET", "/api/team-tools", None).1["entries"][0]["may"].as_array().unwrap().iter().map(|m| (m["name"].as_str().unwrap().to_string(), m["gone"] == true, m["elsewhere"] == true)).collect::<Vec<_>>();
    assert_eq!(lines(), [("person m-7".into(), false, false), ("key k-1".into(), false, true)]);
    u.app.db().names = Some(vec![priya.clone(), sam.clone()]);
    assert_eq!(lines(), [("Priya".into(), false, false), ("a key that was revoked".into(), true, true)]);
    u.app.db().names = Some(vec![priya.clone(), sam.clone(), app.clone(), TeamToolsWho::key("k-2", "orders-app-prod", true)]);
    let (_, all) = u.ask("acme", "Dana", "GET", "/api/team-tools", None);
    assert_eq!((&all["app_people"][1], &all["app_keys"][1]), (&json!({ "id": "m-8", "name": "Sam", "production": null }), &json!({ "id": "k-2", "name": "orders-app-prod", "production": true })), "{}", all);
    // the owner gives one of them tools there, by the id, and takes them away; not one the app doesn't know
    let on_page = |what: &str, to: Json| u.ask("acme", "Dana", "POST", &format!("/api/team-tools/entries/acme-mongodb/{}", what), Some(json!({ "to": to, "gives": "read" }))).0;
    assert_eq!((on_page("give", json!({ "person": "m-8" })), on_page("give", json!({ "person": "m-9" })), on_page("give", json!({ "key": "k-2" }))), (200, 400, 403));
    assert!(!u.reads("acme", "Sam").1);
    // by call no more than there: nobody the app doesn't name, and no key that it says is for something else
    assert!(refused(t.give("acme", "Dana", mcp, &TeamToolsWho::person("m-9", "Lee"), &TeamToolsGives::Read)).contains("doesn't name m-9"));
    assert!(refused(t.give("acme", "Dana", mcp, &TeamToolsWho::key("k-2", "orders-app-prod", false), &TeamToolsGives::Read)).contains("says something else"));
    assert_eq!(on_page("take", json!({ "person": "m-8" })), 200);
    assert!(u.reads("acme", "Sam").1);

    // what a role would open: a line for everybody at it, for whoever isn't there yet. Only for a space that is there, which
    // the app has to say
    let shop = TeamToolsWho::space("shop", Role::Editor);
    assert!(refused(t.give("acme", "Dana", mcp, &shop, &TeamToolsGives::Read)).contains("TeamToolsLists::spaces"));
    u.app.db().spaces = Some(vec!["shop".into(), "desk".into()]);
    assert_eq!(refused(t.give("acme", "Dana", mcp, &TeamToolsWho::space("shop-2", Role::Reader), &TeamToolsGives::Read)), "no space named 'shop-2'");
    t.give("acme", "Dana", mcp, &shop, &TeamToolsGives::Read).unwrap();
    let gains = |who: &str, before: &[(&str, Role)], after: &[(&str, Role)]| t.gains("acme", who, before, after).unwrap();
    assert_eq!(gains("m-9", &[("shop", Role::Reader)], &[("shop", Role::Editor)]), [mcp]);
    assert_eq!(gains("m-9", &[], &[("shop", Role::Owner)]), [mcp]);
    for (before, after) in [(vec![("shop", Role::Editor)], vec![("shop", Role::Owner)]), (vec![("shop", Role::Editor)], vec![("shop", Role::Reader)]), (vec![], vec![("shop", Role::Suggester)]), (vec![], vec![("other", Role::Owner)])] {
        assert!(gains("m-9", &before, &after).is_empty(), "{:?} {:?}", before, after);
    }
    // of two groups only what both have counts, so leaving one gives more; also while the MCP is stopped
    t.give("acme", "Dana", mcp, &TeamToolsWho::space("desk", Role::Reader), &TeamToolsGives::Tools(Vec::new())).unwrap();
    for stopped in [false, true] {
        u.ok("acme", "/entries/acme-mongodb/stop", json!({ "stopped": stopped }));
        assert_eq!(gains("m-9", &[("shop", Role::Editor), ("desk", Role::Reader)], &[("shop", Role::Editor)]), [mcp]);
    }
    u.ok("acme", "/entries/acme-mongodb/stop", json!({ "stopped": false }));

    // gone: a space, whatever the role; a person and a key
    t.take("acme", "Dana", mcp, &TeamToolsWho::space("desk", Role::Reader)).unwrap();
    assert_eq!((t.forget_space("acme", "Dana", "shop").unwrap(), t.forget_space("acme", "Dana", "shop").unwrap()), (1, 0));
    assert_eq!((t.forget("acme", "Dana", &priya).unwrap(), t.forget("acme", "Dana", &app).unwrap(), t.forget("acme", "Dana", &sam).unwrap()), (1, 1, 0));
    assert!(lines().is_empty() && u.reads("acme", "Priya").1);
    let did: Vec<String> = u.app.db().log.iter().filter_map(|(_, _, l)| serde_json::from_str::<Json>(l).unwrap()["did"].as_str().map(str::to_string)).collect();
    for what in ["gave Priya: Read on acme-mongodb", "gave orders-app: find on acme-mongodb", "gave everybody who opens shop as Editor or above: Read on acme-mongodb", "took everybody who opened the shop from before off acme-mongodb", "took Priya off acme-mongodb"] {
        assert!(did.iter().any(|d| d == what), "{}: {:?}", what, did);
    }

    // a record nobody can read: nobody can say who is on it
    u.app.db().lists.values_mut().next().unwrap().text = "{".into();
    for r in [t.forget("acme", "Dana", &priya).map(|_| ()), t.forget_space("acme", "Dana", "shop").map(|_| ()), t.gains("acme", "m-9", &[], &[("shop", Role::Owner)]).map(|_| ()), t.give("acme", "Dana", mcp, &priya, &TeamToolsGives::Read)] {
        assert!(refused(r).contains("record"));
    }
}

/// A workspace whose lists an app keeps makes a space on the page: one of an old name asks first there too.
#[test]
fn a_new_space_of_an_old_name_asks_with_an_apps_own_lists() {
    let u = Up::new("old-name");
    let root = u.at.join("acme");
    let s = Server::start(&root, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).team_tools(places(&u.app, TeamTools::new().workspace("acme").allow(&u.db.address())))).unwrap();
    let to = s.addr();
    let send = |head: String, body: String| {
        use std::io::Write;
        let mut c = std::net::TcpStream::connect(to).unwrap();
        write!(c, "{}\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}", head, to, body.len(), body).unwrap();
        let mut all = String::new();
        c.read_to_string(&mut all).unwrap();
        (all.split_whitespace().nth(1).unwrap().to_string(), all)
    };
    let (_, all) = send(format!("GET /?token={} HTTP/1.1", LOGIN), String::new());
    let cookie = all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).unwrap().split(';').next().unwrap().to_string();
    let say = |path: &str, body: Json| send(format!("POST {} HTTP/1.1\r\nCookie: {}\r\nX-Lorefile: page\r\nX-Lorefile-Me: Dana\r\nContent-Type: application/json", path, cookie), body.to_string());
    let (st, all) = say("/api/team-tools", json!({ "name": "acme-mongodb", "address": u.db.address(), "production": false, "how": "key", "key": WORD, "login_reads": true }));
    assert_eq!(st, "200", "{}", all);
    u.app.db().spaces = Some(vec!["shop".into(), "old".into()]);
    u.tools.give("acme", "Dana", "acme-mongodb", &TeamToolsWho::space("old", Role::Reader), &TeamToolsGives::Read).unwrap();
    // while the app's database doesn't answer no space is made, and its own words stay out of why
    u.app.db().down = Some("403 on projects/acme-prod".into());
    let (st, all) = say("/s/shop/api/spaces", json!({ "name": "old", "by": "Dana" }));
    assert!(st == "503" && all.contains("can't be read just now") && !all.contains("acme-prod"), "{}", all);
    u.app.db().down = None;
    let (st, all) = say("/s/shop/api/spaces", json!({ "name": "old", "by": "Dana" }));
    assert!(st == "409" && all.contains("\"ask\":\"listed\"") && all.contains("acme-mongodb"), "{}", all);
    let (st, all) = say("/s/shop/api/spaces", json!({ "name": "old", "by": "Dana", "listed": "clear" }));
    assert!(st == "200" && !u.app.db().lists.values().next().unwrap().text.contains("\"old\""), "{}", all);
    s.stop().unwrap();
}

/// Why the app's own database doesn't answer is for the workspace's owner to read, and for nobody else.
#[test]
fn an_apps_own_words_are_for_the_owner() {
    let u = Up::new("words");
    u.adds("acme", false);
    u.ok("acme", "/entries/acme-mongodb/give", json!({ "to": { "space": "shop", "role": "editor" }, "gives": "read" }));
    u.app.db().down = Some("403 on projects/acme-prod".into());
    let (st, j) = u.ask("acme", "Dana", "GET", "/api/team-tools", None);
    assert!(st == 502 && j.to_string().contains("acme-prod"), "{} {}", st, j);
    let (st, j) = u.ask("acme", "Priya", "GET", "/api/team-tools", None);
    assert!(st == 502 && j["error"] == "The team's tools can't be read just now. Try again, or ask the owner.", "{} {}", st, j);
    let (text, failed) = u.reads("acme", "Priya");
    assert!(failed && !text.contains("acme-prod"), "{}", text);
    u.app.db().down = None;
    assert!(!u.reads("acme", "Priya").1);
}

/// A workspace's owner in an app isn't who runs the server: the page offers them no key of its environment, and an entry that
/// names one all the same isn't added, whether it is set or not.
#[test]
fn an_apps_owner_names_no_key_of_the_servers() {
    let u = Up::new("given");
    assert_eq!(u.ask("acme", "Dana", "GET", "/api/team-tools", None).1["typed_only"], true);
    let (st, j) = u.ask("acme", "Dana", "POST", "/api/team-tools", Some(json!({ "name": "acme-mongodb", "address": u.db.address(), "production": false, "how": "key", "given": "ACME_QA", "login_reads": true })));
    assert!(st == 400 && j["error"] == "A key the server holds can't be used here. Type the key itself.", "{} {}", st, j);
    assert!(u.app.db().lists.is_empty() && u.db.asked().is_empty());
    u.adds("acme", false);
    let (st, j) = u.ask("acme", "Dana", "POST", "/api/team-tools/entries/acme-mongodb/key", Some(json!({ "given": "ACME_QA" })));
    assert!(st == 400 && j["error"].as_str().unwrap().starts_with("A key the server holds"), "{} {}", st, j);
}

/// The one an app says is the owner revokes an app key they made on the Tools page: it is refused from its next call, and
/// its line is gone with it. Nobody else in the app does, and a customer key isn't one of them.
#[test]
fn an_apps_owner_revokes_the_keys_they_made() {
    let u = Up::new("revokes");
    u.adds("acme", false);
    let root = u.at.join("acme").join("shop");
    let made = u.ok("acme", "/keys", json!({ "name": "orders-qa", "for": "The orders app, in QA", "production": false, "spaces": ["shop"], "use": { "acme-mongodb": "read" } }));
    assert!(made["made"]["token"].as_str().is_some_and(|t| t.starts_with("lft_")), "{}", made);
    let tokens = lorefile::Tokens::open(&root).unwrap();
    tokens.add("globex", &lorefile::TokenSpec::customer("shop")).unwrap();
    let names = || tokens.list().unwrap().into_iter().map(|t| t.name).collect::<Vec<_>>();
    let line = || u.app.db().lists.values().any(|r| serde_json::from_str::<Json>(&r.text).unwrap()["may"].as_array().unwrap().iter().any(|m| m["key"].is_string()));
    assert!(names().contains(&"orders-qa".to_string()) && line());
    for who in ["Priya", "Sam", "Lee", "Paused"] {
        let (st, j) = u.ask("acme", who, "POST", "/api/tokens/orders-qa/revoke", Some(json!({})));
        assert!(st >= 400 && names().contains(&"orders-qa".to_string()) && line(), "{}: {} {}", who, st, j);
    }
    for name in ["ghost", "globex"] {
        let (st, j) = u.ask("acme", "Dana", "POST", &format!("/api/tokens/{}/revoke", name), Some(json!({})));
        assert!(st == 400 && names().len() == 2, "{}: {}", name, j);
    }
    let (st, j) = u.ask("acme", "Dana", "POST", "/api/tokens/orders-qa/revoke", Some(json!({})));
    assert!(st == 200 && names() == ["globex"] && !line(), "{} {} {:?}", st, j, names());
}

/// A server of its own says which workspace its places are asked for; without a place of the app's it needs no name.
#[test]
fn a_server_says_whose_its_places_are() {
    let u = Up::new("server");
    let dir = u.at.join("acme/shop");
    match Server::start(&dir, &options(&u.app, TeamTools::new())) {
        Err(Error::Refused { message }) => assert!(message.contains("TeamTools::workspace"), "{}", message),
        r => panic!("{:?}", r.map(|_| ())),
    }
    for bad in ["http://169.254.169.254", "not an address"] {
        match Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).team_tools(TeamTools::new().allow(bad))) {
            Err(Error::Refused { message }) => assert!(!message.is_empty()),
            r => panic!("{}: {:?}", bad, r.map(|_| ())),
        }
    }
    let s = Server::start(&dir, &options(&u.app, TeamTools::new().workspace("acme").allow(&u.db.address()))).unwrap();
    s.stop().unwrap();
    let s = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).team_tools(TeamTools::new())).unwrap();
    s.stop().unwrap();
    // it prints which places are the app's, and nothing that is in them
    let said = format!("{:?}", TeamTools::new().lock(u.app.clone()).allow("http://qa-read:3000"));
    assert!(said.contains("http://qa-read:3000") && said.contains("your app's") && !said.contains(WORD), "{}", said);
}
