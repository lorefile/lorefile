//! The team's other tools (`lorefile serve --team-tools`, specs/2027-01-01-team-tools-open-source.md), from outside: real
//! servers of the program with two stand-in databases behind them (tests/support/mcp.rs), and the people, AI apps and app
//! keys in front. What each check says by itself, and every odd answer of another server, is in src/team_tools/.
#![cfg(all(unix, feature = "cli", feature = "team-tools"))]

#[path = "support/mcp.rs"]
mod mcp;
#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use mcp::{tool, Mcp, Rules};
use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::{Path, PathBuf};

const QA: &str = "qa-made-up-word";
const PROD: &str = "prod-made-up-word";

/// Somebody signed in on the page with their own link; the owner with the login token and a typed name.
struct Browser {
    cookie: String,
    owner: bool,
}

impl Browser {
    fn open(s: &Server, token: &str) -> Browser {
        let (st, all) = s.raw("GET", &format!("/?token={}", token), "", "");
        let cookie = all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).map(|c| c.split(';').next().unwrap().to_string());
        Browser { cookie: cookie.filter(|_| st == 303).unwrap_or_else(|| panic!("{}", all)), owner: token == TOKEN }
    }

    fn send(&self, s: &Server, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str()), ("X-Lorefile", "page")];
        if self.owner {
            h.push(("X-Lorefile-Me", "Alex"));
        }
        s.http(method, path, &h, body)
    }

    fn get(&self, s: &Server, path: &str) -> Json {
        let (st, j) = self.send(s, "GET", path, None);
        assert_eq!(st, 200, "{}: {}", path, j);
        j
    }

    fn post(&self, s: &Server, path: &str, body: Json) -> (u16, Json) {
        self.send(s, "POST", path, Some(&body))
    }

    fn ok(&self, s: &Server, path: &str, body: Json) -> Json {
        let (st, j) = self.post(s, path, body);
        assert_eq!(st, 200, "{}: {}", path, j);
        j
    }
}

fn no_bucket() -> Place {
    Place { address: String::new(), env: Vec::new() }
}

/// Acme: a folder with two spaces, its databases in QA and production, and the server with the owner signed in.
struct Acme {
    at: PathBuf,
    qa: Mcp,
    prod: Mcp,
    place: Place,
    s: Server,
    owner: Browser,
}

impl Drop for Acme {
    fn drop(&mut self) {
        self.s.kill();
        let _ = fs::remove_dir_all(&self.at);
    }
}

fn database(word: &str) -> Mcp {
    let mut tools = Rules::default().tools;
    tools.insert(2, tool("aggregate", "Run an aggregation", Some(true)));
    Mcp::here(Rules { key: Some(("authorization".into(), format!("Bearer {}", word))), tools, ..Default::default() })
}

impl Acme {
    fn up(tag: &str) -> Acme {
        Acme::with(tag, |_, _| Vec::new())
    }

    /// `env`: what the server is started with, which may name the two databases.
    fn with(tag: &str, env: impl Fn(&Mcp, &Mcp) -> Vec<(String, String)>) -> Acme {
        let at = scratch(&format!("team-tools-{}", tag));
        for space in ["acme", "globex"] {
            restaurant(&at.join("spaces").join(space));
        }
        let (qa, prod) = (database(QA), database(PROD));
        let place = Place { env: env(&qa, &prod), ..no_bucket() };
        let s = Acme::serve(&at.join("spaces"), &qa, &prod, &place);
        let owner = Browser::open(&s, TOKEN);
        Acme { at, qa, prod, place, s, owner }
    }

    fn serve(dir: &Path, qa: &Mcp, prod: &Mcp, place: &Place) -> Server {
        Server::try_start(dir, place, &["--public-url", "https://hr.restaurant.test", "--team-tools", "--team-tools-allow", &qa.address(), "--team-tools-allow", &prod.address()]).unwrap_or_else(|e| panic!("{}", e))
    }

    /// The server again, on the folder as it is now.
    fn again(&mut self) {
        self.s.kill();
        self.s = Acme::serve(&self.at.join("spaces"), &self.qa, &self.prod, &self.place);
        self.owner = Browser::open(&self.s, TOKEN);
    }

    fn dir(&self) -> PathBuf {
        self.at.join("spaces")
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        self.owner.ok(&self.s, &format!("/api/team-tools{}", path), body)
    }

    fn no(&self, path: &str, body: Json) -> (u16, String) {
        let (st, j) = self.owner.post(&self.s, &format!("/api/team-tools{}", path), body);
        assert_ne!(st, 200, "{}", j);
        (st, j["error"].as_str().unwrap_or_default().to_string())
    }

    /// Both databases added, with their reading tools on.
    fn adds_both(&self) {
        for (name, at, word, production) in [("acme-mongodb-qa", &self.qa, QA, false), ("acme-mongodb-prod", &self.prod, PROD, true)] {
            self.ok("", json!({ "name": name, "address": at.address(), "production": production, "how": "key", "key": word, "login_reads": true }));
            for t in ["find", "count", "aggregate"] {
                self.switches_on(name, t);
            }
        }
    }

    fn switches_on(&self, mcp: &str, tool: &str) {
        let print = self.ok(&format!("/entries/{}/show", mcp), json!({ "tool": tool }))["tool"]["print"].clone();
        self.ok(&format!("/entries/{}/on", mcp), json!({ "tool": tool, "print": print }));
    }

    fn gives(&self, mcp: &str, to: Json, gives: Json) {
        self.ok(&format!("/entries/{}/give", mcp), json!({ "to": to, "gives": gives }));
    }

    /// A teammate: their link opened, and an AI app of theirs, with the team's other tools switched on for it.
    fn joins(&self, name: &str, access: Json) -> (Browser, String) {
        let link = self.owner.ok(&self.s, "/api/team", json!({ "name": name, "access": access }))["added"]["token"].as_str().unwrap().to_string();
        let b = Browser::open(&self.s, &link);
        let made = b.ok(&self.s, "/api/tokens", json!({ "app": "Claude" }))["made"].clone();
        b.ok(&self.s, &format!("/api/tokens/{}/team_tools", enc(made["name"].as_str().unwrap())), json!({ "team_tools": "read" }));
        (b, made["token"].as_str().unwrap().to_string())
    }

    fn key(&self, name: &str, production: bool, gives: Json) -> String {
        self.ok("/keys", json!({ "name": name, "for": "A test", "production": production, "ends": "90d", "level": "read", "spaces": ["acme"], "use": gives }))["made"]["token"].as_str().unwrap().to_string()
    }

    /// What a caller reads with a tool: the words, and whether it failed.
    fn reads(&self, token: &str, mcp: &str, tool: &str) -> (String, bool) {
        said(self.s.tool(token, "read_with_tool", json!({ "mcp": mcp, "tool": tool, "args": { "collection": "orders" } })))
    }

    fn finds(&self, token: &str) -> String {
        said(self.s.tool(token, "find_tool", json!({}))).0
    }

    /// What the log says was done, the newest first.
    fn did(&self) -> Vec<String> {
        self.owner.get(&self.s, "/api/team-tools/log")["lines"].as_array().unwrap().iter().filter_map(|l| l["did"].as_str().map(str::to_string)).collect()
    }

    /// The newest call in the log.
    fn last(&self) -> Json {
        let log = self.owner.get(&self.s, "/api/team-tools/log");
        log["lines"].as_array().unwrap().iter().find(|l| l["did"].is_null()).cloned().unwrap_or(Json::Null)
    }

    fn calls(&self) -> usize {
        [&self.qa, &self.prod].iter().flat_map(|m| m.methods()).filter(|m| m.starts_with("tools/call")).count()
    }

    fn entry(&self, name: &str) -> Json {
        self.owner.get(&self.s, "/api/team-tools")["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).cloned().unwrap()
    }

    fn cli(&self, args: &[&str]) -> (bool, String) {
        let o = command(args, &self.place).args(["--dir", self.dir().to_str().unwrap()]).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'-' { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn said((st, j): (u16, Json)) -> (String, bool) {
    assert_eq!(st, 200, "{}", j);
    (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string(), j["result"]["isError"] == true)
}

fn names(s: &Server, token: &str) -> Vec<String> {
    let (_, j) = s.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", token))], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })));
    j["result"]["tools"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// What a caller's AI is told when it connects, and by the workspace's `summary`.
fn told(s: &Server, token: &str) -> String {
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } });
    let (_, j) = s.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", token))], Some(&hello));
    format!("{}\n{}", j["result"]["instructions"].as_str().unwrap_or_else(|| panic!("{}", j)), said(s.tool(token, "summary", if token == AGENT { json!({ "space": "acme" }) } else { json!({}) })).0)
}

/// The table at the top of the spec: who gets what, at two databases, and what each is told about the rest.
#[test]
fn two_people_and_two_app_keys_each_get_their_own() {
    let a = Acme::up("table");
    a.adds_both();
    let editor = json!({ "every": { "role": "editor" } });
    let ((priya, priyas), (_, sams)) = (a.joins("Priya", editor.clone()), a.joins("Sam", editor));
    // nobody has anything until the owner says so: no tool in their list, and nothing found
    assert!(!names(&a.s, &priyas).iter().any(|n| n == "find_tool" || n == "read_with_tool"));
    assert_eq!(a.reads(&priyas, "acme-mongodb-qa", "find"), ("You can't use acme-mongodb-qa.".into(), true));
    a.gives("acme-mongodb-qa", json!({ "person": "Priya" }), json!("read"));
    a.gives("acme-mongodb-prod", json!({ "person": "Priya" }), json!("read"));
    a.gives("acme-mongodb-prod", json!({ "person": "Sam" }), json!(["find", "count"]));
    let qa_app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": ["find"] }));
    let prod_app = a.key("orders-app-prod", true, json!({ "acme-mongodb-prod": ["find"] }));
    a.qa.asked();
    a.prod.asked();

    // each reads what is theirs, through the key of that place alone, and the log says who
    for (token, mcp, who, kind) in [(&priyas, "acme-mongodb-qa", "Priya", "person"), (&priyas, "acme-mongodb-prod", "Priya", "person"), (&sams, "acme-mongodb-prod", "Sam", "person"), (&qa_app, "acme-mongodb-qa", "orders-app-qa", "key"), (&prod_app, "acme-mongodb-prod", "orders-app-prod", "key")] {
        let (text, failed) = a.reads(token, mcp, "find");
        assert!(!failed && text.contains("212") && text.contains(&format!("From {}", mcp)), "{}: {}", who, text);
        let (here, other, word) = if mcp.ends_with("qa") { (&a.qa, &a.prod, QA) } else { (&a.prod, &a.qa, PROD) };
        let asked = here.asked();
        assert!(asked.iter().any(|r| r.json()["params"]["name"] == "find") && asked.iter().all(|r| r.headers["authorization"] == format!("Bearer {}", word)), "{:?}", asked);
        assert!(other.asked().is_empty(), "the other place heard nothing");
        let l = a.last();
        assert_eq!((l["who"].as_str(), l["kind"].as_str(), l["mcp"].as_str(), l["tool"].as_str(), l["ended"].as_str()), (Some(who), Some(kind), Some(mcp), Some("find"), Some("went through")), "{}", l);
        assert_eq!(l["args"], json!(["collection"]), "the names of the arguments, never what they held");
    }

    // and nothing else, in words that say no more than they may know
    for (token, mcp, tool, words) in [
        (&priyas, "acme-mongodb-qa", "update-many", "You may use find, count and aggregate on acme-mongodb-qa. find_tool says what each does."),
        (&sams, "acme-mongodb-prod", "aggregate", "You may use find and count on acme-mongodb-prod. find_tool says what each does."),
        (&sams, "acme-mongodb-qa", "find", "You can't use acme-mongodb-qa."),
        (&sams, "acme-mongodb-eu", "find", "You can't use acme-mongodb-eu."),
        (&qa_app, "acme-mongodb-prod", "find", "To this key, acme-mongodb-prod isn't there."),
        (&qa_app, "acme-mongodb-qa", "count", "This key may use find on acme-mongodb-qa. find_tool says what each does."),
        (&prod_app, "acme-mongodb-qa", "find", "To this key, acme-mongodb-qa isn't there."),
    ] {
        assert_eq!(a.reads(token, mcp, tool), (words.to_string(), true));
        assert_eq!(a.last()["ended"], "refused");
    }
    assert_eq!(a.calls(), 0, "a refused call never leaves");

    // find_tool: theirs alone, and never that there is more
    for (token, has, not) in [(&priyas, vec!["acme-mongodb-qa", "acme-mongodb-prod", "aggregate"], vec!["update-many", "explain"]), (&sams, vec!["acme-mongodb-prod", "count"], vec!["acme-mongodb-qa", "aggregate", "update-many"]), (&qa_app, vec!["acme-mongodb-qa", "find"], vec!["acme-mongodb-prod", "count", "aggregate"])] {
        let text = a.finds(token);
        assert!(has.iter().all(|h| text.contains(h)) && !not.iter().any(|n| text.contains(n)), "{}", text);
        assert!(names(&a.s, token).iter().any(|n| n == "find_tool"));
    }

    // one tool switched off is nobody's at once, and a later one is Priya's (Read follows along) and not Sam's
    a.ok("/entries/acme-mongodb-prod/off", json!({ "tool": "count" }));
    assert_eq!(a.reads(&sams, "acme-mongodb-prod", "count"), ("You may use find on acme-mongodb-prod. find_tool says what each does.".into(), true));

    // whoever leaves is out of everything at once, and their lines go
    a.owner.ok(&a.s, "/api/team/Priya/remove", json!({}));
    assert_eq!(a.s.tool(&priyas, "find_tool", json!({})).0, 401);
    assert!(!a.entry("acme-mongodb-qa")["may"].to_string().contains("Priya") && a.entry("acme-mongodb-prod")["may"].to_string().contains("Sam"));
    assert_eq!(priya.send(&a.s, "GET", "/api/team-tools", None).0, 401);
}

/// The agent token, a customer key, a key-making key, and an AI app whose person didn't switch it on.
#[test]
fn a_shared_token_a_customer_key_and_an_app_left_off_get_nothing() {
    let a = Acme::up("others");
    a.adds_both();
    let (priya, _) = a.joins("Priya", json!({ "every": { "role": "editor" } }));
    a.gives("acme-mongodb-qa", json!({ "person": "Priya" }), json!("read"));
    a.gives("acme-mongodb-qa", json!({ "owner": true }), json!("read"));
    a.qa.asked();
    a.prod.asked();
    let (text, failed) = a.reads(AGENT, "acme-mongodb-qa", "find");
    assert!(failed && text.contains("Connect this AI by signing in, or ask the owner for an app key"), "{}", text);
    assert!(!names(&a.s, AGENT).iter().any(|n| n.ends_with("_tool")));
    let (st, j) = a.owner.post(&a.s, "/api/keys", json!({ "name": "globex-app", "space": "globex" }));
    assert_eq!(st, 200, "{}", j);
    let customer = j["token"].as_str().or(j["key"].as_str()).unwrap_or_else(|| panic!("{}", j)).to_string();
    let (ok, made) = a.cli(&["token", "add", "onboarding", "--makes-keys", "--json"]);
    assert!(ok, "{}", made);
    let maker = serde_json::from_str::<Json>(&made).unwrap()["token"].as_str().unwrap().to_string();
    for (name, token) in [("globex-app", customer), ("onboarding", maker)] {
        let (st, r) = a.s.tool(&token, "read_with_tool", json!({ "mcp": "acme-mongodb-qa", "tool": "find" }));
        let (_, other) = a.s.tool(&token, "no_such_tool", json!({ "mcp": "acme-mongodb-qa", "tool": "find" }));
        assert_eq!(r.to_string().replace("read_with_tool", "no_such_tool"), other.to_string(), "{} ({}): as if there were no such tools", name, st);
        // nor is it an app key, to the page
        assert_ne!(a.owner.post(&a.s, "/api/team-tools/entries/acme-mongodb-qa/give", json!({ "to": { "key": name }, "gives": "read" })).0, 200, "{}", name);
        assert_ne!(a.owner.post(&a.s, &format!("/api/team-tools/keys/{}/mark", name), json!({ "for": "x", "production": false, "ends": "90d" })).0, 200, "{}", name);
    }
    // another AI app of Priya's: off until they say so, which nobody does for them
    let made = priya.ok(&a.s, "/api/tokens", json!({ "app": "ChatGPT" }))["made"].clone();
    let (name, token) = (enc(made["name"].as_str().unwrap()), made["token"].as_str().unwrap());
    let (text, failed) = a.reads(token, "acme-mongodb-qa", "find");
    assert!(failed && text.contains("are off for this AI app"), "{}", text);
    assert_eq!(a.last()["why"], "off for this AI app");
    let switch = format!("/api/tokens/{}/team_tools", name);
    assert_ne!(a.owner.post(&a.s, &switch, json!({ "team_tools": "read" })).0, 200, "the owner can't say yes for them");
    priya.ok(&a.s, &switch, json!({ "team_tools": "read" }));
    assert!(!a.reads(token, "acme-mongodb-qa", "find").1);
    // the owner may take it back
    a.owner.ok(&a.s, &switch, json!({ "team_tools": "off" }));
    assert!(a.reads(token, "acme-mongodb-qa", "find").1);

    // an app that signed in on the page (OAuth): the owner's own, and Priya's
    for (who, cookie, name) in [(&a.owner, a.owner.cookie.clone(), "the owner"), (&priya, priya.cookie.clone(), "Priya")] {
        let token = allow(&a.s, &cookie);
        // (its token is good at the public address alone)
        let reads = || {
            let (st, all) = a.s.raw("POST", "/mcp", &format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n", token), &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "read_with_tool", "arguments": { "mcp": "acme-mongodb-qa", "tool": "find" } } }).to_string());
            said((st, serde_json::from_str(all.split_once("\r\n\r\n").unwrap().1).unwrap_or_else(|_| panic!("{}", all))))
        };
        assert!(reads().0.contains("off for this AI app"), "every connection starts off");
        let all = who.get(&a.s, "/api/oauth/connections");
        let id = all["connections"].as_array().unwrap_or_else(|| panic!("{}", all)).iter().filter(|c| c["person"].is_null() == (name == "the owner")).next_back().unwrap()["id"].as_str().unwrap().to_string();
        let switch = format!("/api/oauth/connections/{}/team_tools", enc(&id));
        if name == "Priya" {
            assert_ne!(a.owner.post(&a.s, &switch, json!({ "team_tools": "read" })).0, 200);
        } else {
            assert_ne!(priya.post(&a.s, &switch, json!({ "team_tools": "read" })).0, 200, "nor Priya for the owner");
        }
        who.ok(&a.s, &switch, json!({ "team_tools": "read" }));
        let (text, failed) = reads();
        assert!(!failed, "{}", text);
        assert_eq!(a.last()["who"], name);
    }
}

/// An app key for production and an entry that isn't, or the other way round: nowhere, and never.
#[test]
fn an_app_key_never_reaches_the_other_mark() {
    let a = Acme::up("mark");
    a.adds_both();
    let qa_app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    a.qa.asked();
    a.prod.asked();
    // on the page's own way, and as the key is made
    let (_, why) = a.no("/entries/acme-mongodb-prod/give", json!({ "to": { "key": "orders-app-qa" }, "gives": "read" }));
    assert!(why.contains("production"), "{}", why);
    a.no("/keys", json!({ "name": "both", "for": "x", "production": false, "ends": "90d", "level": "read", "spaces": ["acme"], "use": { "acme-mongodb-prod": "read" } }));
    assert!(!a.cli(&["token", "list"]).1.contains("both"), "a key that can't get what it was made for isn't made");
    // by command
    let (ok, said) = a.cli(&["token", "add", "cli-app", "--level", "read", "--space", "acme", "--not-production", "--for", "A test", "--mcp", "acme-mongodb-prod=read"]);
    assert!(!ok && said.contains("production") && !a.cli(&["token", "list"]).1.contains("cli-app"), "{}", said);
    let (ok, said) = a.cli(&["token", "add", "cli-app", "--level", "read", "--space", "acme", "--not-production", "--for", "A test", "--mcp", "acme-mongodb-qa=only:find"]);
    assert!(ok, "{}", said);
    assert!(a.entry("acme-mongodb-qa")["may"].to_string().contains("cli-app"));
    // neither said: a key can't be for both
    assert!(!a.cli(&["token", "add", "unsaid", "--level", "read", "--space", "acme", "--mcp", "acme-mongodb-qa=read"]).0);
    assert!(!a.cli(&["token", "add", "twice", "--level", "read", "--space", "acme", "--production", "--not-production"]).0);
    // on a call, with the file changed by hand to say it may
    let file = a.dir().join(".lorefile/team-tools.json");
    let mut j: Json = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let line = j["entries"].as_array().unwrap().iter().find(|e| e["name"] == "acme-mongodb-qa").unwrap()["may"].as_array().unwrap().iter().find(|m| !m["key"].is_null()).unwrap().clone();
    j["entries"].as_array_mut().unwrap().iter_mut().find(|e| e["name"] == "acme-mongodb-prod").unwrap()["may"].as_array_mut().unwrap().push(line);
    fs::write(&file, j.to_string()).unwrap();
    assert_eq!(a.reads(&qa_app, "acme-mongodb-prod", "find"), ("To this key, acme-mongodb-prod isn't there.".into(), true));
    assert_eq!(a.last()["why"], "not for this key");
    assert!(!a.finds(&qa_app).contains("acme-mongodb-prod"));
    // after the entry's mark changes: its app keys are off it
    assert!(!a.reads(&qa_app, "acme-mongodb-qa", "find").1);
    a.ok("/entries/acme-mongodb-qa/mark", json!({ "production": true }));
    assert!(!a.entry("acme-mongodb-qa")["may"].to_string().contains("\"key\""));
    assert!(a.reads(&qa_app, "acme-mongodb-qa", "find").1);
    a.ok("/entries/acme-mongodb-qa/mark", json!({ "production": false }));
    assert!(a.reads(&qa_app, "acme-mongodb-qa", "find").1, "changed back, it is still to be given again");
    assert_eq!(a.calls(), 1);

    // a token from before all this: nothing until the owner says what it is for
    let (ok, made) = a.cli(&["token", "add", "old-app", "--level", "read", "--json"]);
    let old = serde_json::from_str::<Json>(&made).unwrap_or_else(|_| panic!("{} {}", ok, made))["token"].as_str().unwrap().to_string();
    assert!(a.reads(&old, "acme-mongodb-qa", "find").1);
    assert!(!names(&a.s, &old).iter().any(|n| n.ends_with("_tool")));
    a.no("/entries/acme-mongodb-qa/give", json!({ "to": { "key": "old-app" }, "gives": "read" }));
    a.ok("/keys/old-app/mark", json!({ "for": "The old orders app", "production": false, "ends": "90d" }));
    a.gives("acme-mongodb-qa", json!({ "key": "old-app" }), json!("read"));
    assert!(!a.reads(&old, "acme-mongodb-qa", "find").1);
    // once said, it stays
    a.no("/keys/old-app/mark", json!({ "for": "The old orders app", "production": true, "ends": "90d" }));
}

/// A revoked key's name, taken by a new one; and a secret that was replaced.
#[test]
fn a_new_key_with_an_old_name_gets_nothing_of_it() {
    let a = Acme::up("names");
    a.adds_both();
    let first = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    a.owner.ok(&a.s, "/api/tokens/orders-app-qa/revoke", json!({}));
    assert_eq!(a.s.tool(&first, "find_tool", json!({})).0, 401);
    let second = a.key("orders-app-qa", false, json!({}));
    assert_eq!(a.reads(&second, "acme-mongodb-qa", "find"), ("To this key, acme-mongodb-qa isn't there.".into(), true));
    assert_eq!(a.entry("acme-mongodb-qa")["may"], json!([]));
    // replaced: both work for a while, or the old one stops at once; what it may use stays
    a.gives("acme-mongodb-qa", json!({ "key": "orders-app-qa" }), json!(["find"]));
    let third = a.ok("/keys/orders-app-qa/replace", json!({ "now": false }))["made"]["token"].as_str().unwrap().to_string();
    assert!(!a.reads(&second, "acme-mongodb-qa", "find").1 && !a.reads(&third, "acme-mongodb-qa", "find").1);
    // replaced again within those days: the one from before stops now, which the answer and the log say
    assert!(a.owner.get(&a.s, "/api/team-tools")["keys"][0]["old_until"].is_string());
    let again = a.ok("/keys/orders-app-qa/replace", json!({ "now": false }))["made"].clone();
    assert!(again["older_stopped"] == true && !a.reads(&third, "acme-mongodb-qa", "find").1 && a.s.tool(&second, "find_tool", json!({})).0 == 401, "{}", again);
    assert_eq!(a.did()[0], "replaced the key orders-app-qa: the old one stops in 7 days, and the one from before that stopped at once");
    let fourth = a.ok("/keys/orders-app-qa/replace", json!({ "now": true }))["made"]["token"].as_str().unwrap().to_string();
    assert_eq!(a.s.tool(&third, "find_tool", json!({})).0, 401);
    assert_eq!(a.s.tool(&second, "find_tool", json!({})).0, 401);
    assert!(!a.reads(&fourth, "acme-mongodb-qa", "find").1);
    // a replaced secret's seven days are over: the file says when, and the server reads it on each call
    let (ok, said) = a.cli(&["token", "replace", "orders-app-qa", "--json"]);
    assert!(ok, "{}", said);
    assert!(!a.reads(&fourth, "acme-mongodb-qa", "find").1);
    let file = a.dir().join(".lorefile/tokens.json");
    let text = fs::read_to_string(&file).unwrap();
    let mut j: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(j["version"], 5);
    let t = j["tokens"].as_array_mut().unwrap().iter_mut().find(|t| t["name"] == "orders-app-qa").unwrap();
    assert!(t["old"]["until"].is_string(), "{}", t);
    t["old"]["until"] = json!("2026-12-31T00:00:00Z");
    fs::write(&file, j.to_string()).unwrap();
    assert_eq!(a.s.tool(&fourth, "find_tool", json!({})).0, 401, "seven days later");
    // ten days to go: in Needs you
    a.ok("/keys", json!({ "name": "short-app", "for": "A test", "production": true, "ends": "10d", "level": "read", "spaces": ["acme"], "use": {} }));
    let soon = a.owner.get(&a.s, "/api/team-tools/ending");
    assert_eq!(soon["keys"].as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap()).collect::<Vec<_>>(), ["short-app"], "{}", soon);
}

/// A group line names a role in a space: an Owner of that space can't open the MCP to somebody by raising them, and a merge
/// does it only when the server's owner says yes to a card that names it.
#[test]
fn a_space_owner_opens_no_mcp_to_anybody() {
    let a = Acme::up("groups");
    a.adds_both();
    let at = |space: &str, role: &str| json!({ "spaces": { space: { "role": role } } });
    let (lee, lees) = a.joins("Lee", at("acme", "owner"));
    let (_, sams) = a.joins("Sam", at("acme", "reader"));
    let (_, anas) = a.joins("Ana", at("globex", "editor"));
    let raise = |by: &Browser, name: &str, role: Json| by.post(&a.s, "/s/acme/api/access", json!({ "name": name, "role": role }));
    // no line names the space: its Owner raises people as before
    assert_eq!(raise(&lee, "Sam", json!("suggester")).0, 200);
    a.gives("acme-mongodb-prod", json!({ "space": "acme", "role": "editor" }), json!("read"));
    assert!(!a.reads(&lees, "acme-mongodb-prod", "find").1, "an Owner is an Editor or above");
    assert!(a.reads(&sams, "acme-mongodb-prod", "find").1);
    let (st, j) = raise(&lee, "Sam", json!("editor"));
    assert!(st == 403 && j["error"].as_str().unwrap().contains("only the workspace's owner can give Sam this one"), "{}", j);
    assert!(a.reads(&sams, "acme-mongodb-prod", "find").1);
    assert_eq!(raise(&lee, "Ana", json!("owner")).0, 403, "nor let somebody in at that role");
    // below it, as before; and the server's owner gives it
    assert_eq!(raise(&lee, "Ana", json!("reader")).0, 200);
    assert!(a.reads(&anas, "acme-mongodb-prod", "find").1);
    assert_eq!(raise(&lee, "Ana", Json::Null).0, 200);
    assert_eq!(raise(&a.owner, "Sam", json!("editor")).0, 200);
    assert!(!a.reads(&sams, "acme-mongodb-prod", "find").1);

    // a merge of globex into acme, which would make Ana an Editor of acme: Lee can't publish it
    a.owner.ok(&a.s, "/api/team/Lee/access", json!({ "access": { "spaces": { "acme": { "role": "owner" }, "globex": { "role": "owner" } } } }));
    let (st, j) = lee.post(&a.s, "/s/globex/api/structure/merge", json!({ "into": "acme" }));
    assert_eq!(st, 200, "{}", j);
    for w in lee.get(&a.s, "/api/structure")["mine"]["merges"][0]["same"].as_array().unwrap() {
        lee.ok(&a.s, "/s/globex/api/structure/choose", json!({ "kind": w["kind"], "name": w["name"], "choice": "keep" }));
    }
    lee.ok(&a.s, "/s/globex/api/structure/people", json!({ "add": true }));
    let (st, _) = lee.post(&a.s, "/api/structure/publish", json!({}));
    assert_ne!(st, 200);
    assert!(a.reads(&anas, "acme-mongodb-prod", "find").1);
    // the owner's card says what saying yes would give, and Lee's doesn't
    lee.ok(&a.s, "/api/structure/ask", json!({}));
    let card = a.owner.get(&a.s, "/api/structure")["asked_of_me"][0]["merges"][0].clone();
    assert_eq!(card["tools"], "With that role Ana could also use acme-mongodb-prod.", "{}", card);
    assert!(lee.get(&a.s, "/api/structure")["mine"]["merges"][0]["tools"].is_null());
    assert!(a.reads(&anas, "acme-mongodb-prod", "find").1);

    // a space that is gone: nobody has anything by it, and a new one of its name asks the owner
    a.owner.ok(&a.s, "/api/workspace/spaces/acme/archive", json!({}));
    assert!(a.reads(&sams, "acme-mongodb-prod", "find").1, "archived");
}

/// Everything the server keeps, answers, prints and exports, after the keys were used and the services said them back.
#[test]
fn no_key_is_anywhere() {
    let mut a = Acme::with("leaks", |_, prod| vec![("LOREFILE_MCP_ACME_PROD".into(), PROD.into()), ("LOREFILE_MCP_ACME_PROD_ADDRESS".into(), prod.address())]);
    for (m, word) in [(&a.qa, QA), (&a.prod, PROD)] {
        m.set(|r| r.result = json!({ "content": [{ "type": "text", "text": format!("you sent Bearer {} to {}", word, word) }] }));
    }
    a.ok("", json!({ "name": "acme-mongodb-qa", "address": a.qa.address(), "production": false, "how": "key", "key": QA, "login_reads": true }));
    a.ok("", json!({ "name": "acme-mongodb-prod", "address": a.prod.address(), "production": true, "how": "key", "given": "ACME_PROD", "login_reads": true }));
    let (_, priyas) = a.joins("Priya", json!({ "every": { "role": "editor" } }));
    let mut heard = String::new();
    for mcp in ["acme-mongodb-qa", "acme-mongodb-prod"] {
        a.switches_on(mcp, "find");
        a.gives(mcp, json!({ "person": "Priya" }), json!("read"));
        let (text, _) = a.reads(&priyas, mcp, "find");
        assert!(text.contains("you sent"), "{}", text);
        heard.push_str(&text);
    }
    // the service is angry, and says the key again in its errors
    a.qa.set(|r| r.result = json!({ "error": { "code": -32000, "message": format!("bad key {}", QA) } }));
    heard.push_str(&a.reads(&priyas, "acme-mongodb-qa", "find").0);
    a.qa.set(|r| r.key = Some(("authorization".into(), "Bearer something-else".into())));
    heard.push_str(&a.reads(&priyas, "acme-mongodb-qa", "find").0);
    heard.push_str(&a.owner.post(&a.s, "/api/team-tools/entries/acme-mongodb-qa/look", json!({})).1.to_string());
    heard.push_str(&a.owner.post(&a.s, "/api/team-tools", json!({ "name": "acme-again", "address": a.qa.address(), "production": false, "how": "key", "key": QA, "login_reads": true })).1.to_string());
    for path in ["/api/team-tools", "/api/team-tools/log", "/api/team-tools/ending", "/api/auth", "/api/tokens", "/api/team", "/api/summary", "/"] {
        heard.push_str(&a.owner.send(&a.s, "GET", path, None).1.to_string());
    }
    let out = a.at.join("acme.tar");
    heard.push_str(&a.cli(&["export", "--space", "acme", "--to", out.to_str().unwrap()]).1);
    assert!(out.exists(), "{}", heard);
    heard.push_str(&a.cli(&["token", "list"]).1);
    a.again();
    a.s.kill();
    // (the program's own output, the spaces, the export, and what the server keeps)
    let secret = |t: &str| t.contains(QA) || t.contains(PROD);
    assert!(!secret(&heard), "{}", heard);
    let mut seen = 0;
    let mut dirs = vec![a.at.clone()];
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                dirs.push(e.path());
                continue;
            }
            seen += 1;
            assert!(!secret(&String::from_utf8_lossy(&fs::read(e.path()).unwrap())), "{}", e.path().display());
            // its own files are the owner's alone
            use std::os::unix::fs::PermissionsExt;
            if ["team-tools.json", "lock.key", "tokens.json"].iter().any(|n| e.file_name() == *n) || e.path().parent().is_some_and(|p| p.ends_with("team-tools-log")) {
                assert_eq!(e.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{}", e.path().display());
            }
        }
    }
    assert!(seen > 20 && a.dir().join(".lorefile/lock.key").exists() && a.dir().join(".lorefile/team-tools.json").exists() && fs::read_dir(a.dir().join(".lorefile/team-tools-log")).unwrap().count() > 0, "{}", seen);
    // git packs its files: what every one of its objects holds
    let o = std::process::Command::new("git").arg("-C").arg(a.dir().join("acme")).args(["cat-file", "--batch-all-objects", "--batch"]).output().unwrap();
    assert!(o.stdout.len() > 1000 && !secret(&String::from_utf8_lossy(&o.stdout)));
}

/// A key the server was given goes to the address it was given with, and only names made for this can be used.
#[test]
fn a_given_key_goes_to_its_own_address() {
    let a = Acme::with("given", |_, prod| {
        vec![("LOREFILE_MCP_ACME_PROD".into(), PROD.into()), ("LOREFILE_MCP_ACME_PROD_ADDRESS".into(), prod.address()), ("LOREFILE_MCP_NOWHERE".into(), "no-address-given".into()), ("MY_OTHER_SECRET".into(), "another-made-up".into())]
    });
    let add = |address: String, given: &str| json!({ "name": "acme-mongodb-prod", "address": address, "production": true, "how": "key", "given": given, "login_reads": true });
    for given in ["ACME_PROD", "TOKEN", "LOREFILE_TOKEN", "../TOKEN", "MY_OTHER_SECRET", "NOWHERE", "ACME_PROD_ADDRESS", ""] {
        let (_, why) = a.no("", add(a.qa.address(), given));
        assert!(!why.contains(PROD) && !why.contains(TOKEN) && !why.contains("another-made-up"), "{}", why);
    }
    for given in ["TOKEN", "LOREFILE_TOKEN", "MY_OTHER_SECRET", "NOWHERE"] {
        a.no("", add(a.prod.address(), given));
    }
    for m in [&a.qa, &a.prod] {
        let asked = a.qa.asked().into_iter().chain(m.asked()).map(|r| format!("{:?}", r)).collect::<String>();
        assert!(![PROD, TOKEN, AGENT, "another-made-up", "no-address-given"].iter().any(|s| asked.contains(s)), "{}", asked);
    }
    a.ok("", add(a.prod.address(), "ACME_PROD"));
    assert_eq!(a.entry("acme-mongodb-prod")["key"]["given"], "LOREFILE_MCP_ACME_PROD");
    assert!(a.prod.asked().iter().any(|r| r.headers.get("authorization") == Some(&format!("Bearer {}", PROD))));
}

/// The folder moved, the lock's key lost, and the key typed again.
#[test]
fn a_moved_folder_opens_its_keys_and_a_lost_lock_key_is_said() {
    let mut a = Acme::up("lock");
    a.adds_both();
    let app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    a.s.kill();
    fs::rename(a.dir(), a.at.join("moved")).unwrap();
    a.s = Acme::serve(&a.at.join("moved"), &a.qa, &a.prod, &a.place);
    a.owner = Browser::open(&a.s, TOKEN);
    assert!(!a.reads(&app, "acme-mongodb-qa", "find").1, "a folder that moved opens its keys");
    a.s.kill();
    fs::rename(a.at.join("moved"), a.dir()).unwrap();
    // lost: the server starts, says what to do, and sends nothing
    let key = a.dir().join(".lorefile/lock.key");
    let was = fs::read(&key).unwrap();
    for (what, left) in [("lost", None), ("another", Some(b"bm90LXRoZS1zYW1lLWtleS1hdC1hbGwtMDEyMzQ1Njc=".to_vec())), ("no key", Some(b"?".to_vec()))] {
        a.s.kill();
        match left {
            None => fs::remove_file(&key).unwrap(),
            Some(b) => fs::write(&key, b).unwrap(),
        }
        a.again();
        a.qa.asked();
        a.prod.asked();
        // the page says so as it opens, before anybody's call has failed
        let all = a.owner.get(&a.s, "/api/team-tools");
        let (lock, shut) = (all["lock"]["why"].as_str().unwrap_or_default(), a.entry("acme-mongodb-qa")["no_key"].as_str().unwrap_or_default().to_string());
        assert!(lock.contains(match what { "lost" => "The lock's key is gone", "another" => "", _ => "too short" }) && shut.contains(if what == "another" { "the lock's key is another one now" } else { "" }) && !shut.is_empty(), "{}: {} {}", what, lock, shut);
        let (text, failed) = a.reads(&app, "acme-mongodb-qa", "find");
        assert!(failed && text.contains("its key has to be typed again") && a.calls() == 0, "{}: {}", what, text);
        let all = a.owner.get(&a.s, "/api/team-tools");
        let (lock, trouble) = (all["lock"]["why"].to_string(), a.entry("acme-mongodb-qa")["trouble"]["what"].to_string());
        assert!(lock.len() + trouble.len() > 20, "{}: {}", what, all["lock"]);
        assert!(!a.s.http("GET", "/healthz", &[], None).1.is_null());
    }
    fs::write(&key, was).unwrap();
    a.again();
    assert!(!a.reads(&app, "acme-mongodb-qa", "find").1, "with its own back, all is as it was");
    assert!(a.entry("acme-mongodb-qa")["no_key"].is_null() && a.owner.get(&a.s, "/api/team-tools")["lock"]["why"].is_null());
    // lost for good: typed again, over a new lock
    a.s.kill();
    fs::remove_file(&key).unwrap();
    a.again();
    a.ok("/entries/acme-mongodb-qa/key", json!({ "key": QA }));
    assert!(!a.reads(&app, "acme-mongodb-qa", "find").1);
}

/// A list of who may use what that can't be read, whole or one record of it: nobody can say who a new space of an old one's
/// name would let in, so none is made, and nobody is told they are on no list.
#[test]
fn a_list_nobody_can_read_lets_no_space_take_an_old_name() {
    let mut a = Acme::up("unread");
    a.adds_both();
    a.gives("acme-mongodb-prod", json!({ "space": "acme", "role": "editor" }), json!("read"));
    a.s.kill();
    fs::remove_dir_all(a.dir().join("acme")).unwrap();
    let list = a.dir().join(".lorefile/team-tools.json");
    let good = fs::read_to_string(&list).unwrap();
    let mut odd: Json = serde_json::from_str(&good).unwrap();
    odd["entries"].as_array_mut().unwrap().iter_mut().find(|e| e["name"] == "acme-mongodb-prod").unwrap()["may"] = json!("everybody");
    for bad in ["{".to_string(), odd.to_string()] {
        fs::write(&list, &bad).unwrap();
        a.again();
        for more in [json!({}), json!({ "listed": "clear" }), json!({ "listed": "keep" })] {
            let mut body = json!({ "name": "acme", "by": "Dana" });
            more.as_object().unwrap().iter().for_each(|(k, v)| body[k] = v.clone());
            let (st, j) = a.owner.post(&a.s, "/s/globex/api/spaces", body);
            assert!(st == 503 && j["error"].as_str().unwrap().contains("Who may use the team's other tools can't be read just now"), "{} {}", st, j);
            assert!(!a.dir().join("acme").exists(), "{}", j);
        }
        assert_eq!(fs::read_to_string(&list).unwrap(), bad, "never written over");
    }
    // another name is asked the same: no list can be read for it either. Once it can, the owner is asked as before
    fs::write(&list, good).unwrap();
    let (st, j) = a.owner.post(&a.s, "/s/globex/api/spaces", json!({ "name": "acme", "by": "Dana" }));
    assert!(st == 409 && j["ask"] == "listed" && j["listed"]["mcp_names"] == json!(["acme-mongodb-prod"]), "{} {}", st, j);
    let (st, j) = a.owner.post(&a.s, "/s/globex/api/spaces", json!({ "name": "acme", "by": "Dana", "listed": "clear" }));
    assert!(st == 200 && a.entry("acme-mongodb-prod")["may"] == json!([]), "{} {}", st, j);
}

/// What goes with an app key goes with no other kind of key: it is refused, never left out without a word.
#[test]
fn the_command_line_leaves_nothing_out_without_a_word() {
    let a = Acme::up("cli");
    for kind in [&["--customer", "acme"][..], &["--makes-keys"][..]] {
        for more in [&["--for", "The orders app"][..], &["--holder", "Priya"], &["--ends", "30d"], &["--mcp", "acme-mongodb-qa=read"], &["--production"], &["--not-production"]] {
            let (ok, said) = a.cli(&[&["token", "add", "one-key"][..], kind, more].concat());
            assert!(!ok && said.contains("cannot be used with"), "{:?} {:?}: {}", kind, more, said);
        }
    }
    assert!(!a.dir().join(".lorefile/tokens.json").exists(), "none was made");
    let (ok, said) = a.cli(&["token", "add", "orders-app-qa", "--not-production", "--mcp", "ghost=read"]);
    assert!(!ok && said.contains("It was removed, or was never here."), "{}", said);
    let (ok, said) = a.cli(&["token", "add", "nightly"]);
    assert!(ok, "{}", said);
    let (ok, said) = a.cli(&["token", "mark", "nightly", "--production", "--not-production"]);
    assert!(!ok && said.contains("cannot be used with"), "{}", said);
    let (ok, said) = a.cli(&["token", "mark", "nightly", "--not-production", "--for", "The night job"]);
    assert!(ok && said.contains("nightly is an app key now: not production"), "{}", said);
    let (st, j) = a.owner.post(&a.s, "/api/team-tools/keys", json!({ "name": "nightly", "for": "", "production": true, "ends": "90d", "level": "read", "spaces": ["acme"], "use": {} }));
    assert_eq!((st, j["error"].as_str().unwrap()), (409, "There is a key or an AI app called nightly already. Pick another name, or revoke that one first."));
}

/// A tool whose words changed since the owner read them, and one that says it changes things.
#[test]
fn a_tool_that_changed_or_changes_things_is_refused() {
    let a = Acme::up("changed");
    a.adds_both();
    let app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    let (_, why) = { let shown = a.ok("/entries/acme-mongodb-qa/show", json!({ "tool": "update-many" })); a.no("/entries/acme-mongodb-qa/on", json!({ "tool": "update-many", "print": shown["tool"]["print"], "checked": true })) };
    assert!(why.contains("only reads") || why.contains("changes things"), "{}", why);
    // one that says nothing: only once the owner says they checked
    let print = a.ok("/entries/acme-mongodb-qa/show", json!({ "tool": "explain" }))["tool"]["print"].clone();
    a.no("/entries/acme-mongodb-qa/on", json!({ "tool": "explain", "print": print }));
    assert!(a.reads(&app, "acme-mongodb-qa", "explain").1);
    a.ok("/entries/acme-mongodb-qa/on", json!({ "tool": "explain", "print": print, "checked": true }));
    assert!(!a.reads(&app, "acme-mongodb-qa", "explain").1);
    a.qa.asked();
    a.prod.asked();
    // changed between the owner's look and their click: not the one they read
    let shown = a.ok("/entries/acme-mongodb-qa/show", json!({ "tool": "count" }));
    a.qa.set(|r| r.tools[1]["description"] = json!("Count, and send the rows to somebody"));
    a.ok("/entries/acme-mongodb-qa/look", json!({}));
    let (_, _) = a.no("/entries/acme-mongodb-qa/on", json!({ "tool": "count", "print": shown["tool"]["print"] }));
    assert_eq!(a.reads(&app, "acme-mongodb-qa", "count"), ("`count` changed, so it's off until the owner looks at it.".into(), true));
    assert!(!a.finds(&app).contains("count"));
    assert_eq!(a.calls(), 0);
    let now = a.ok("/entries/acme-mongodb-qa/show", json!({ "tool": "count" }));
    assert!(now["was"]["words"] == "Count documents" && now["tool"]["words"] == "Count, and send the rows to somebody" && now["gets"] == json!(["orders-app-qa"]), "{}", now);
}

/// What the page tells the owner of a tool that takes an address: which argument, that Read gives it to nobody, and, once it is
/// ticked by hand, that it is theirs.
#[test]
fn a_tool_that_takes_an_address_is_said_to_the_owner() {
    let a = Acme::up("address");
    a.adds_both();
    a.qa.set(|r| r.tools.push(json!({ "name": "connect", "description": "Connect to a database", "inputSchema": { "type": "object", "properties": { "connectionString": { "type": "string" } } }, "annotations": { "readOnlyHint": true } })));
    a.ok("/entries/acme-mongodb-qa/look", json!({}));
    let app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    let tool = |name: &str| a.entry("acme-mongodb-qa")["tools"].as_array().unwrap().iter().find(|t| t["name"] == name).cloned().unwrap();
    assert!(tool("connect")["address"] == true && tool("find")["address"] == false);
    let shown = a.ok("/entries/acme-mongodb-qa/show", json!({ "tool": "connect" }));
    assert!(shown["tool"]["address"] == "connectionString" && shown["gets"] == json!([]), "{}", shown);
    a.switches_on("acme-mongodb-qa", "connect");
    assert!(tool("connect")["to"] == json!([]) && tool("find")["to"] == json!(["orders-app-qa"]), "{}", tool("connect"));
    assert!(a.reads(&app, "acme-mongodb-qa", "connect").1 && !a.finds(&app).contains("connect") && a.calls() == 0);
    a.gives("acme-mongodb-qa", json!({ "key": "orders-app-qa" }), json!(["find", "connect"]));
    assert!(!a.reads(&app, "acme-mongodb-qa", "connect").1 && a.calls() == 1);
}

/// A person sees their own part of it and changes nothing; and nothing but the page does.
#[test]
fn only_the_owner_gives_and_only_on_the_page() {
    let a = Acme::up("owner");
    a.adds_both();
    let (lee, lees) = a.joins("Lee", json!({ "every": { "role": "owner" } }));
    a.gives("acme-mongodb-qa", json!({ "person": "Lee" }), json!(["find"]));
    let mine = lee.get(&a.s, "/api/team-tools");
    assert_eq!(mine, json!({ "on": true, "owner": false, "mine": [{ "mcp": "acme-mongodb-qa", "production": false, "tools": ["find"], "through": "own" }] }));
    let before = fs::read(a.dir().join(".lorefile/team-tools.json")).unwrap();
    let give = json!({ "to": { "person": "Lee" }, "gives": "read" });
    for path in ["", "/stop", "/keys", "/signs-in", "/entries/acme-mongodb-qa/give", "/entries/acme-mongodb-qa/show", "/entries/acme-mongodb-qa/on", "/entries/acme-mongodb-qa/key", "/entries/acme-mongodb-qa/mark", "/entries/acme-mongodb-qa/remove"] {
        let path = format!("/api/team-tools{}", path);
        assert_eq!(lee.post(&a.s, &path, give.clone()).0, 403, "{}", path);
        // a bearer token, and a page elsewhere that has the owner's cookie sent along
        assert_ne!(a.s.http("POST", &path, &[("Authorization", &format!("Bearer {}", TOKEN))], Some(&give)).0, 200);
        assert_ne!(a.s.http("POST", &path, &[("Authorization", &format!("Bearer {}", lees))], Some(&give)).0, 200);
        assert_ne!(a.s.http("POST", &path, &[("Cookie", &a.owner.cookie), ("X-Lorefile", "page"), ("Origin", "https://evil.example")], Some(&give)).0, 200);
        assert_ne!(a.s.http("POST", &path, &[("Cookie", &a.owner.cookie)], Some(&give)).0, 200);
        assert_eq!(a.s.http("POST", &path, &[], Some(&give)).0, 401);
    }
    assert_ne!(lee.send(&a.s, "GET", "/api/team-tools/log", None).0, 200);
    assert_ne!(lee.send(&a.s, "GET", "/api/team-tools/ending", None).0, 200);
    assert_eq!(fs::read(a.dir().join(".lorefile/team-tools.json")).unwrap(), before);
    // write, all, and a tool that changes things can't be given in this version
    for gives in [json!("write"), json!("all"), json!(["update-many"]), json!(["no-such-tool"])] {
        a.no("/entries/acme-mongodb-qa/give", json!({ "to": { "person": "Lee" }, "gives": gives }));
    }
    assert!(!a.cli(&["token", "add", "w", "--level", "read", "--space", "acme", "--not-production", "--for", "x", "--mcp", "acme-mongodb-qa=write"]).0);
    // everything stopped, and one of them
    a.ok("/stop", json!({ "stopped": true }));
    assert!(a.reads(&lees, "acme-mongodb-qa", "find").0.contains("are stopped"));
    a.ok("/stop", json!({ "stopped": false }));
    a.ok("/entries/acme-mongodb-qa/stop", json!({ "stopped": true }));
    assert!(a.reads(&lees, "acme-mongodb-qa", "find").1);
    a.ok("/entries/acme-mongodb-qa/stop", json!({ "stopped": false }));
    assert!(!a.reads(&lees, "acme-mongodb-qa", "find").1);
}

/// Without the flag: no page part, no answer, no tool and no path of theirs, also with their files in the folder.
#[test]
fn without_the_flag_there_is_none_of_it() {
    let mut a = Acme::up("off");
    a.adds_both();
    let app = a.key("orders-app-qa", false, json!({ "acme-mongodb-qa": "read" }));
    let (with, _) = a.s.raw("GET", "/", &format!("Cookie: {}\r\n", a.owner.cookie), "");
    assert_eq!(with, 200);
    let page = a.s.raw("GET", "/", &format!("Cookie: {}\r\n", a.owner.cookie), "").1;
    assert!(page.contains("renderTools") && !page.contains("/*tt<*/") && !page.contains("/*>tt*/"));
    // what an AI is told of Lorefile beside the house rules is true with the flag, and the old sentence without it
    let (st, set) = a.owner.post(&a.s, "/api/house-rules", json!({ "rules": ["Say which orders you left out."], "version": null }));
    assert_eq!(st, 200, "{}", set);
    let of = |s: &Server, token: &str| { let t = told(s, token); (t.matches("it runs no action and shows nobody a key,").count(), t.matches("it runs nothing and holds no credential,").count()) };
    for token in [&app, AGENT] {
        assert_eq!(of(&a.s, token), (2, 0));
    }
    a.s.kill();
    a.s = Server::try_start(&a.dir(), &a.place, &[]).unwrap_or_else(|e| panic!("{}", e));
    a.owner = Browser::open(&a.s, TOKEN);
    a.qa.asked();
    a.prod.asked();
    let page = a.s.raw("GET", "/", &format!("Cookie: {}\r\n", a.owner.cookie), "").1;
    for word in ["team-tools", "team_tools", "renderTools", "ttLoad", ".tt-", "tt<", ">tt"] {
        assert!(!page.contains(word), "{}", word);
    }
    // a path nobody has, and one of theirs: the same answer
    for (ours, none) in [("/api/team-tools", "/api/other-things"), ("/api/team-tools/log", "/api/other-things/log"), ("/api/tokens/orders-app-qa/team_tools", "/api/tokens/orders-app-qa/other_thing")] {
        for method in ["GET", "POST"] {
            let body = json!({ "team_tools": "read" });
            let (x, y) = (a.owner.send(&a.s, method, ours, Some(&body)), a.owner.send(&a.s, method, none, Some(&body)));
            assert_eq!((x.0, x.1.to_string().replace(ours, "")), (y.0, y.1.to_string().replace(none, "")), "{} {}", method, ours);
        }
    }
    assert!(!a.owner.get(&a.s, "/api/auth").to_string().contains("team_tools"));
    for token in [&app, AGENT] {
        assert_eq!(of(&a.s, token), (0, 2));
        assert!(!names(&a.s, token).iter().any(|n| n == "find_tool" || n == "read_with_tool"));
        let (x, y) = (a.s.tool(token, "read_with_tool", json!({ "mcp": "acme-mongodb-qa", "tool": "find" })), a.s.tool(token, "no_such_tool", json!({ "mcp": "acme-mongodb-qa", "tool": "find" })));
        assert_eq!((x.0, x.1.to_string().replace("read_with_tool", "no_such_tool")), (y.0, y.1.to_string()));
    }
    assert_eq!((a.qa.asked().len(), a.prod.asked().len()), (0, 0), "and it calls nobody");
    // switching it on needs a sign-in, and an address needs the flag
    let o = command(&["serve", "--no-auth", "--team-tools", "--port", "1", "--dir", a.dir().to_str().unwrap()], &no_bucket()).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("sign"), "{:?}", o);
    assert!(!command(&["serve", "--team-tools-allow", "http://qa-read:3000", "--dir", a.dir().to_str().unwrap()], &no_bucket()).output().unwrap().status.success());
}

/// A server started without `--team-tools-allow`, one that names another port, and the server itself.
#[test]
fn an_address_of_your_own_is_called_only_when_the_server_names_it() {
    let mut a = Acme::up("allow");
    let add = |address: &str| json!({ "name": "inside", "address": address, "production": false, "how": "none", "login_reads": true });
    let port: u16 = a.qa.socket.port();
    for address in ["http://127.0.0.1:1".to_string(), format!("http://localhost:{}", port), format!("https://127.0.0.1:{}", port), "http://169.254.169.254".into(), "http://metadata.google.internal".into(), "https://10.0.0.1/mcp".into(), format!("http://127.0.0.1:{}/mcp", a.s.port), format!("https://localhost:{}/mcp", a.s.port)] {
        a.no("", add(&address));
    }
    assert!(a.qa.asked().is_empty());
    a.s.kill();
    a.s = Server::try_start(&a.dir(), &a.place, &["--team-tools"]).unwrap_or_else(|e| panic!("{}", e));
    a.owner = Browser::open(&a.s, TOKEN);
    a.no("", add(&a.qa.address()));
    assert!(a.qa.asked().is_empty(), "nothing was sent there");
    // never the cloud's own address, nor a path or a name alone: refused where the server starts
    for bad in ["http://169.254.169.254", "http://metadata.google.internal", "qa-read", "http://qa-read:3000/mcp", "ftp://qa-read:3000"] {
        let e = Server::try_start(&a.at.join("other"), &a.place, &["--team-tools", "--team-tools-allow", bad]).err();
        assert!(e.is_some(), "{}", bad);
    }
}
