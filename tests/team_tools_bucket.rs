//! The team's other tools on several servers with one bucket (`--bucket`, specs/2027-01-01-team-tools-open-source.md): one
//! list and one log for all of them, each call made once however often a save is tried again, and no key in the bucket.
#![cfg(all(unix, feature = "cli", feature = "bucket", feature = "team-tools"))]

#[path = "support/mcp.rs"]
mod mcp;
#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use mcp::{Mcp, Rules};
use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};
use support::{Act, StandIn};

const WORD: &str = "made-up-database-word";
const LOCK: &str = "made-up-lock-key-made-up-lock-key";

struct Team {
    at: PathBuf,
    b: StandIn,
    db: Mcp,
    srv: Vec<Server>,
    cookie: String,
}

impl Drop for Team {
    fn drop(&mut self) {
        self.srv.iter_mut().for_each(Server::kill);
        let _ = fs::remove_dir_all(&self.at);
    }
}

impl Team {
    fn up(tag: &str, servers: usize, lock: Option<&str>) -> Team {
        let (at, b) = (scratch(&format!("team-tools-bucket-{}", tag)), StandIn::start());
        let db = Mcp::here(Rules { key: Some(("authorization".into(), format!("Bearer {}", WORD))), ..Default::default() });
        restaurant(&at.join("0/hr"));
        let mut place = Place::of(&b);
        if let Some(l) = lock {
            place.env.push(("LOREFILE_LOCK_KEY".into(), l.into()));
        }
        let srv: Vec<Server> = (0..servers).map(|i| Server::try_start(&at.join(format!("{}/hr", i)), &place, &["--public-url", "https://hr.restaurant.test", "--team-tools", "--team-tools-allow", &db.address()]).unwrap_or_else(|e| panic!("{}", e))).collect();
        let (st, all) = srv[0].raw("GET", &format!("/?token={}", TOKEN), "", "");
        assert_eq!(st, 303, "{}", all);
        let cookie = all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).unwrap().split(';').next().unwrap().to_string();
        Team { at, b, db, srv, cookie }
    }

    fn owner(&self, n: usize, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        self.srv[n].http(method, path, &[("Cookie", &self.cookie), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana")], body)
    }

    fn ok(&self, n: usize, path: &str, body: Json) -> Json {
        let (st, j) = self.owner(n, "POST", &format!("/api/team-tools{}", path), Some(&body));
        assert_eq!(st, 200, "{}: {}", path, j);
        j
    }

    /// The database added on the first server, its `find` on, and an app key that may use it.
    fn adds(&self) -> String {
        self.ok(0, "", json!({ "name": "acme-mongodb", "address": self.db.address(), "production": false, "how": "key", "key": WORD, "login_reads": true }));
        let print = self.ok(0, "/entries/acme-mongodb/show", json!({ "tool": "find" }))["tool"]["print"].clone();
        self.ok(0, "/entries/acme-mongodb/on", json!({ "tool": "find", "print": print }));
        self.ok(0, "/keys", json!({ "name": "rota-app", "for": "A test", "production": false, "ends": "90d", "level": "propose", "every_space": true, "use": { "acme-mongodb": "read" } }))["made"]["token"].as_str().unwrap().to_string()
    }

    fn reads(&self, n: usize, token: &str) -> (String, bool) {
        let (st, j) = self.srv[n].tool(token, "read_with_tool", json!({ "mcp": "acme-mongodb", "tool": "find", "args": { "collection": "orders" } }));
        assert_eq!(st, 200, "{}", j);
        (j["result"]["content"][0]["text"].as_str().unwrap().to_string(), j["result"]["isError"] == true)
    }

    fn calls(&self) -> usize {
        self.db.methods().iter().filter(|m| m.starts_with("tools/call")).count()
    }

    /// An edit of a definition by the owner, which goes to the bucket before it is answered.
    fn saves(&self, n: usize, name: &str) -> u16 {
        self.owner(n, "POST", "/api/create", Some(&json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: One more thing.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name) }))).0
    }
}

/// One list on all the servers, read again at each call: given on one, it works on the other; taken away, it is gone there.
#[test]
fn every_server_has_the_same_list_and_the_same_log() {
    let t = Team::up("shared", 2, Some(LOCK));
    let token = t.adds();
    t.db.asked();
    for n in [1, 0, 1] {
        let (text, failed) = t.reads(n, &token);
        assert!(!failed && text.contains("212"), "{}", text);
    }
    assert_eq!(t.calls(), 3);
    t.ok(1, "/entries/acme-mongodb/stop", json!({ "stopped": true }));
    assert!(t.reads(0, &token).1, "stopped on one, it is stopped on the other at once");
    t.ok(0, "/entries/acme-mongodb/stop", json!({ "stopped": false }));
    t.ok(0, "/entries/acme-mongodb/take", json!({ "to": { "key": "rota-app" } }));
    assert_eq!(t.reads(1, &token), ("To this key, acme-mongodb isn't there.".into(), true));
    assert_eq!(t.calls(), 0);
    // the log: every server's, on each
    for n in 0..2 {
        let (_, log) = t.owner(n, "GET", "/api/team-tools/log", None);
        let calls: Vec<&Json> = log["lines"].as_array().unwrap().iter().filter(|l| l["did"].is_null()).collect();
        assert_eq!(calls.iter().map(|l| l["ended"].as_str().unwrap()).collect::<Vec<_>>(), ["refused", "refused", "went through", "went through", "went through"], "{}", log);
    }
}

/// While a save is tried again and again, and while others save: one request, one call. And a slow call holds nobody's save.
#[test]
fn a_call_is_made_once_and_holds_nobodys_save() {
    let t = Team::up("once", 2, Some(LOCK));
    let token = t.adds();
    t.db.asked();
    t.b.delay(Duration::from_millis(10));
    // each round: a call on one server, while both servers save a definition, and the bucket says to the first two swaps
    // that somebody else was quicker, so they are tried again
    for n in 0..4 {
        let left = AtomicUsize::new(2);
        t.b.rule(move |c| if c.write && c.file.ends_with("current.json") && left.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() { Act::Say(412) } else { Act::Do });
        let said = at_once(vec![
            Box::new(|| u16::from(t.reads(n % 2, &token).1)) as Box<dyn FnOnce() -> u16 + Send>,
            Box::new(|| t.saves(0, &format!("Left{}", n))),
            Box::new(|| t.saves(1, &format!("Right{}", n))),
        ]);
        assert_eq!(said, [0, 200, 200], "round {}", n);
        assert_eq!(t.calls(), 1, "round {}: one request, one call", n);
        assert!(t.b.reached(Act::Say(412)));
    }
    // a call that takes three seconds, and a save on the same server meanwhile
    t.b.delay(Duration::ZERO);
    t.db.set(|r| r.wait = Duration::from_secs(3));
    let begun = Instant::now();
    let took = at_once(vec![
        Box::new(|| { assert!(!t.reads(0, &token).1); begun.elapsed() }) as Box<dyn FnOnce() -> Duration + Send>,
        Box::new(|| { std::thread::sleep(Duration::from_millis(600)); assert_eq!(t.saves(0, "Meanwhile"), 200); begun.elapsed() }),
        Box::new(|| { std::thread::sleep(Duration::from_millis(600)); assert_eq!(t.owner(0, "GET", "/api/team-tools", None).0, 200); begun.elapsed() }),
    ]);
    assert!(took[0] >= Duration::from_secs(3) && took[1] < took[0] && took[2] < took[0], "{:?}", took);
    assert_eq!(t.calls(), 1);
    // the bucket is silent: no line in the log, so no call
    t.db.set(|r| r.wait = Duration::ZERO);
    t.b.rule(|_| Act::Cut);
    assert!(t.reads(1, &token).1);
    assert_eq!(t.calls(), 0);
    t.b.well();
    assert!(!t.reads(0, &token).1);
}

/// The calls of more than 90 days ago leave the bucket, all of them, on nobody's time; what the command line wrote beside it
/// is in the log that everybody reads.
#[test]
fn old_calls_go_and_the_command_lines_lines_come_in() {
    let mut t = Team::up("old", 2, Some(LOCK));
    t.adds();
    let (now, day) = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64, 86_400_000);
    let name = |at: u64, n: usize| format!("hr/team-tools-log/{:015}-old{}.json", 999_999_999_999_999 - at, n);
    for n in 0..1_100 {
        t.b.put(&name(now - 91 * day - n as u64, n), b"{}");
    }
    t.b.put(&name(now - 89 * day, 0), format!("{{\"at\":{},\"who\":\"Priya\",\"did\":\"kept\"}}", now - 89 * day).as_bytes());
    let old = |t: &Team| t.b.files().keys().filter(|n| n.contains("-old")).count();
    assert_eq!(old(&t), 1_101);
    // (each server looks as it starts, and every hour after)
    t.srv[1].kill();
    let (place, db) = (Place { env: vec![("LOREFILE_LOCK_KEY".into(), LOCK.into())].into_iter().chain(Place::of(&t.b).env).collect(), ..Place::of(&t.b) }, t.db.address());
    t.srv[1] = Server::try_start(&t.at.join("1/hr"), &place, &["--public-url", "https://hr.restaurant.test", "--team-tools", "--team-tools-allow", &db]).unwrap();
    wait_for("the old calls to go", || old(&t) == 1);
    let o = command(&["token", "replace", "rota-app", "--dir", t.srv[0].dir.to_str().unwrap()], &place).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // (the bucket takes none of the log for a while, and gives none: the line waits)
    t.b.rule(|c| if c.file.contains("team-tools-log") { Act::Say(503) } else { Act::Do });
    assert_ne!(t.owner(0, "GET", "/api/team-tools/log", None).0, 200);
    t.b.well();
    for n in 0..2 {
        let (_, log) = t.owner(n, "GET", "/api/team-tools/log", None);
        let did: Vec<&str> = log["lines"].as_array().unwrap().iter().filter_map(|l| l["did"].as_str()).collect();
        assert!(did[0].starts_with("replaced the key rota-app") && did.last() == Some(&"kept"), "{}: {:?}", n, did);
    }
}

/// Something the owner does that the bucket doesn't take: the log says it wasn't saved, and nobody is told of it as if it had
/// been.
#[test]
fn what_isnt_saved_is_no_event() {
    let mut t = Team::up("events", 1, Some(LOCK));
    t.adds();
    t.srv[0].kill();
    let (told, db) = (t.at.join("events.jsonl"), t.db.address());
    let place = Place { env: vec![("LOREFILE_LOCK_KEY".into(), LOCK.into())].into_iter().chain(Place::of(&t.b).env).collect(), ..Place::of(&t.b) };
    t.srv[0] = Server::try_start(&t.at.join("0/hr"), &place, &["--public-url", "https://hr.restaurant.test", "--team-tools", "--team-tools-allow", &db, "--events-log", told.to_str().unwrap()]).unwrap();
    t.b.rule(|c| if c.write && c.file.ends_with("current.json") { Act::Say(403) } else { Act::Do });
    for (path, body) in [("/api/team-tools/keys/rota-app/set", json!({ "calls": 7 })), ("/api/team-tools/keys/rota-app/replace", json!({ "now": true })), ("/api/team-tools/entries/acme-mongodb/stop", json!({ "stopped": true }))] {
        let (st, j) = t.owner(0, "POST", path, Some(&body));
        assert_ne!(st, 200, "{}: {}", path, j);
    }
    t.b.well();
    t.ok(0, "/keys/rota-app/set", json!({ "calls": 9 }));
    let (_, log) = t.owner(0, "GET", "/api/team-tools/log", None);
    let did: Vec<&str> = log["lines"].as_array().unwrap().iter().filter_map(|l| l["did"].as_str()).collect();
    for what in ["changed the key rota-app: 7 calls a minute", "replaced the key rota-app: the old one stopped at once", "stopped acme-mongodb"] {
        assert!(did.contains(&what) && did.contains(&format!("{}: that wasn't saved", what).as_str()), "{}: {:?}", what, did);
    }
    wait_for("the event", || fs::read_to_string(&told).unwrap_or_default().contains("9 calls a minute"));
    let told = fs::read_to_string(&told).unwrap();
    assert!(!["7 calls a minute", "replaced", "stopped", "wasn't saved"].iter().any(|w| told.contains(w)), "{}", told);
}

/// The log is many small files of the bucket: while it is read, nobody's save waits.
#[test]
fn reading_the_log_holds_nobodys_save() {
    let t = Team::up("log", 1, Some(LOCK));
    let token = t.adds();
    for _ in 0..3 {
        assert!(!t.reads(0, &token).1);
    }
    t.b.rule(|c| {
        if c.file.contains("team-tools-log/") && !c.write {
            std::thread::sleep(Duration::from_secs(3));
        }
        Act::Do
    });
    let begun = Instant::now();
    let took = at_once(vec![
        Box::new(|| { let (st, log) = t.owner(0, "GET", "/api/team-tools/log?who=key+x", None); assert_eq!(st, 200, "{}", log); begun.elapsed() }) as Box<dyn FnOnce() -> Duration + Send>,
        Box::new(|| { std::thread::sleep(Duration::from_millis(600)); assert_eq!(t.saves(0, "Meanwhile"), 200); begun.elapsed() }),
    ]);
    assert!(took[0] >= Duration::from_secs(3) && took[1] < Duration::from_secs(3), "{:?}", took);
}

/// The bucket holds the lists, the locked key and the log, and never the key, nor the key of the lock. Without one given to
/// the servers there is nothing to lock with, and a typed key is refused.
#[test]
fn no_key_reaches_the_bucket() {
    let t = Team::up("keys", 1, Some(LOCK));
    t.db.set(|r| r.result = json!({ "content": [{ "type": "text", "text": format!("you sent {}", WORD) }] }));
    let token = t.adds();
    let (text, _) = t.reads(0, &token);
    assert!(text.contains("you sent") && !text.contains(WORD), "{}", text);
    let files = t.b.files();
    let all: Vec<(&String, String)> = files.iter().map(|(n, b)| (n, String::from_utf8_lossy(b).into_owned())).collect();
    assert!(all.iter().any(|(_, f)| f.contains("acme-mongodb") && f.contains("sealed")), "the list is there");
    for (name, f) in &all {
        assert!(!f.contains(WORD) && !f.contains(LOCK) && !f.contains(&token) && !name.contains("lock.key"), "{}", name);
    }
    drop(t);

    let t = Team::up("no-lock", 1, None);
    let (st, j) = t.owner(0, "POST", "/api/team-tools", Some(&json!({ "name": "acme-mongodb", "address": t.db.address(), "production": false, "how": "key", "key": WORD, "login_reads": true })));
    assert!(st != 200 && j["error"].as_str().unwrap().contains("LOREFILE_LOCK_KEY"), "{} {}", st, j);
    assert!(!t.b.files().values().any(|f| String::from_utf8_lossy(f).contains(WORD)) && !t.srv[0].dir.join(".lorefile/lock.key").exists());
    assert!(t.db.asked().is_empty(), "nor was it sent anywhere");
}
