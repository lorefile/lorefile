//! A space kept in a Google Cloud Storage bucket (#110), end to end: the real program, several servers,
//! one bucket. The bucket is a stand-in on this computer (tests/support/bucket.rs), which can be slow,
//! silent or gone. The last test is the same on a real bucket, when `LOREFILE_TEST_BUCKET` names one.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use support::{Act, StandIn};

const TOKEN: &str = "the-login-token-of-this-test-of-a-bucket";
const AGENT: &str = "the-agent-token-of-this-test";
const ADDRESS: &str = "gs://restaurant/hr";

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-bucket-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(e.file_name())); } else { fs::copy(e.path(), dst.join(e.file_name())).unwrap(); }
    }
}

/// The restaurant's space, with rows and a private definition, and no history yet.
fn restaurant(dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), dir);
    let _ = fs::remove_dir_all(dir.join("templates"));
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: golden handshake\n    means: Customer\n    description: The words for a manager who leaves.\n").unwrap();
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/wages.csv"), "name,wage\nthe-rows-stay-here,12\n").unwrap();
}

/// Where the servers of a test keep the space.
#[derive(Clone)]
struct Place {
    address: String,
    env: Vec<(String, String)>,
}

impl Place {
    fn of(b: &StandIn) -> Place {
        Place { address: ADDRESS.into(), env: vec![("STORAGE_EMULATOR_HOST".into(), b.url.clone())] }
    }
}

struct Server {
    child: Child,
    port: u16,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

fn command(args: &[&str], place: &Place) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("LOREFILE_TOKEN", TOKEN).env("LOREFILE_AGENT_TOKEN", AGENT).envs(place.env.iter().cloned());
    c
}

impl Server {
    /// A server on this folder and the bucket, once it answers; or what it said when it would not start.
    fn try_start(dir: &Path, place: &Place, extra: &[&str]) -> Result<Server, String> {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let said = dir.with_extension("log");
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        let out = fs::OpenOptions::new().create(true).append(true).open(&said).unwrap();
        let mut child = command(&["serve", "--dir", dir.to_str().unwrap(), "--bucket", &place.address, "--port", &port.to_string(), "--no-examples", "--allow-edit"], place).args(extra).stdout(Stdio::null()).stderr(out).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Ok(Server { child, port, dir: dir.to_path_buf() });
            }
            if child.try_wait().unwrap().is_some() || Instant::now() > until {
                let _ = child.kill();
                return Err(fs::read_to_string(&said).unwrap_or_default());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn start(dir: &Path, place: &Place) -> Server {
        Server::try_start(dir, place, &[]).unwrap_or_else(|e| panic!("{}", e))
    }

    /// As a computer that loses its power: no goodbye.
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn http(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
        let Ok(mut s) = TcpStream::connect(("127.0.0.1", self.port)) else { return (0, Json::Null) };
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let text = body.map(|b| b.to_string()).unwrap_or_default();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\n", method, path, self.port, text.len());
        for (k, v) in headers {
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        let mut raw = Vec::new();
        let _ = s.write_all(format!("{}\r\n{}", req, text).as_bytes()).and_then(|_| s.read_to_end(&mut raw));
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
        let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
        let text = if chunked { dechunk(rest) } else { rest.to_string() };
        (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), serde_json::from_str(&text).unwrap_or(Json::String(text)))
    }

    /// A request that came through the public address: the status, and the whole answer.
    fn raw(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        s.write_all(format!("{} {} HTTP/1.1\r\nConnection: close\r\n{}{}Content-Length: {}\r\n\r\n{}", method, path, PUBLIC, headers, body.len(), body).as_bytes()).unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw);
        let raw = String::from_utf8_lossy(&raw).into_owned();
        (raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), raw)
    }

    fn cookie(&self) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", TOKEN, self.port).as_bytes()).unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        raw.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).and_then(|c| c.split(';').next()).unwrap_or_else(|| panic!("{}", raw)).to_string()
    }

    /// A write from the page, as this person.
    fn page(&self, path: &str, who: &str, body: Json) -> (u16, Json) {
        self.http("POST", path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who), ("Cookie", &self.cookie())], Some(&body))
    }

    fn get(&self, path: &str, who: &str) -> Json {
        let (s, j) = self.http("GET", path, &[("X-Lorefile-Me", who), ("Cookie", &self.cookie())], None);
        assert_eq!(s, 200, "{} {}", path, j);
        j
    }

    fn tool(&self, bearer: &str, name: &str, args: Json) -> (u16, Json) {
        self.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", bearer))], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })))
    }

    /// A suggestion that waits, from an AI app with this named token.
    fn suggest(&self, token: &str, word: &str) -> String {
        let (s, r) = self.tool(token, "propose_patch", json!({ "op": "add_term", "term": word, "means": "Customer", "description": "A guest.", "reason": "They say it." }));
        assert_eq!(s, 200, "{}", r);
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
        serde_json::from_str::<Json>(&text).ok().and_then(|j| j["queued"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("not queued: {}", text))
    }

    /// One more entity of `who`'s own, on their draft.
    fn draft(&self, who: &str, name: &str) -> (u16, Json) {
        self.page("/api/create", who, json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: Made by {}.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name, who) }))
    }

    /// The same, and published. Whether the server said so.
    fn publish(&self, who: &str, name: &str) -> bool {
        let (s, j) = self.draft(who, name);
        if s != 200 {
            assert!(j["written"] != true, "{}", j);
            println!("{}: the draft was refused ({}): {}", name, s, j["error"]);
            return false;
        }
        let (s, j) = self.page("/api/draft/publish", who, json!({}));
        if s != 200 {
            println!("{}: Publish was refused ({}): {}", name, s, j["error"]);
        }
        assert_eq!(s == 200, j["written"] == true, "{} {}", s, j);
        s == 200
    }

    /// The entities on `main` here, as an AI app reads them, once this server had time to look.
    fn entities(&self) -> BTreeSet<String> {
        std::thread::sleep(Duration::from_millis(2100));
        self.http("GET", "/healthz", &[], None);
        let (s, j) = self.http("GET", "/api/list?kind=entity&limit=500", &[("Authorization", &format!("Bearer {}", AGENT))], None);
        assert_eq!(s, 200, "{}", j);
        ["rows", "items", "entities"].iter().find_map(|k| j[*k].as_array()).unwrap_or_else(|| panic!("{}", j)).iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect()
    }

    fn card(&self, id: &str) -> Json {
        serde_json::from_str(&fs::read_to_string(self.dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap()
    }
}

fn dechunk(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// A named token whose suggestions wait, made in a terminal on the server's folder.
fn token(dir: &Path, name: &str, place: &Place) -> String {
    let o = command(&["token", "add", name, "--level", "propose", "--json", "--dir", dir.to_str().unwrap()], place).output().unwrap();
    serde_json::from_slice::<Json>(&o.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&o.stderr)))["token"].as_str().unwrap().to_string()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Nothing is missing from the folder's history.
fn whole(dir: &Path) {
    let o = Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(dir).args(["fsck", "--full", "--no-dangling"]).output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

fn at_once<T: Send>(f: Vec<Box<dyn FnOnce() -> T + Send + '_>>) -> Vec<T> {
    std::thread::scope(|s| {
        let all: Vec<_> = f.into_iter().map(|f| s.spawn(f)).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

// -------------------------------------------------------------------------------------------------
// "Done when", each as it is run on the stand-in and on a real bucket
// -------------------------------------------------------------------------------------------------

/// The server and its disk are gone; a new one on the same bucket has everything.
fn a_new_server_has_everything(s: &Path, place: &Place) {
    let dir = s.join("hr");
    restaurant(&dir);
    let mut a = Server::start(&dir, place);
    let claude = token(&dir, "claude", place);
    assert!(a.publish("Dana", "Shift"));
    assert!(a.publish("Dana", "Mistake"));
    let log = a.get("/api/git/log", "Dana");
    let (st, j) = a.page("/api/git/undo", "Dana", json!({ "hash": log["commits"][0]["hash"] }));
    assert_eq!(st, 200, "{}", j);
    assert_eq!(a.draft("Sam", "Rota").0, 200);
    let (waits, taken) = (a.suggest(&claude, "patron"), a.suggest(&claude, "diner"));
    let seen = a.get(&format!("/api/proposals/{}/review", taken), "Priya")["fingerprint"].clone();
    let (st, j) = a.page("/api/proposals/accept", "Priya", json!({ "id": taken, "seen": seen }));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = a.page("/api/edit", "Dana", json!({ "file": "private/rates.yaml", "content": "terms:\n  - term: night rate\n    means: Customer\n" }));
    assert_eq!(st, 200, "{}", j);
    // Dana signs out everywhere: a copy of her cookie stays worthless on the next server too
    let old = a.cookie();
    let (st, _) = a.http("POST", "/api/logout", &[("Cookie", &old)], Some(&json!({})));
    assert_eq!(st, 200);
    let shown = |s: &Server| (s.get("/api/git/log", "Dana")["commits"].clone(), s.get("/api/activity", "Dana"), s.get("/api/draft", "Sam")["draft"]["files"].clone(), s.get("/api/git/branches", "Dana")["branches"].as_array().unwrap().iter().map(|b| (b["name"].clone(), b["state"].clone())).collect::<Vec<_>>());
    let (before, refs) = (shown(&a), git(&dir, &["for-each-ref", "refs/heads"]));
    a.kill();
    fs::remove_dir_all(&dir).unwrap();

    let b = Server::start(&s.join("other/hr"), place);
    let ago = |mut v: (Json, Json, Json, Vec<(Json, Json)>)| {
        for c in v.0.as_array_mut().into_iter().flatten() {
            c.as_object_mut().unwrap().retain(|k, _| !k.contains("ago"));
        }
        v
    };
    assert_eq!(ago(shown(&b)), ago(before), "History, the activity log, Sam's draft and the branches");
    assert_eq!(git(&b.dir, &["for-each-ref", "refs/heads"]), refs, "every branch at the same commit");
    whole(&b.dir);
    assert_eq!(git(&b.dir, &["status", "--porcelain"]), "");
    let here = b.entities();
    assert!(here.contains("Shift") && !here.contains("Mistake") && !here.contains("Rota"), "{:?}", here);
    assert_eq!((b.card(&waits)["status"].clone(), b.card(&taken)["status"].clone()), (json!("pending"), json!("accepted")));
    assert!(fs::read_to_string(b.dir.join("private/rates.yaml")).unwrap().contains("night rate"));
    assert!(fs::read_to_string(b.dir.join("glossary.yaml")).unwrap().contains("diner"));
    assert_eq!(b.http("GET", "/api/summary", &[("Cookie", &old)], None).0, 401, "a cookie from before the Sign out");
    // people's access: the AI app's token still works, and the person goes on where they were
    let more = b.suggest(&claude, "regular");
    assert_eq!(b.card(&more)["status"], "pending");
    let (st, j) = b.page("/api/draft/publish", "Sam", json!({}));
    assert_eq!(st, 200, "{}", j);
    assert!(b.entities().contains("Rota"));
    let said = b.get("/api/storage", "Sam");
    assert_eq!((said["bucket"].as_str(), said["last_save"]["by"].as_str(), &said["problem"]), (Some(place.address.as_str()), Some("Sam"), &Json::Null), "{}", said);
    assert!(!b.dir.join("data").exists(), "the rows are nobody's but the first server's");
}

/// Three people on three servers publish at the same moment, `times` each. What was said to be published is
/// in `main`, everywhere, once.
fn three_people_publish_at_once(s: &Path, place: &Place, times: usize) {
    restaurant(&s.join("0/hr"));
    let servers: Vec<Server> = (0..3).map(|i| Server::start(&s.join(format!("{}/hr", i)), place)).collect();
    let go = std::sync::Barrier::new(3);
    let done = at_once(servers.iter().zip(["Dana", "Sam", "Priya"]).map(|(srv, who)| {
        let go = &go;
        Box::new(move || {
            go.wait();
            (0..times).map(|n| format!("{}Thing{}", who, n)).map(|name| (srv.publish(who, &name), name)).collect::<Vec<_>>()
        }) as Box<dyn FnOnce() -> Vec<(bool, String)> + Send>
    }).collect());
    let all: Vec<(bool, String)> = done.into_iter().flatten().collect();
    let said: BTreeSet<String> = all.iter().filter(|(ok, _)| *ok).map(|(_, n)| n.clone()).collect();
    println!("{} of {} published", said.len(), all.len());
    assert!(times > 1 || said.len() == 3, "nobody is turned away when three publish at once: {:?}", all);
    assert!(said.len() * 10 >= all.len() * 9, "{} of {}", said.len(), all.len());
    let main: Vec<String> = servers.iter().map(|srv| {
        let here = srv.entities();
        let lost: Vec<_> = said.difference(&here).collect();
        assert!(lost.is_empty(), "reported as published and not in main: {:?}", lost);
        git(&srv.dir, &["rev-parse", "main"])
    }).collect();
    assert!(main.iter().all(|m| *m == main[0]), "one main: {:?}", main);
    for (_, name) in all.iter().filter(|(ok, _)| *ok) {
        assert_eq!(git(&servers[0].dir, &["log", "--first-parent", "--format=%h", "--diff-filter=A", "-m", "--", &format!("types/{}.yaml", file_name(name))]).lines().count(), 1, "{} went in once", name);
    }
    whole(&servers[1].dir);
    let late = Server::start(&s.join("late/hr"), place);
    whole(&late.dir);
    assert_eq!(git(&late.dir, &["rev-parse", "main"]), main[0]);
}

/// `DanaThing0` as the file Lorefile makes for it.
fn file_name(entity: &str) -> String {
    let mut out = String::new();
    for c in entity.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Accept on one server against "Not now" on another: `main` and the card say the same.
fn accept_against_not_now(s: &Path, place: &Place, rounds: usize) {
    restaurant(&s.join("a/hr"));
    let a = Server::start(&s.join("a/hr"), place);
    let claude = token(&a.dir, "claude", place);
    let b = Server::start(&s.join("b/hr"), place);
    let mut taken = 0;
    for n in 0..rounds {
        let word = format!("word{}", n);
        let id = a.suggest(&claude, &word);
        if n % 2 == 0 {
            b.entities(); // the other server knows it already, and is the quicker one
        }
        let seen = a.get(&format!("/api/proposals/{}/review", id), "Priya")["fingerprint"].clone();
        let go = std::sync::Barrier::new(2);
        let said = at_once(vec![
            Box::new(|| { go.wait(); a.page("/api/proposals/accept", "Priya", json!({ "id": id, "seen": seen })).0 }) as Box<dyn FnOnce() -> u16 + Send>,
            Box::new(|| { go.wait(); b.page("/api/proposals/dismiss", "Dana", json!({ "id": id, "why": "not our word" })).0 }),
        ]);
        assert_eq!(said.iter().filter(|s| **s == 200).count(), 1, "one of the two is told it went in: {:?}", said);
        a.entities();
        b.entities();
        for srv in [&a, &b] {
            let (in_main, card) = (fs::read_to_string(srv.dir.join("glossary.yaml")).unwrap().contains(&word), srv.card(&id)["status"].clone());
            assert_eq!((in_main, card.as_str().unwrap()), if said[0] == 200 { (true, "accepted") } else { (false, "set_aside") }, "round {}", n);
        }
        taken += usize::from(said[0] == 200);
    }
    println!("accepted {} of {}", taken, rounds);
}

// -------------------------------------------------------------------------------------------------
// On the stand-in
// -------------------------------------------------------------------------------------------------

#[test]
fn a_new_server_on_the_same_bucket_has_everything() {
    let (b, s) = (StandIn::start(), scratch("new"));
    a_new_server_has_everything(&s, &Place::of(&b));
    // what is not the bucket's: the login and agent tokens, the rows
    for (name, bytes) in b.files() {
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(TOKEN) && !text.contains(AGENT) && !text.contains("the-rows-stay-here") && !text.contains("lft_"), "{}", name);
        assert!(name.starts_with("hr/") && !name.contains("private") && !name.contains("rates"), "{}", name);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn three_people_on_three_servers_publish_at_the_same_moment() {
    let (b, s) = (StandIn::start(), scratch("three"));
    b.delay(Duration::from_millis(20));
    three_people_publish_at_once(&s, &Place::of(&b), 1);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn sixty_quick_publishes_and_every_one_reported_is_in_main() {
    let (b, s) = (StandIn::start(), scratch("sixty"));
    b.delay(Duration::from_millis(5));
    three_people_publish_at_once(&s, &Place::of(&b), 20);
    // main's packs were put into one on the way
    let now: Json = serde_json::from_slice(&b.files()["hr/current.json"]).unwrap();
    assert!(now["branches"]["main"]["packs"].as_array().unwrap().len() < 51, "{}", now["branches"]["main"]);
    assert!(now["log"].as_array().unwrap().len() < 60, "{}", now["log"].as_array().unwrap().len());
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn accept_and_not_now_at_the_same_moment_leave_main_and_the_card_agreeing() {
    let (b, s) = (StandIn::start(), scratch("accept"));
    b.delay(Duration::from_millis(10));
    accept_against_not_now(&s, &Place::of(&b), 6);
    let _ = fs::remove_dir_all(&s);
}

/// A server dies in the middle of a save: at each step of it, with the disk kept and with the disk lost.
#[test]
fn a_server_that_dies_in_the_middle_of_a_save_leaves_nothing_half_saved() {
    for (tag, act, swap) in [("upload", Act::Hang, false), ("swap", Act::Hang, true), ("swapped", Act::DoAndHang, true)] {
        let (b, s) = (StandIn::start(), scratch(&format!("dies-{}", tag)));
        let place = Place::of(&b);
        restaurant(&s.join("hr"));
        let mut a = Server::start(&s.join("hr"), &place);
        assert_eq!(a.draft("Sam", "Shift").0, 200);
        let was = git(&a.dir, &["for-each-ref", "refs/heads"]);
        b.rule(move |c| if c.write && (c.file.ends_with("current.json") == swap) { act } else { Act::Do });
        std::thread::scope(|t| {
            let (port, dir) = (a.port, a.dir.clone());
            t.spawn(move || {
                let srv = std::mem::ManuallyDrop::new(Server { child: Command::new("true").spawn().unwrap(), port, dir });
                let (st, j) = srv.page("/api/draft/publish", "Sam", json!({}));
                assert!(st != 200 && j["written"] != true, "a save that never ended was said to be one: {} {}", st, j);
            });
            let until = Instant::now() + Duration::from_secs(20);
            while (b.calls() < 2 || !dir_has(&a.dir, "types/shift.yaml")) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(300));
            a.kill();
        });
        b.well();
        // the folder was left with the try in it; the same folder, and a new one, both agree with the bucket
        assert!(dir_has(&a.dir, "types/shift.yaml"), "{}: the server died after it wrote the folder", tag);
        let (same, new) = (Server::start(&a.dir, &place), Server::start(&s.join("new/hr"), &place));
        let went_in = act == Act::DoAndHang;
        for srv in [&same, &new] {
            assert_eq!(srv.entities().contains("Shift"), went_in, "{}", tag);
            assert_eq!(srv.get("/api/draft", "Sam")["draft"].is_null(), went_in, "{}: main and the draft moved together or not at all", tag);
            assert_eq!(git(&srv.dir, &["status", "--porcelain"]), "", "{}", tag);
            assert_eq!(git(&srv.dir, &["for-each-ref", "refs/heads"]) == was, !went_in, "{}", tag);
        }
        assert_eq!(same.get("/api/activity", "Sam"), new.get("/api/activity", "Sam"), "{}: the log too", tag);
        if !went_in {
            let (st, j) = same.page("/api/draft/publish", "Sam", json!({}));
            assert_eq!(st, 200, "{}: Sam publishes again: {}", tag, j);
            assert!(new.entities().contains("Shift"));
        }
        drop((same, new));
        let _ = fs::remove_dir_all(&s);
    }
}

fn dir_has(dir: &Path, file: &str) -> bool {
    dir.join(file).exists()
}

/// The bucket is gone: people read, the page never says "saved", and nothing that was refused stays here.
#[test]
fn with_the_bucket_unreachable_people_read_and_nothing_is_said_to_be_saved() {
    let (b, s) = (StandIn::start(), scratch("down"));
    let place = Place::of(&b);
    restaurant(&s.join("hr"));
    let a = Server::start(&s.join("hr"), &place);
    let claude = token(&a.dir, "claude", &place);
    assert_eq!(a.draft("Sam", "Shift").0, 200);
    a.entities();
    for (act, words) in [(Act::Cut, "can't be reached"), (Act::Say(503), "can't be reached"), (Act::Say(403), "role Storage Object User")] {
        b.rule(move |_| act);
        let was = (git(&a.dir, &["for-each-ref", "refs/heads"]), a.get("/api/activity", "Sam"));
        for (path, body) in [("/api/draft/publish", json!({})), ("/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "A guest." })), ("/api/tokens/claude/revoke", json!({})), ("/api/draft/discard", json!({}))] {
            let (st, j) = a.page(path, "Sam", body);
            assert_eq!(st, 503, "{} {}", path, j);
            assert!(j["error"].as_str().unwrap().contains(words) && j["written"] == false && j.get("ok").is_none(), "{} {}", path, j);
        }
        let (st, j) = a.tool(&claude, "propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "x" }));
        assert!(st == 200 && j["result"]["isError"] == true && j["result"]["content"][0]["text"].as_str().unwrap().contains(words), "{}", j);
        // people and AI apps read on, and the page says what is wrong
        assert!(a.entities().contains("Customer"));
        assert!(a.tool(&claude, "search", json!({ "query": "client" })).1.to_string().contains("Customer"));
        assert!(a.get("/api/summary", "Sam")["storage"]["problem"].as_str().unwrap().contains(words));
        assert_eq!((git(&a.dir, &["for-each-ref", "refs/heads"]), a.get("/api/activity", "Sam")), was);
    }
    b.well();
    let (st, j) = a.page("/api/draft/publish", "Sam", json!({}));
    assert_eq!(st, 200, "{}", j);
    assert!(a.get("/api/storage", "Sam")["problem"].is_null());
    assert!(a.entities().contains("Shift"));
    let _ = fs::remove_dir_all(&s);
}

/// Every call of a publish goes wrong once, in each way: the answer is "published" exactly when a new
/// server finds it in main, and the server's own folder agrees with the bucket afterwards.
#[test]
fn whichever_call_fails_the_answer_is_true() {
    let (b, s) = (StandIn::start(), scratch("nth"));
    let place = Place::of(&b);
    restaurant(&s.join("hr"));
    let a = Server::start(&s.join("hr"), &place);
    let (mut made, mut refused) = (0, 0);
    for act in [Act::Cut, Act::Say(429), Act::Say(500), Act::DoAndCut, Act::Say(403)] {
        for n in 1..=7 {
            let name = format!("Thing{}", made + refused);
            let (st, j) = a.draft("Sam", &name);
            assert_eq!(st, 200, "{}", j);
            b.rule(move |c| if c.n == n { act } else { Act::Do });
            let (st, j) = a.page("/api/draft/publish", "Sam", json!({}));
            b.well();
            let there: Json = serde_json::from_slice(&b.files()["hr/current.json"]).unwrap();
            let published = there["branches"].get("drafts/sam").is_none();
            assert_eq!(st == 200, published, "call {} {:?}: said {} {}", n, act, st, j);
            assert_eq!(git(&a.dir, &["rev-parse", "main"]), there["branches"]["main"]["tip"].as_str().unwrap(), "call {} {:?}", n, act);
            assert_eq!(git(&a.dir, &["status", "--porcelain"]), "");
            if published {
                made += 1;
            } else {
                refused += 1;
                assert_eq!(a.page("/api/draft/discard", "Sam", json!({})).0, 200);
            }
        }
    }
    println!("{} published, {} refused", made, refused);
    assert!(made >= 28, "one hiccup is no reason to refuse: only a 403 is");
    let new = Server::start(&s.join("new/hr"), &place);
    assert_eq!(git(&new.dir, &["for-each-ref", "refs/heads"]), git(&a.dir, &["for-each-ref", "refs/heads"]));
    let _ = fs::remove_dir_all(&s);
}

/// The first start: two different spaces, files that are not Lorefile's, several spaces, an empty pair, the
/// same space on both sides, and a bucket's content that can't be trusted.
#[test]
fn the_first_start_joins_what_belongs_together_and_stops_at_anything_else() {
    let (b, s) = (StandIn::start(), scratch("first"));
    let place = Place::of(&b);
    let refused = |dir: &Path, place: &Place, words: &str| {
        let said = Server::try_start(dir, place, &[]).err().unwrap_or_else(|| panic!("it started: {}", words));
        assert!(said.contains(words), "{}", said);
    };
    refused(&s.join("empty"), &place, "are both empty");
    for (address, words) in [("restaurant/hr", "no Google Cloud Storage address"), ("s3://restaurant/hr", "Google Cloud Storage only, so far"), ("gs://restaurant/../x", "can't be used"), ("gs://R", "no bucket's name")] {
        refused(&s.join("empty"), &Place { address: address.into(), ..place.clone() }, words);
    }
    restaurant(&s.join("many/hr"));
    restaurant(&s.join("many/kitchen"));
    refused(&s.join("many"), &place, "holds several spaces");
    b.put("hr/holiday.jpg", b"x");
    restaurant(&s.join("a"));
    refused(&s.join("a"), &place, "files that are not Lorefile's (holiday.jpg)");
    b.remove("hr/holiday.jpg");
    let a = Server::start(&s.join("a"), &place);
    assert!(a.publish("Dana", "Shift"));
    // another space, even one that began as the same files
    restaurant(&s.join("b"));
    fs::write(s.join("b/glossary.yaml"), "terms:\n  - term: cook\n    means: Customer\n").unwrap();
    refused(&s.join("b"), &place, "two different spaces");
    assert!(dir_has(&s.join("b"), "data/wages.csv") && !dir_has(&s.join("b"), "types/shift.yaml"), "nothing was changed");
    // the same history, cloned, an earlier copy: it goes on
    git(&s, &["clone", "-q", a.dir.to_str().unwrap(), "c"]);
    git(&s.join("c"), &["reset", "-q", "--hard", "HEAD~1"]);
    let c = Server::start(&s.join("c"), &place);
    assert!(dir_has(&c.dir, "types/shift.yaml") && dir_has(&c.dir, "private/glossary.yaml"));
    drop(c);
    // the flags that would leave a save out of the history
    for flag in ["--no-commit-edits", "--no-history"] {
        assert!(Server::try_start(&s.join("a"), &place, &[flag]).err().unwrap().contains("cannot be used with"));
    }
    // a current.json somebody else wrote writes nothing outside the space
    let good = b.files()["hr/current.json"].clone();
    for at in ["private/../../escaped.yaml", ".git/hooks/post-commit", "../escaped"] {
        let mut bad: Json = serde_json::from_slice(&good).unwrap();
        bad["files"][at] = bad["files"]["private/glossary.yaml"].clone();
        b.put("hr/current.json", bad.to_string().as_bytes());
        refused(&s.join("d/hr"), &place, "can't be used");
        assert!(!s.join("d/escaped.yaml").exists() && !s.join("d/escaped").exists() && !s.join("escaped.yaml").exists());
        let _ = fs::remove_dir_all(s.join("d"));
    }
    // and a server already running reads on with what it has
    assert!(a.entities().contains("Shift"));
    assert!(a.get("/api/storage", "Dana")["problem"].as_str().unwrap().contains("can't be used"));
    b.put("hr/current.json", &good);
    assert!(a.publish("Dana", "Rota"));
    // a file changed in the bucket is not taken for what Lorefile saved
    let pack = b.files().keys().find(|n| n.starts_with("hr/main/")).unwrap().clone();
    let was = b.files()[&pack].clone();
    b.put(&pack, b"PACK, or so it says");
    refused(&s.join("e/hr"), &place, "is not the file Lorefile saved there");
    b.put(&pack, &was);
    let _ = fs::remove_dir_all(s.join("e"));
    let e = Server::start(&s.join("e/hr"), &place);
    assert!(e.entities().contains("Rota"));
    let _ = fs::remove_dir_all(&s);
}

/// Other hands in the folder: an editor, git, a terminal.
#[test]
fn a_file_changed_by_hand_is_never_overwritten_and_other_commands_keep_off() {
    let (b, s) = (StandIn::start(), scratch("hands"));
    let place = Place::of(&b);
    restaurant(&s.join("a/hr"));
    let a = Server::start(&s.join("a/hr"), &place);
    let c = Server::start(&s.join("c/hr"), &place);
    // an edit nobody committed: nothing comes in, nothing is saved, and the page says which file
    let mine = fs::read_to_string(a.dir.join("glossary.yaml")).unwrap() + "  - term: by hand\n    means: Customer\n";
    fs::write(a.dir.join("glossary.yaml"), &mine).unwrap();
    assert!(c.publish("Priya", "Shift"));
    assert!(!a.entities().contains("Shift"), "the news stay out");
    let (st, j) = a.draft("Dana", "Rota");
    assert!(st == 503 && j["error"].as_str().unwrap().contains("glossary.yaml was changed in the folder"), "{} {}", st, j);
    assert!(a.get("/api/storage", "Dana")["problem"].as_str().unwrap().contains("git add glossary.yaml"));
    assert_eq!(fs::read_to_string(a.dir.join("glossary.yaml")).unwrap(), mine);
    // undone, the news come in
    git(&a.dir, &["checkout", "--", "glossary.yaml"]);
    assert!(a.entities().contains("Shift"));
    // committed with git, it is saved like any change
    fs::write(a.dir.join("glossary.yaml"), &mine).unwrap();
    git(&a.dir, &["commit", "-qam", "By hand"]);
    a.entities();
    c.entities();
    assert_eq!(fs::read_to_string(c.dir.join("glossary.yaml")).unwrap(), mine);
    // a note beside the space is nobody's business
    fs::write(a.dir.join("notes.txt"), "mine").unwrap();
    assert!(a.publish("Dana", "Rota"));
    assert!(a.dir.join("notes.txt").exists());
    // committed here while the bucket went another way: both stay as they are, and people are told
    b.rule(|c| if c.write { Act::Do } else { Act::Say(304) });
    fs::write(a.dir.join("glossary.yaml"), mine.replace("by hand", "by my hand")).unwrap();
    git(&a.dir, &["commit", "-qam", "By my hand"]);
    let my = git(&a.dir, &["rev-parse", "main"]);
    drop(a);
    b.well();
    assert!(c.publish("Priya", "Till"));
    let a = Server::start(&s.join("a/hr"), &place);
    let (st, j) = a.draft("Dana", "Table");
    assert!(st == 503 && j["error"].as_str().unwrap().starts_with("main was changed in the folder"), "{} {}", st, j);
    assert_eq!(git(&a.dir, &["rev-parse", "main"]), my);
    assert!(c.entities().contains("Till"));
    // commands that write the folder by themselves keep off; the ones that read don't
    for args in [&["mcp"][..], &["serve"], &["sync"], &["pull"], &["push"], &["migrate"], &["trust", "accept", "client", "--by", "Dana"], &["validate", "--seen"]] {
        let o = command(args, &place).args(["--dir", a.dir.to_str().unwrap()]).stdin(Stdio::null()).output().unwrap();
        let said = String::from_utf8_lossy(&o.stderr).to_string();
        assert!(!o.status.success() && said.contains("is the working copy of a space kept in gs://restaurant/hr"), "{:?}: {}", args, said);
    }
    let o = command(&["summary", "--dir", a.dir.to_str().unwrap()], &place).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("Customer"));
    let _ = fs::remove_dir_all(&s);
}

/// Everything a person can press that writes: each is saved whole, with nothing left uncommitted, and another
/// server has it.
#[test]
fn whatever_the_page_writes_is_saved() {
    let (b, s) = (StandIn::start(), scratch("routes"));
    let place = Place::of(&b);
    restaurant(&s.join("hr"));
    let _ = fs::remove_dir_all(s.join("hr/private"));
    let a = Server::start(&s.join("hr"), &place);
    let claude = token(&a.dir, "claude", &place);
    let now = || serde_json::from_slice::<Json>(&b.files()["hr/current.json"]).unwrap();
    let press = |what: &str, path: &str, who: &str, body: Json| {
        let was = now();
        let (st, j) = a.page(path, who, body);
        assert_eq!(st, 200, "{}: {}", what, j);
        assert_ne!(now(), was, "{}: saved", what);
        assert_eq!(now()["branches"]["main"]["tip"], git(&a.dir, &["rev-parse", "main"]), "{}", what);
        assert_eq!(git(&a.dir, &["status", "--porcelain"]), "", "{}", what);
        j
    };
    press("a draft", "/api/patch", "Sam", json!({ "op": "set_type_description", "type": "Customer", "text": "A guest, said Sam." }));
    assert!(a.publish("Priya", "Shift"));
    press("Update my draft", "/api/draft/update", "Sam", json!({}));
    press("Publish", "/api/draft/publish", "Sam", json!({}));
    press("a grade", "/api/trust", "Sam", json!({ "op": "accept", "kind": "term", "name": "client" }));
    press("a file moved to private/", "/api/edit", "Dana", json!({ "file": "types/shift.yaml", "to_private": true }));
    assert!(now()["files"].get("private/types/shift.yaml").is_some() || now()["files"].as_object().unwrap().keys().any(|f| f.starts_with("private/") && f.ends_with("shift.yaml")), "{}", now()["files"]);
    let id = a.suggest(&claude, "patron");
    press("Not now", "/api/proposals/dismiss", "Dana", json!({ "id": id, "why": "later" }));
    press("Look again", "/api/proposals/reopen", "Dana", json!({ "id": id }));
    let seen = a.get(&format!("/api/proposals/{}/review", id), "Dana")["fingerprint"].clone();
    press("Accept", "/api/proposals/accept", "Dana", json!({ "id": id, "seen": seen }));
    press("Take it back", "/api/proposals/take_back", "Dana", json!({ "id": id }));
    let (st, _) = a.draft("Dana", "Rota");
    assert_eq!(st, 200);
    press("Discard", "/api/draft/discard", "Dana", json!({}));
    // Share, with a folder as the shared copy: Push and Sync
    git(&s, &["init", "-q", "--bare", "shared.git"]);
    assert_eq!(a.page("/api/git/remote", "Dana", json!({ "url": s.join("shared.git").to_str().unwrap() })).0, 200);
    press("Push", "/api/git/push", "Dana", json!({}));
    git(&s, &["clone", "-q", "-b", "main", "shared.git", "colleague"]);
    fs::write(s.join("colleague/glossary.yaml"), fs::read_to_string(s.join("colleague/glossary.yaml")).unwrap() + "  - term: covers\n    means: Customer\n").unwrap();
    git(&s.join("colleague"), &["-c", "user.name=Lee", "-c", "user.email=lee@localhost", "commit", "-qam", "Covers"]);
    git(&s.join("colleague"), &["push", "-q", "origin", "HEAD:main"]);
    assert!(a.publish("Priya", "Table"));
    press("Sync, when both went on", "/api/git/sync", "Dana", json!({}));
    assert!(fs::read_to_string(a.dir.join("glossary.yaml")).unwrap().contains("covers"));
    press("an AI app's token revoked", "/api/tokens/claude/revoke", "Dana", json!({}));
    // another server has all of it
    let c = Server::start(&s.join("new/hr"), &place);
    assert_eq!(git(&c.dir, &["for-each-ref", "refs/heads"]), git(&a.dir, &["for-each-ref", "refs/heads"]));
    assert_eq!(c.get("/api/activity", "Dana"), a.get("/api/activity", "Dana"));
    assert_eq!(c.tool(&claude, "search", json!({ "query": "client" })).0, 401, "revoked everywhere");
    assert!(c.entities().contains("Table"));
    whole(&c.dir);
    let _ = fs::remove_dir_all(&s);
}

/// The server's own starts and stops: the bucket silent at the start, a first start cut off half way, a second
/// server on the same folder, a save whose end nobody saw, and a branch set back with git.
#[test]
fn a_server_starts_and_stops_at_any_moment() {
    let (b, s) = (StandIn::start(), scratch("starts"));
    let place = Place::of(&b);
    restaurant(&s.join("hr"));
    let mut a = Server::start(&s.join("hr"), &place);
    assert!(a.publish("Dana", "Shift"));
    let said = Server::try_start(&a.dir, &place, &[]).err().unwrap();
    assert!(said.contains("another server has the folder"), "{}", said);

    // the last swap went in, and then the bucket was gone: nobody can say, and the page doesn't
    assert_eq!(a.draft("Sam", "Rota").0, 200);
    let swapped = std::sync::atomic::AtomicBool::new(false);
    b.rule(move |c| match (c.write && c.file.ends_with("current.json"), swapped.load(std::sync::atomic::Ordering::SeqCst)) {
        (_, true) => Act::Cut,
        (true, false) => {
            swapped.store(true, std::sync::atomic::Ordering::SeqCst);
            Act::DoAndCut
        }
        _ => Act::Do,
    });
    let (st, j) = a.page("/api/draft/publish", "Sam", json!({}));
    assert!(st == 503 && j["error"].as_str().unwrap().contains("can't say whether it went in"), "{} {}", st, j);
    assert!(!dir_has(&a.dir, "types/rota.yaml"));
    b.well();
    std::thread::sleep(Duration::from_secs(9)); // a silent bucket is asked less often
    assert!(a.entities().contains("Rota"), "it had, and now it is here");

    // the bucket is silent when the server starts: people read what is here
    a.kill();
    b.rule(|_| Act::Cut);
    let mut a = Server::start(&s.join("hr"), &place);
    assert!(a.entities().contains("Rota"));
    assert!(a.get("/api/storage", "Sam")["problem"].as_str().unwrap().contains("can't be reached"));
    assert!(Server::try_start(&s.join("new/hr"), &place, &[]).err().unwrap().contains("can't be reached"), "with nothing here there is nothing to read");
    b.well();

    // a first start that stopped while it brought the space in
    b.rule(|c| if c.file.ends_with(".pack") { Act::Hang } else { Act::Do });
    std::thread::scope(|t| {
        let started = t.spawn(|| Server::try_start(&s.join("cut/hr"), &place, &[]).is_err());
        let until = Instant::now() + Duration::from_secs(20);
        while !dir_has(&s, "cut/hr/.git") && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(300));
        Command::new("pkill").args(["-9", "-f", s.join("cut/hr").to_str().unwrap()]).status().unwrap();
        assert!(started.join().unwrap());
    });
    b.well();
    let cut = Server::start(&s.join("cut/hr"), &place);
    assert!(cut.entities().contains("Rota"));

    // main set back with git, here: other people's work stays in the bucket
    let main = git(&a.dir, &["rev-parse", "main"]);
    git(&a.dir, &["reset", "-q", "--hard", "HEAD~1"]);
    let (st, j) = a.draft("Sam", "Till");
    assert!(st == 503 && j["error"].as_str().unwrap().contains(&format!("git reset --hard {}", main)), "{} {}", st, j);
    assert!(cut.entities().contains("Rota"));
    git(&a.dir, &["reset", "-q", "--hard", &main]);
    assert_eq!(a.draft("Sam", "Till").0, 200);
    a.kill();
    let _ = fs::remove_dir_all(&s);
}

/// ChatGPT's or Claude's connection, allowed on one server, opens the others; disconnected on one, it is
/// refused by all. What a server tells its host is told once, and never for a save that was put back.
#[test]
fn an_app_that_signed_in_and_the_events_for_a_host_count_once_for_all_servers() {
    let (b, s) = (StandIn::start(), scratch("oauth"));
    let place = Place::of(&b);
    restaurant(&s.join("0/hr"));
    let servers: Vec<Server> = (0..2).map(|i| {
        let log = s.join(format!("events-{}.jsonl", i));
        Server::try_start(&s.join(format!("{}/hr", i)), &place, &["--events-log", log.to_str().unwrap(), "--public-url", "https://hr.restaurant.test"]).unwrap()
    }).collect();
    let (a, c) = (&servers[0], &servers[1]);
    let access = allow(a);
    let ask = |srv: &Server| srv.raw("POST", "/mcp", &format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n", access), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).0;
    assert_eq!(ask(a), 200);
    c.entities();
    assert_eq!(ask(c), 200, "the other server lets it in too");
    let third = Server::try_start(&s.join("2/hr"), &place, &["--public-url", "https://hr.restaurant.test"]).unwrap();
    assert_eq!(ask(&third), 200, "and so does a new one");
    let (st, j) = c.page("/api/oauth/connections/all/revoke", "Dana", json!({}));
    assert_eq!(st, 200, "{}", j);
    a.entities();
    assert_eq!(ask(a), 401, "disconnected on one, refused by all");

    b.delay(Duration::from_millis(10));
    let go = std::sync::Barrier::new(2);
    let said: usize = at_once(servers.iter().zip(["Dana", "Sam"]).map(|(srv, who)| {
        let go = &go;
        Box::new(move || {
            go.wait();
            (0..6).filter(|n| srv.publish(who, &format!("{}Thing{}", who, n))).count()
        }) as Box<dyn FnOnce() -> usize + Send>
    }).collect()).into_iter().sum();
    std::thread::sleep(Duration::from_millis(200));
    let told: Vec<Json> = (0..2).flat_map(|i| fs::read_to_string(s.join(format!("events-{}.jsonl", i))).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect::<Vec<Json>>()).collect();
    let saves: Vec<&Json> = told.iter().filter(|e| e["kind"] == "space_changed" && e["outside"] != true).collect();
    let commits: BTreeSet<&str> = saves.iter().filter_map(|e| e["commit"].as_str()).collect();
    assert_eq!((saves.len(), commits.len()), (said, said), "one for each publish: {:?}", saves);
    third.entities();
    for c in commits {
        assert!(git(&third.dir, &["branch", "--contains", c]).contains("main"), "{} is in everybody's main", c);
    }
    let _ = fs::remove_dir_all(&s);
}

const PUBLIC: &str = "Host: hr.restaurant.test\r\nX-Forwarded-Proto: https\r\n";

/// The whole sign-in of an app: it registers, Dana allows it on the page, and it gets its token.
fn allow(srv: &Server) -> String {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{:02X}", b) }).collect::<String>();
    let (back, resource) = ("http://127.0.0.1:33418/callback", "https://hr.restaurant.test/mcp");
    let (st, body) = srv.raw("POST", "/oauth/register", "Content-Type: application/json\r\n", &json!({ "client_name": "Claude", "redirect_uris": [back], "token_endpoint_auth_method": "none" }).to_string());
    assert_eq!(st, 201, "{}", body);
    let client = serde_json::from_str::<Json>(body.split_once("\r\n\r\n").unwrap().1).unwrap()["client_id"].as_str().unwrap().to_string();
    let (_, page) = srv.raw("GET", &format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&state=s&scope={}&resource={}", client, enc(back), enc("lorefile:read lorefile:propose"), enc(resource)), "", "");
    let id = page.split("name=\"request\" value=\"").nth(1).unwrap_or_else(|| panic!("{}", page)).split('"').next().unwrap().to_string();
    let (st, sent) = srv.raw("POST", "/oauth/authorize", &format!("Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://hr.restaurant.test\r\nCookie: {}\r\n", srv.cookie()), &format!("request={}&decision=allow&propose=on", id));
    assert_eq!(st, 302, "{}", sent);
    let code = sent.split("code=").nth(1).unwrap().split(['&', '\r']).next().unwrap().to_string();
    let (st, got) = srv.raw("POST", "/oauth/token", "Content-Type: application/x-www-form-urlencoded\r\n", &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk&resource={}", code, enc(back), client, enc(resource)));
    assert_eq!(st, 200, "{}", got);
    serde_json::from_str::<Json>(got.split_once("\r\n\r\n").unwrap().1).unwrap()["access_token"].as_str().unwrap().to_string()
}

/// All of it on a real Google Cloud Storage bucket: `LOREFILE_TEST_BUCKET=gs://<bucket>/<folder> cargo test
/// --test bucket -- --ignored --nocapture`, with the key where Google's tools look for it. Each run uses new
/// folders of its own there and deletes nothing.
#[test]
#[ignore = "needs a Google Cloud Storage bucket: set LOREFILE_TEST_BUCKET"]
fn on_a_real_bucket() {
    let address = std::env::var("LOREFILE_TEST_BUCKET").expect("LOREFILE_TEST_BUCKET=gs://<bucket>/<folder>");
    assert!(std::env::var("STORAGE_EMULATOR_HOST").is_err(), "that is a stand-in");
    let run = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let place = |what: &str| Place { address: format!("{}/{}-{}", address.trim_end_matches('/'), run, what), env: Vec::new() };
    let s = scratch("real");
    let step = |what: &str, f: &dyn Fn(&Path, &Place)| {
        let began = Instant::now();
        f(&s.join(what), &place(what));
        println!("{}: ok in {:?}", what, began.elapsed());
    };
    step("new-server", &a_new_server_has_everything);
    step("three-at-once", &|s, p| three_people_publish_at_once(s, p, 1));
    step("quick", &|s, p| three_people_publish_at_once(s, p, 5));
    step("accept", &|s, p| accept_against_not_now(s, p, 5));
    // a server dies somewhere in a save, a few times
    step("dies", &|s, p| {
        restaurant(&s.join("hr"));
        for (n, after) in [50, 200, 400, 700, 1100].into_iter().enumerate() {
            let mut a = Server::start(&s.join("hr"), p);
            let name = format!("Thing{}", n);
            assert_eq!(a.draft("Sam", &name).0, 200);
            std::thread::scope(|t| {
                let (port, dir) = (a.port, a.dir.clone());
                t.spawn(move || std::mem::ManuallyDrop::new(Server { child: Command::new("true").spawn().unwrap(), port, dir }).page("/api/draft/publish", "Sam", json!({})));
                std::thread::sleep(Duration::from_millis(after));
                a.kill();
            });
            let (same, new) = (Server::start(&a.dir, p), Server::start(&s.join(format!("new{}/hr", n)), p));
            let went_in = new.entities().contains(&name);
            println!("  killed after {} ms: {}", after, if went_in { "published" } else { "not published" });
            assert_eq!(same.entities().contains(&name), went_in);
            for srv in [&same, &new] {
                assert_eq!(srv.get("/api/draft", "Sam")["draft"].is_null(), went_in);
            }
            if !went_in {
                assert_eq!(same.page("/api/draft/discard", "Sam", json!({})).0, 200);
            }
        }
    });
    let _ = fs::remove_dir_all(&s);
}
