//! A team on several servers and one bucket (#108 with #110): Dana, Sam and Priya, each signed in as
//! themselves, each on a server of their own, with `--require-review`. Who may come in, who asked for a review
//! and what was decided are the bucket's, so they are the same on every server.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};
use support::{Act, StandIn};

/// Somebody's browser, which may land on any of the servers with its one cookie.
#[derive(Clone)]
struct Browser {
    cookie: String,
    /// The name typed into it: the owner's only.
    typed: &'static str,
}

impl Browser {
    fn open(srv: &Server, token: &str, typed: &'static str) -> Result<Browser, String> {
        let (st, all) = srv.raw("GET", &format!("/?token={}", token), "", "");
        let set = all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).map(|c| c.split(';').next().unwrap().to_string());
        set.filter(|_| st == 303).map(|cookie| Browser { cookie, typed }).ok_or(all)
    }

    fn send(&self, srv: &Server, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str()), ("X-Lorefile", "page")];
        if !self.typed.is_empty() {
            h.push(("X-Lorefile-Me", self.typed));
        }
        srv.http(method, path, &h, body)
    }

    fn get(&self, srv: &Server, path: &str) -> (u16, Json) {
        self.send(srv, "GET", path, None)
    }

    fn post(&self, srv: &Server, path: &str, body: Json) -> (u16, Json) {
        self.send(srv, "POST", path, Some(&body))
    }

    fn ok(&self, srv: &Server, path: &str, body: Json) -> Json {
        let (st, j) = self.post(srv, path, body);
        assert_eq!(st, 200, "{}: {}", path, j);
        j
    }

    /// One more entity on their own draft.
    fn make(&self, srv: &Server, name: &str) -> (u16, Json) {
        self.post(srv, "/api/create", json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: One more thing.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name) }))
    }

    /// The same, and a review asked for it.
    fn ask(&self, srv: &Server, name: &str) -> (u16, Json) {
        let (st, j) = self.make(srv, name);
        if st != 200 { (st, j) } else { self.post(srv, "/api/draft/ask", json!({ "says": "have a look" })) }
    }

    /// The draft as this person sees it waiting, once this server knows of it.
    fn review(&self, srv: &Server, id: &str) -> Json {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let (st, j) = self.get(srv, &format!("/api/proposals/{}/review", id));
            if st == 200 || Instant::now() > until {
                assert_eq!(st, 200, "{}", j);
                return j;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn accept(&self, srv: &Server, id: &str, seen: &Json) -> (u16, Json) {
        self.post(srv, "/api/proposals/accept", json!({ "id": id, "seen": seen }))
    }
}

struct Team {
    dana: Browser,
    sam: Browser,
    priya: Browser,
    sams_link: String,
}

const REVIEW: [&str; 3] = ["--require-review", "--public-url", "https://hr.restaurant.test"];

fn three(s: &Path, place: &Place) -> Vec<Server> {
    restaurant(&s.join("0/hr"));
    (0..3).map(|i| Server::try_start(&s.join(format!("{}/hr", i)), place, &REVIEW).unwrap_or_else(|e| panic!("{}", e))).collect()
}

/// Dana adds the two on her server; each opens their link on another one, at once.
fn team(srv: &[Server]) -> Team {
    let dana = Browser::open(&srv[0], TOKEN, "Dana").unwrap();
    let add = |name: &str| dana.ok(&srv[0], "/api/team", json!({ "name": name }))["added"]["token"].as_str().unwrap().to_string();
    let (s, p) = (add("Sam"), add("Priya"));
    let open = |srv: &Server, link: &str| {
        std::thread::sleep(Duration::from_millis(250));
        Browser::open(srv, link, "").unwrap_or_else(|e| panic!("{}", e))
    };
    Team { sam: open(&srv[1], &s), priya: open(&srv[2], &p), dana, sams_link: s }
}

fn now(b: &StandIn) -> Json {
    serde_json::from_slice(&b.files()["hr/current.json"]).unwrap()
}

/// A file kept beside the history, as the bucket has it.
fn kept(b: &StandIn, at: &str) -> Json {
    now(b)["files"][at].as_str().map(|f| serde_json::from_slice(&b.files()[&format!("hr/{}", f)]).unwrap()).unwrap_or(Json::Null)
}

fn waiting(b: &StandIn) -> Vec<(String, bool)> {
    let files = now(b)["files"].clone();
    files.as_object().unwrap().keys().filter(|f| f.starts_with("draft-reviews/")).map(|f| kept(b, f)).map(|a| (a["draft"].as_str().unwrap().to_string(), !a["not_now"].is_null())).collect()
}

#[test]
fn edit_ask_accept_and_not_now_on_three_servers() {
    let (b, s) = (StandIn::start(), scratch("team-flow"));
    let place = Place::of(&b);
    let srv = three(&s, &place);
    let t = team(&srv);
    // one browser is signed in on all of them, as itself, whatever port each is on
    for x in &srv {
        assert_eq!(t.sam.get(x, "/api/auth").1["me"], "Sam");
        assert_eq!(t.dana.get(x, "/api/auth").1["owner"], true);
    }

    // Sam asks on one server, Priya accepts on another, and the third has it
    let (st, j) = t.sam.ask(&srv[1], "Rota");
    assert_eq!(st, 200, "{}", j);
    assert_eq!(waiting(&b), [("sam".to_string(), false)]);
    let seen = t.priya.review(&srv[2], "draft-sam")["fingerprint"].clone();
    let (st, j) = t.sam.accept(&srv[0], "draft-sam", &seen);
    assert_eq!(st, 403, "not Sam's own, on any server: {}", j);
    let (st, j) = t.sam.post(&srv[1], "/api/draft/publish", json!({}));
    assert!(st == 403 && j["review_required"] == true, "{} {}", st, j);
    let (st, j) = t.priya.accept(&srv[2], "draft-sam", &seen);
    assert_eq!(st, 200, "{}", j);
    let at = now(&b);
    assert!(at["branches"].get("drafts/sam").is_none() && waiting(&b).is_empty(), "main, the draft and the list moved in the one save: {}", at);
    assert!(srv[0].entities().contains("Rota"));
    let top = git(&srv[0].space(), &["log", "-1", "--format=%an|%cn", "--", "types/rota.yaml"]);
    assert!(top.starts_with("Sam") && git(&srv[0].space(), &["log", "-1", "--format=%cn%b"]).contains("Priya"), "History names both: {}", top);

    // Dana gives the next one back on her server, and Sam reads why on his
    assert_eq!(t.sam.ask(&srv[1], "Tips").0, 200);
    t.dana.review(&srv[0], "draft-sam");
    t.dana.ok(&srv[0], "/api/proposals/dismiss", json!({ "id": "draft-sam", "why": "we share them" }));
    assert_eq!(waiting(&b), [("sam".to_string(), true)]);
    assert!(now(&b)["branches"].get("drafts/sam").is_some(), "the draft is Sam's still");
    std::thread::sleep(Duration::from_millis(2100));
    assert!(t.sam.get(&srv[1], "/api/proposals").1.to_string().contains("we share them"));
    t.sam.ok(&srv[1], "/api/draft/discard", json!({}));

    // Accept on one server against Not now on another: main, the draft's branch and the list always agree
    let mut accepted = 0;
    b.delay(Duration::from_millis(10));
    for n in 0..6 {
        let name = format!("Thing{}", n);
        let (st, j) = t.sam.ask(&srv[1], &name);
        assert_eq!(st, 200, "{}", j);
        let seen = t.priya.review(&srv[2], "draft-sam")["fingerprint"].clone();
        if n % 2 == 0 {
            t.dana.review(&srv[0], "draft-sam");
        }
        let go = std::sync::Barrier::new(2);
        let said = at_once(vec![
            Box::new(|| { go.wait(); t.priya.accept(&srv[2], "draft-sam", &seen).0 }) as Box<dyn FnOnce() -> u16 + Send>,
            Box::new(|| { go.wait(); t.dana.post(&srv[0], "/api/proposals/dismiss", json!({ "id": "draft-sam", "why": "no" })).0 }),
        ]);
        let draft = now(&b)["branches"].get("drafts/sam").is_some();
        let in_main = srv[1].entities().contains(&name);
        // Not now and then Accept is two decisions, and the later one counts: both may be told yes, in that order
        match said[..] {
            [200, _] => assert_eq!((in_main, draft, waiting(&b).len()), (true, false, 0), "round {}: {:?}", n, said),
            [_, 200] => assert_eq!((in_main, draft, waiting(&b)), (false, true, vec![("sam".to_string(), true)]), "round {}: {:?}", n, said),
            _ => panic!("round {}: neither went in: {:?}", n, said),
        }
        accepted += usize::from(in_main);
        if draft {
            t.sam.ok(&srv[1], "/api/draft/discard", json!({}));
        }
        assert!(waiting(&b).is_empty(), "nothing decided waits again");
    }
    println!("accepted {} of 6", accepted);
    srv.iter().for_each(|x| whole(&x.space()));
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_person_removed_on_one_server_is_gone_from_all() {
    let (b, s) = (StandIn::start(), scratch("team-gone"));
    let place = Place::of(&b);
    let srv = three(&s, &place);
    let t = team(&srv);
    // Sam works on the second server: an AI app's token, an app that signed in, a draft, and a suggestion
    let app = t.sam.ok(&srv[1], "/api/tokens", json!({ "app": "Claude", "level": "propose" }));
    let token = app.to_string().split("lft_").nth(1).map(|r| format!("lft_{}", r.split('"').next().unwrap())).unwrap_or_else(|| panic!("{}", app));
    let access = allow(&srv[1], &t.sam.cookie);
    let ask = |x: &Server, bearer: &str| x.raw("POST", "/mcp", &format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n", bearer), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).0;
    assert_eq!(t.sam.ask(&srv[1], "Rota").0, 200);
    for x in &srv {
        assert_eq!((ask(x, &token), ask(x, &access), t.sam.get(x, "/api/draft").0), (200, 200, 200), "Sam and Sam's apps, on every server");
    }
    // when each was last here is kept too, and the later time counts
    assert_eq!(t.priya.get(&srv[2], "/api/draft").0, 200);
    srv.iter().for_each(|x| drop(x.entities()));
    assert!(kept(&b, "team-seen.json").as_object().is_some_and(|o| o.len() == 2), "{}", kept(&b, "team-seen.json"));

    // Sam begins to send a change to his server, slowly; he is let in, and then removed on Dana's
    let change = json!({ "op": "set_type_description", "type": "Customer", "text": "Sam was quick." }).to_string();
    let (first, rest) = change.split_at(20);
    let mut slow = TcpStream::connect(("127.0.0.1", srv[1].port)).unwrap();
    write!(slow, "POST /api/patch HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: page\r\nCookie: {}\r\nContent-Length: {}\r\n\r\n{}", srv[1].port, t.sam.cookie, change.len(), first).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    t.dana.ok(&srv[0], "/api/team/Sam/remove", json!({}));
    // nothing of Sam's is saved from that moment on, on any server: a save asks the bucket first
    let was = now(&b);
    let mut said = String::new();
    slow.write_all(rest.as_bytes()).and_then(|_| slow.read_to_string(&mut said)).unwrap();
    assert!(said.starts_with("HTTP/1.1 401"), "{}", said);
    let (st, _) = t.sam.post(&srv[1], "/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "Sam was here." }));
    assert_eq!(st, 401);
    assert_eq!(srv[2].tool(&token, "propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "x" })).0, 401);
    assert_eq!(now(&b), was, "nothing was saved");
    // nobody signs in with the old link, at once
    for x in &srv {
        assert!(Browser::open(x, &t.sams_link, "").is_err());
    }
    // and reading ends with the next look, at most two seconds later
    std::thread::sleep(Duration::from_millis(2100));
    for x in &srv {
        assert_eq!((ask(x, &token), ask(x, &access), t.sam.get(x, "/api/draft").0), (401, 401, 401));
        assert_eq!(t.priya.get(x, "/api/draft").0, 200, "Priya stays");
    }
    // "last here", saved by a server a moment later, brings nobody back; nor does a server that was away
    // with an old list of its own, or one that starts anew
    fs::write(srv[1].dir.join(".lorefile/team-seen.json"), json!({ "x": "2026-12-10T10:00:00Z" }).to_string()).unwrap();
    srv[1].entities();
    let names = |j: &Json| j["people"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&kept(&b, "team.json")), ["Priya"]);
    assert!(kept(&b, "team-seen.json").get("x").is_some());
    let old = s.join("old/hr");
    fs::create_dir_all(old.join(".lorefile")).unwrap();
    fs::write(old.join(".lorefile/team.json"), json!({ "version": 1, "people": [{ "id": "1", "name": "Sam", "hash": format!("sha256:{}", "0".repeat(64)), "created": "2026-12-10T10:00:00Z" }] }).to_string()).unwrap();
    // (somebody the bucket never heard of is named, and let in by nobody)
    let said = Server::try_start(&old, &place, &REVIEW).err().expect("it started");
    assert!(said.contains("something that belongs to one (team.json)") && said.contains("give --dir an empty folder"), "{}", said);
    let back = Server::try_start(&s.join("new/hr"), &place, &REVIEW).unwrap_or_else(|e| panic!("{}", e));
    assert_eq!(names(&t.dana.get(&back, "/api/team").1), ["Priya"]);
    assert_eq!(names(&kept(&b, "team.json")), ["Priya"]);
    assert_eq!(ask(&back, &token), 401);
    // Sam's draft stays, and Priya can still take it
    let seen = t.priya.review(&back, "draft-sam")["fingerprint"].clone();
    let (st, j) = t.priya.accept(&back, "draft-sam", &seen);
    assert_eq!(st, 200, "{}", j);
    assert!(srv[1].entities().contains("Rota"));
    // the login token, the agent token and people's own tokens are nowhere in the bucket
    for (name, bytes) in b.files() {
        let text = String::from_utf8_lossy(&bytes);
        assert!(![TOKEN, AGENT, "lfp_", "lft_", "lfa_", "lfr_"].iter().any(|secret| text.contains(secret)), "{}", name);
    }
    let _ = fs::remove_dir_all(&s);
}

/// `lorefile team remove` in a terminal while somebody's save waits for the bucket and can't go in: "Removed"
/// is said once Sam is, and Sam stays removed. The same for a token.
#[test]
fn removed_in_a_terminal_during_a_save_stays_removed() {
    let (b, s) = (StandIn::start(), scratch("team-terminal"));
    let place = Place::of(&b);
    let srv = three(&s, &place);
    let t = team(&srv);
    let sam = Browser::open(&srv[0], &t.sams_link, "").unwrap_or_else(|e| panic!("{}", e));
    token(&srv[0].dir, "claude", &place);
    srv[0].entities();
    assert_eq!(t.dana.make(&srv[0], "Shift").0, 200);
    b.rule(|c| if c.write { Act::Hang } else { Act::Do });
    let run = |args: &[&str]| {
        let o = command(args, &place).args(["--dir", srv[0].dir.to_str().unwrap()]).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    std::thread::scope(|x| {
        let save = x.spawn(|| t.dana.post(&srv[0], "/api/team", json!({ "name": "Zoe" })));
        wait_for("the save", || b.reached(Act::Hang));
        let more = [x.spawn(|| run(&["team", "remove", "Sam"])), x.spawn(|| run(&["token", "revoke", "claude"])), x.spawn(|| run(&["token", "add", "till", "--level", "propose"]))];
        assert_eq!(save.join().unwrap().0, 503, "Zoe was not added");
        for m in more {
            let (ok, said) = m.join().unwrap();
            assert!(ok, "{}", said);
        }
    });
    b.well();
    assert_eq!(sam.get(&srv[0], "/api/draft").0, 401, "from the next request on");
    srv.iter().for_each(|x| drop(x.entities()));
    srv.iter().for_each(|x| drop(x.entities()));
    let names = |j: &Json, of: &str| j[of].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!((names(&kept(&b, "team.json"), "people"), names(&kept(&b, "tokens.json"), "tokens")), (vec!["Priya".to_string()], vec!["till".to_string()]));
    for x in &srv {
        assert_eq!(names(&t.dana.get(x, "/api/team").1, "people"), ["Priya"]);
        assert!(Browser::open(x, &t.sams_link, "").is_err());
    }
    let _ = fs::remove_dir_all(&s);
}

/// Zoe is added in a terminal; the server brings that to the bucket and is killed before it hears that it went
/// in. Removed in the terminal before the next start, she stays removed, or the terminal says she isn't.
#[test]
fn removed_in_a_terminal_while_the_server_is_dead_stays_removed() {
    let (b, s) = (StandIn::start(), scratch("team-dead"));
    let place = Place::of(&b);
    restaurant(&s.join("a/hr"));
    let mut a = Server::start(&s.join("a/hr"), &place);
    a.entities();
    let run = |op: &str| {
        let o = command(&["team", op, "Zoe", "--dir", s.join("a/hr").to_str().unwrap()], &place).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    b.rule(|c| if c.write && c.file.ends_with("current.json") { Act::DoAndHang } else { Act::Do });
    assert!(run("add").0);
    std::thread::scope(|x| {
        x.spawn(|| {
            wait_for("the swap", || {
                let _ = TcpStream::connect(("127.0.0.1", a.port)).and_then(|mut c| write!(c, "GET /api/summary HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\r\n", TOKEN));
                std::thread::sleep(Duration::from_millis(100));
                b.reached(Act::DoAndHang)
            });
        });
    });
    a.kill();
    b.well();
    assert!(kept(&b, "team.json").to_string().contains("Zoe"));
    let (removed, said) = run("remove");
    let a = Server::start(&s.join("a/hr"), &place);
    a.entities();
    if !removed {
        assert!(said.contains("nothing was changed") && kept(&b, "team.json").to_string().contains("Zoe"), "{}", said);
        assert!(run("remove").0);
        a.entities();
    }
    assert!(!kept(&b, "team.json").to_string().contains("Zoe"), "she is back");
    assert!(!fs::read_to_string(a.dir.join(".lorefile/team.json")).unwrap().contains("Zoe"), "she is back");
    let _ = fs::remove_dir_all(&s);
}

/// A server that can't take what is new (somebody edited a file there by hand) still lets nobody in who was
/// removed. One that can't ask the bucket lets those read who are in, and signs in nobody but the owner.
#[test]
fn a_server_that_is_stuck_or_cut_off_lets_in_nobody_who_was_removed() {
    let (b, s) = (StandIn::start(), scratch("team-stuck"));
    let place = Place::of(&b);
    let srv = three(&s, &place);
    let t = team(&srv);
    let app = t.sam.ok(&srv[1], "/api/tokens", json!({ "app": "Claude", "level": "propose" }));
    let token = app.to_string().split("lft_").nth(1).map(|r| format!("lft_{}", r.split('"').next().unwrap())).unwrap();
    let asks = |x: &Server| x.tool(&token, "summary", json!({})).0;
    fs::write(srv[1].space().join("glossary.yaml"), "terms: [] # by hand\n").unwrap();
    assert_eq!(asks(&srv[1]), 200);
    // a stranger who can write to the bucket would be named in each server's log
    let log = |i: usize| fs::read_to_string(srv[i].dir.with_extension("log")).unwrap();
    assert!(log(2).contains("Team    Sam") && log(2).contains("can sign in to the page now") && !log(0).contains("can sign in to the page now"), "{}", log(2));
    t.dana.ok(&srv[0], "/api/team/Sam/remove", json!({}));
    assert!(Browser::open(&srv[1], &t.sams_link, "").is_err(), "no new sign-in, at once");
    std::thread::sleep(Duration::from_millis(2100));
    t.priya.get(&srv[1], "/api/draft");
    assert_eq!((t.sam.get(&srv[1], "/api/draft").0, asks(&srv[1])), (401, 401), "and no reading, two seconds later");
    assert!(t.priya.get(&srv[1], "/api/storage").1["problem"].as_str().unwrap().contains("glossary.yaml was changed"));
    assert!(fs::read_to_string(srv[1].space().join("glossary.yaml")).unwrap().contains("by hand"));

    // the bucket is gone: Priya, who is in, reads; her link signs in no other browser, and says why
    let link = t.dana.ok(&srv[0], "/api/team", json!({ "name": "Zoe" }))["added"]["token"].as_str().unwrap().to_string();
    assert!(Browser::open(&srv[2], &link, "").is_ok());
    b.rule(|_| Act::Cut);
    assert_eq!(t.priya.get(&srv[2], "/api/draft").0, 200);
    for x in [&srv[2], &srv[0]] {
        let said = Browser::open(x, &link, "").err().expect("signed in on a list that may be old");
        assert!(said.contains("reach the bucket its space is kept in") && said.starts_with("HTTP/1.1 401"), "{}", said);
        let (st, j) = x.http("POST", "/api/login", &[], Some(&json!({ "token": link })));
        assert!(st == 401 && j["error"].as_str().unwrap().contains("whether you are still on the team"), "{} {}", st, j);
    }
    assert!(Browser::open(&srv[2], TOKEN, "Dana").is_ok(), "the owner's token is the server's own");
    b.well();
    wait_for("the bucket is back", || Browser::open(&srv[2], &link, "").is_ok());
    let _ = fs::remove_dir_all(&s);
}

/// Each of the three makes twenty changes and has each accepted by the next one, all at the same time. Whatever
/// was said to be accepted is in main, once, with its author and the one who accepted it.
#[test]
fn sixty_quick_changes_with_a_review_each() {
    let (b, s) = (StandIn::start(), scratch("team-sixty"));
    b.delay(Duration::from_millis(5));
    let srv = three(&s, &Place::of(&b));
    let t = team(&srv);
    // Dana works as a person too: the owner's own draft is for somebody else to accept
    let who = [("dana", &t.dana), ("sam", &t.sam), ("priya", &t.priya)];
    let go = std::sync::Barrier::new(3);
    let done = at_once((0..3).map(|i| {
        let (srv, go) = (&srv, &go);
        Box::new(move || {
            go.wait();
            let ((id, me), (_, next), x) = (who[i], who[(i + 1) % 3], &srv[i]);
            (0..20).map(|n| {
                // each is pressed again when others were faster
                let name = format!("{}Thing{}", ["Dana", "Sam", "Priya"][i], n);
                in_the_end(&name, || me.make(x, &name));
                in_the_end(&name, || me.post(x, "/api/draft/ask", json!({ "says": "have a look" })));
                let draft = format!("draft-{}", id);
                let seen = next.review(x, &draft)["fingerprint"].clone();
                in_the_end(&name, || next.accept(x, &draft, &seen));
                name
            }).collect::<Vec<_>>()
        }) as Box<dyn FnOnce() -> Vec<String> + Send>
    }).collect());
    let said: BTreeSet<String> = done.into_iter().flatten().collect();
    assert_eq!(said.len(), 60);
    for x in &srv {
        let here = x.entities();
        assert!(said.is_subset(&here), "accepted and not in main: {:?}", said.difference(&here).collect::<Vec<_>>());
        whole(&x.space());
    }
    assert!(srv.iter().all(|x| git(&x.space(), &["rev-parse", "main"]) == git(&srv[0].space(), &["rev-parse", "main"])));
    for (id, _) in who {
        assert!(!waiting(&b).iter().any(|(d, _)| d == id), "{}'s last one was accepted and waits still", id);
    }
    let _ = fs::remove_dir_all(&s);
}
