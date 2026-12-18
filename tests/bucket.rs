//! A space kept in a Google Cloud Storage bucket (#110), end to end: the real program, several servers,
//! one bucket. The bucket is a stand-in on this computer (tests/support/bucket.rs), which can be slow,
//! silent or gone. The last test is the same on a real bucket, when `LOREFILE_TEST_BUCKET` names one.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use support::{Act, StandIn};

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
    assert_eq!(git(&b.space(), &["for-each-ref", "refs/heads"]), refs, "every branch at the same commit");
    whole(&b.space());
    assert_eq!(git(&b.space(), &["status", "--porcelain"]), "");
    let here = b.entities();
    assert!(here.contains("Shift") && !here.contains("Mistake") && !here.contains("Rota"), "{:?}", here);
    assert_eq!((b.card(&waits)["status"].clone(), b.card(&taken)["status"].clone()), (json!("pending"), json!("accepted")));
    assert!(fs::read_to_string(b.space().join("private/rates.yaml")).unwrap().contains("night rate"));
    assert!(fs::read_to_string(b.space().join("glossary.yaml")).unwrap().contains("diner"));
    assert_eq!(b.http("GET", "/api/summary", &[("Cookie", &old)], None).0, 401, "a cookie from before the Sign out");
    // people's access: the AI app's token still works, and the person goes on where they were
    let more = b.suggest(&claude, "regular");
    assert_eq!(b.card(&more)["status"], "pending");
    let (st, j) = b.page("/api/draft/publish", "Sam", json!({}));
    assert_eq!(st, 200, "{}", j);
    assert!(b.entities().contains("Rota"));
    let said = b.get("/api/storage", "Sam");
    assert_eq!((said["last_save"]["by"].as_str(), &said["problem"]), (Some("Sam"), &Json::Null), "{}", said);
    // and where that is: at Google, or at the stand-in the server was pointed at
    let host = place.env.iter().find(|(k, _)| k == "STORAGE_EMULATOR_HOST").map(|(_, url)| format!(" at {}, not at Google", url)).unwrap_or_default();
    assert_eq!(said["bucket"], format!("{}{}", place.address, host));
    assert!(!b.space().join("data").exists(), "the rows are nobody's but the first server's");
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
            (0..times).map(|n| format!("{}Thing{}", who, n)).inspect(|name| match times {
                1 => assert!(srv.publish(who, name), "nobody is turned away when three publish at once"),
                _ => srv.publish_in_the_end(who, name),
            }).collect::<Vec<_>>()
        }) as Box<dyn FnOnce() -> Vec<String> + Send>
    }).collect());
    let said: BTreeSet<String> = done.into_iter().flatten().collect();
    assert_eq!(said.len(), times * 3);
    let main: Vec<String> = servers.iter().map(|srv| {
        let here = srv.entities();
        let lost: Vec<_> = said.difference(&here).collect();
        assert!(lost.is_empty(), "reported as published and not in main: {:?}", lost);
        git(&srv.space(), &["rev-parse", "main"])
    }).collect();
    assert!(main.iter().all(|m| *m == main[0]), "one main: {:?}", main);
    for name in &said {
        assert_eq!(git(&servers[0].space(), &["log", "--first-parent", "--format=%h", "--diff-filter=A", "-m", "--", &format!("types/{}.yaml", file_name(name))]).lines().count(), 1, "{} went in once", name);
    }
    whole(&servers[1].space());
    let late = Server::start(&s.join("late/hr"), place);
    whole(&late.space());
    assert_eq!(git(&late.space(), &["rev-parse", "main"]), main[0]);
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
            let (in_main, card) = (fs::read_to_string(srv.space().join("glossary.yaml")).unwrap().contains(&word), srv.card(&id)["status"].clone());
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
        let was = git(&a.space(), &["for-each-ref", "refs/heads"]);
        b.rule(move |c| if c.write && (c.file.ends_with("current.json") == swap) { act } else { Act::Do });
        std::thread::scope(|t| {
            let (port, dir) = (a.port, a.dir.clone());
            t.spawn(move || {
                let srv = std::mem::ManuallyDrop::new(Server { child: Command::new("true").spawn().unwrap(), port, dir });
                let (st, j) = srv.page("/api/draft/publish", "Sam", json!({}));
                assert!(st != 200 && j["written"] != true, "a save that never ended was said to be one: {} {}", st, j);
            });
            // the call nobody answers has come, and done what it does
            wait_for(tag, || b.reached(act));
            a.kill();
        });
        b.well();
        // the folder was left with the try in it; the same folder, and a new one, both agree with the bucket
        assert!(dir_has(&a.space(), "types/shift.yaml"), "{}: the server died after it wrote the folder", tag);
        // had it died while git wrote a file, git's locks would be there still
        for lock in ["index.lock", "HEAD.lock", "refs/heads/main.lock", "refs/heads/drafts/sam.lock"] {
            fs::create_dir_all(a.space().join(".git/refs/heads/drafts")).unwrap();
            fs::write(a.space().join(".git").join(lock), "").unwrap();
        }
        let (same, new) = (Server::start(&a.dir, &place), Server::start(&s.join("new/hr"), &place));
        let went_in = act == Act::DoAndHang;
        for srv in [&same, &new] {
            assert_eq!(srv.entities().contains("Shift"), went_in, "{}", tag);
            assert_eq!(srv.get("/api/draft", "Sam")["draft"].is_null(), went_in, "{}: main and the draft moved together or not at all", tag);
            assert_eq!(git(&srv.space(), &["status", "--porcelain"]), "", "{}", tag);
            assert_eq!(git(&srv.space(), &["for-each-ref", "refs/heads"]) == was, !went_in, "{}", tag);
        }
        assert_eq!(same.get("/api/activity", "Sam"), new.get("/api/activity", "Sam"), "{}: the log too", tag);
        assert_eq!(same.draft("Sam", "Rota").0, 200, "{}: Sam goes on", tag);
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
        let was = (git(&a.space(), &["for-each-ref", "refs/heads"]), a.get("/api/activity", "Sam"));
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
        assert_eq!((git(&a.space(), &["for-each-ref", "refs/heads"]), a.get("/api/activity", "Sam")), was);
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
            assert_eq!(git(&a.space(), &["rev-parse", "main"]), there["branches"]["main"]["tip"].as_str().unwrap(), "call {} {:?}", n, act);
            assert_eq!(git(&a.space(), &["status", "--porcelain"]), "");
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
    assert_eq!(git(&new.space(), &["for-each-ref", "refs/heads"]), git(&a.space(), &["for-each-ref", "refs/heads"]));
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
    // a folder of several spaces is a workspace (slice B, decision 1): it starts, and its bucket keeps every space,
    // the first by name where a bucket of one space keeps it, the other under spaces/
    {
        let mut many = Server::start(&s.join("many"), &Place { address: "gs://restaurant/many".into(), ..place.clone() });
        let files = b.files();
        assert!(files.contains_key("many/current.json") && files.keys().any(|f| f.starts_with("many/spaces/") && f.ends_with("/current.json")), "{:?}", files.keys().collect::<Vec<_>>());
        many.kill();
    }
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
    git(&s, &["clone", "-q", a.space().to_str().unwrap(), "c"]);
    git(&s.join("c"), &["reset", "-q", "--hard", "HEAD~1"]);
    let c = Server::start(&s.join("c"), &place);
    assert!(dir_has(&c.space(), "types/shift.yaml") && dir_has(&c.space(), "private/glossary.yaml"));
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

/// Whatever the bucket takes, a new server can read back: what it could not is refused by the server that has
/// it, with the file's name and what to do, before anything is in the bucket. Put right, it goes on.
#[test]
fn nothing_goes_out_that_a_new_server_would_refuse() {
    use std::os::unix::fs::symlink;
    type Make = fn(&Path);
    let link: Make = |d| {
        let _ = fs::remove_file(d.join("AGENTS.md"));
        symlink("README.md", d.join("AGENTS.md")).unwrap();
    };
    // what is in the folder, the words the refusal has, and how a person puts it right
    let cases: [(&str, Make, &[&str], Make); 13] = [
        ("link", link, &["AGENTS.md is a link or a submodule", "Put a plain file in its place"], |d| {
            fs::remove_file(d.join("AGENTS.md")).unwrap();
            fs::write(d.join("AGENTS.md"), "See README.md.\n").unwrap();
        }),
        ("submodule", |d| {
            fs::create_dir_all(d.join("kitchen")).unwrap();
            git(d, &["update-index", "--add", "--cacheinfo", &format!("160000,{},kitchen", "1".repeat(40))]);
        }, &["kitchen is a link or a submodule"], |d| drop(git(d, &["rm", "-q", "--cached", "kitchen"]))),
        ("filter", |d| {
            fs::write(d.join(".gitattributes"), "*.pdf filter=lfs\n").unwrap();
            fs::write(d.join("menu.pdf"), "version https://git-lfs.github.com/spec/v1\n").unwrap();
        }, &["menu.pdf is set to go through a git filter", "filter=lfs"], |d| fs::remove_file(d.join(".gitattributes")).unwrap()),
        ("own", |d| {
            fs::create_dir_all(d.join(".lorefile")).unwrap();
            fs::write(d.join(".lorefile/note"), "x").unwrap();
            git(d, &["add", "-f", ".lorefile/note"]);
        }, &[".lorefile/note is in a folder that is each computer's own"], |d| drop(git(d, &["rm", "-q", "--cached", ".lorefile/note"]))),
        ("large", |d| {
            let mut n = 2_463_534_242u32;
            let noise = std::iter::repeat_with(|| {
                n ^= n << 13;
                n ^= n >> 17;
                n ^= n << 5;
                n as u8
            });
            fs::write(d.join("rows.bin"), noise.take(400_000).collect::<Vec<_>>()).unwrap()
        }, &["its largest file is rows.bin", "has no .git"], |d| {
            fs::remove_file(d.join("rows.bin")).unwrap();
            fs::remove_dir_all(d.join(".git")).unwrap();
        }),
        ("long name", |d| {
            let f = d.join(format!("private/{}/{}/{}.yaml", "a".repeat(150), "b".repeat(150), "c".repeat(150)));
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "terms: []\n").unwrap();
        }, &["private/aaaa", "has a name that can't be kept: rename it"], |d| fs::remove_dir_all(d.join("private").join("a".repeat(150))).unwrap()),
        ("git's name", |d| {
            fs::create_dir_all(d.join("private/git~1")).unwrap();
            fs::write(d.join("private/git~1/x.yaml"), "terms: []\n").unwrap();
        }, &["private/git~1/x.yaml has a name that can't be kept"], |d| fs::remove_dir_all(d.join("private/git~1")).unwrap()),
        ("ignored", |d| {
            fs::write(d.join(".gitignore"), "/.lorefile/\n/private/\n/data/\nlocal_*\n").unwrap();
            fs::write(d.join("types/local_shift.yaml"), "entity: LocalShift\n").unwrap();
        }, &["types/local_shift.yaml is left out of the history by a .gitignore"], |d| fs::remove_file(d.join("types/local_shift.yaml")).unwrap()),
        ("nested", |d| {
            fs::create_dir_all(d.join("extra/types")).unwrap();
            git(&d.join("extra"), &["init", "-q"]);
            fs::write(d.join("extra/types/inner.yaml"), "entity: Inner\n").unwrap();
            git(d, &["add", "-A", ":!extra"]);
            git(d, &["rm", "-q", "--cached", "--ignore-unmatch", "extra"]);
            fs::write(d.join(".git/info/exclude"), "extra\n").unwrap();
        }, &["extra/types/inner.yaml is in the folder extra, which has a git history of its own"], |d| {
            fs::write(d.join(".git/info/exclude"), "").unwrap();
            fs::remove_dir_all(d.join("extra")).unwrap();
        }),
        ("backslash", |d| fs::write(d.join("a\\b.md"), "x").unwrap(), &["a\\b.md has a backslash in its name"], |d| fs::remove_file(d.join("a\\b.md")).unwrap()),
        ("accent", |d| {
            git(d, &["config", "core.precomposeunicode", "false"]);
            fs::write(d.join("types/cafe\u{301}.yaml"), "entity: Cafe\ndescription: x.\nproperties:\n  id: { type: string, key: true, description: x. }\n").unwrap();
        }, &["written as a sign of its own", "Rename it: types/caf\u{e9}.yaml"], |d| fs::remove_file(d.join("types/cafe\u{301}.yaml")).unwrap()),
        ("linked list", |d| {
            fs::create_dir_all(d.join(".lorefile")).unwrap();
            let _ = fs::remove_file(d.join(".lorefile/tokens.json"));
            fs::write(d.join("data/tokens.json"), "{\"version\":1,\"tokens\":[]}").unwrap();
            symlink(d.join("data/tokens.json"), d.join(".lorefile/tokens.json")).unwrap();
        }, &["tokens.json is a link", "put the file itself there"], |d| fs::remove_file(d.join(".lorefile/tokens.json")).unwrap()),
        ("private link", |d| symlink("glossary.yaml", d.join("private/same.yaml")).unwrap(), &["private/same.yaml is a link"], |d| fs::remove_file(d.join("private/same.yaml")).unwrap()),
    ];
    let s = scratch("reads-back");
    std::thread::scope(|all| cases.iter().enumerate().for_each(|(i, (tag, make, words, right))| drop(all.spawn({
        let at = s.join(i.to_string());
        move || {
            let b = StandIn::start();
            let mut place = Place::of(&b);
            place.env.push(("LOREFILE_TEST_BUCKET_MOST".into(), "300000".into()));
            let says = |said: &str| words.iter().for_each(|w| assert!(said.contains(w), "{}: {}", tag, said));
            // it is there at the first start: that stops, and the bucket stays empty
            let dir = at.join("first/hr");
            restaurant(&dir);
            fs::write(dir.join("README.md"), "The restaurant.\n").unwrap();
            commit_by_hand(&dir, "Start");
            make(&dir);
            commit_by_hand(&dir, "More");
            says(&Server::try_start(&dir, &place, &[]).err().unwrap_or_else(|| panic!("{}: it started", tag)));
            assert!(!b.files().contains_key("hr/current.json"), "{}", tag);
            right(&dir);
            commit_by_hand(&dir, "Put right");
            let a = Server::start(&dir, &place);
            assert!(a.publish("Dana", "Shift"), "{}", tag);
            // it comes later, by hand, under a running server: people read on, nothing is saved, and it is said
            make(&dir);
            commit_by_hand(&dir, "Again");
            wait_for(tag, || a.get("/api/storage", "Dana")["problem"].is_string());
            says(a.get("/api/storage", "Dana")["problem"].as_str().unwrap());
            assert!(a.draft("Dana", "Rota").0 == 503 && a.entities().contains("Shift"), "{}", tag);
            // the bucket is as it was, so a new server has everything that was said to be saved
            let new = Server::start(&at.join("new/hr"), &place);
            assert!(new.entities().contains("Shift") && new.publish("Priya", "Till"), "{}", tag);
            whole(&new.space());
        }
    }))));
    // a clone that has only the end of the history, or not all of its files: a new server could not save
    let full = s.join("full/hr");
    restaurant(&full);
    commit_by_hand(&full, "Start");
    fs::write(full.join("README.md"), "One.\n").unwrap();
    commit_by_hand(&full, "One");
    fs::write(full.join("README.md"), "Two.\n").unwrap();
    commit_by_hand(&full, "Two");
    git(&full, &["config", "uploadpack.allowFilter", "true"]);
    for (how, step) in [("--depth=1", "Run git fetch --unshallow there"), ("--filter=blob:none", "Clone it again without that")] {
        let (b, dir) = (StandIn::start(), s.join(format!("cut{}/hr", how.len())));
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        git(&s, &["clone", "-q", how, &format!("file://{}", full.display()), dir.to_str().unwrap()]);
        let said = Server::try_start(&dir, &Place::of(&b), &[]).err().unwrap_or_else(|| panic!("{}: it started", how));
        assert!(said.contains("is not whole") && said.contains(step) && b.files().is_empty(), "{}", said);
        if how == "--depth=1" {
            git(&dir, &["fetch", "-q", "--unshallow"]);
            drop(Server::start(&dir, &Place::of(&b)));
            assert!(Server::start(&s.join("cut-new/hr"), &Place::of(&b)).publish("Dana", "Shift"));
        }
    }
    // in the history only, and taken out since: a new server never writes it
    let (b, dir) = (StandIn::start(), s.join("past/hr"));
    restaurant(&dir);
    link(&dir);
    commit_by_hand(&dir, "Start");
    fs::remove_file(dir.join("AGENTS.md")).unwrap();
    commit_by_hand(&dir, "Gone");
    let a = Server::start(&dir, &Place::of(&b));
    assert!(a.publish("Dana", "Shift"));
    assert!(Server::start(&s.join("past-new/hr"), &Place::of(&b)).entities().contains("Shift"));
    let _ = fs::remove_dir_all(&s);
}

/// Branches that are one to a Mac, as git on Linux makes them: refused where they are, also when the two were
/// made on two servers.
#[test]
fn branches_that_are_one_to_a_mac_stay_out_of_the_bucket() {
    let (b, s) = (StandIn::start(), scratch("branches"));
    let place = Place::of(&b);
    let dir = s.join("a/hr");
    restaurant(&dir);
    commit_by_hand(&dir, "Start");
    let pack = |names: &[&str]| {
        let tip = git(&dir, &["rev-parse", "main"]);
        fs::write(dir.join(".git/packed-refs"), names.iter().fold("# pack-refs with: peeled fully-peeled sorted \n".to_string(), |t, n| format!("{}{} refs/heads/{}\n", t, tip, n))).unwrap();
    };
    pack(&["Dana/menu", "dana/rota"]);
    let said = Server::try_start(&dir, &place, &[]).err().expect("it started");
    assert!(said.contains("Dana") && said.contains("dana") && said.contains("Rename one of them") && !b.files().contains_key("hr/current.json"), "{}", said);
    pack(&["Dana/menu"]);
    let a = Server::start(&dir, &place);
    let c = Server::start(&s.join("c/hr"), &place);
    // the other server's comes first, and this one doesn't know of it yet
    b.rule(|_| Act::Do);
    git(&a.space(), &["branch", "till"]);
    a.entities();
    git(&c.space(), &["branch", "Till"]);
    c.entities();
    let said = c.get("/api/storage", "Dana")["problem"].as_str().unwrap_or("").to_string();
    assert!(cfg!(target_os = "macos") || said.contains("till") && said.contains("Till"), "{}", said);
    assert!(Server::start(&s.join("new/hr"), &place).publish("Priya", "Shift"));
    let _ = fs::remove_dir_all(&s);
}

/// A folder and its bucket meet again: copied to a second computer, its notes deleted as our own message says,
/// a first start that never heard it went well, a bucket with a new name. Nothing is there twice, and a save
/// that can't go in is put back like any other.
#[test]
fn a_folder_that_meets_its_bucket_again_goes_on_where_it_was() {
    let (b, s) = (StandIn::start(), scratch("again"));
    let place = Place::of(&b);
    let dir = s.join("a/hr");
    restaurant(&dir);
    let log = |d: &Path| fs::read_to_string(d.join(".lorefile/activity.jsonl")).unwrap();
    // a life before the bucket: an ordinary folder, with suggestions that wait
    let first = {
        let b = StandIn::start();
        let mut a = Server::start(&dir, &Place::of(&b));
        let claude = token(&dir, "claude", &place);
        assert!(a.publish("Dana", "Shift"));
        let ids: Vec<String> = ["patron", "diner", "eater", "guest", "covers", "regular"].iter().map(|w| a.suggest(&claude, w)).collect();
        a.kill();
        fs::remove_dir_all(dir.join(".lorefile/bucket")).unwrap();
        ids
    };
    let lines = log(&dir);
    copy_dir(&dir, &s.join("c/hr"));
    // the first start's swap goes in, and nobody hears of it
    b.lose_the_next_swap();
    assert!(Server::try_start(&dir, &place, &[]).is_err());
    assert!(b.files().contains_key("hr/current.json"));
    b.well();
    let mut a = Server::start(&dir, &place);
    assert_eq!(log(&dir), lines, "a lost answer");
    // the copy, on a second computer
    let mut c = Server::start(&s.join("c/hr"), &place);
    assert_eq!((log(&dir), log(&c.space())), (lines.clone(), lines.clone()), "a copied folder");
    // saves that can't go in, about files both had before they met: put back, and the server goes on
    let not_now = |x: &Server, id: &str| x.page("/api/proposals/dismiss", "Dana", json!({ "id": id, "why": "no" }));
    let fails = |x: &Server, id: &str| {
        b.rule(|c| if c.write && c.file.ends_with("current.json") { Act::Say(403) } else { Act::Do });
        let (st, j) = not_now(x, id);
        assert!(st == 503 && j["error"].as_str().unwrap().contains("role Storage Object User"), "{}", j);
        b.well();
        assert_eq!(x.card(id)["status"], "pending");
        let (st, j) = not_now(x, id);
        assert_eq!(st, 200, "{}", j);
    };
    fails(&a, &first[0]);
    fails(&c, &first[1]);
    // both at once, on one card
    let seen = c.get(&format!("/api/proposals/{}/review", first[2]), "Priya")["fingerprint"].clone();
    let said = at_once(vec![Box::new(|| not_now(&a, &first[2]).0) as Box<dyn FnOnce() -> u16 + Send>, Box::new(|| c.page("/api/proposals/accept", "Priya", json!({ "id": first[2], "seen": seen })).0)]);
    assert_eq!(said.iter().filter(|s| **s == 200).count(), 1, "{:?}", said);
    assert!(a.publish("Dana", "Rota") && c.publish("Priya", "Till"));
    a.entities();
    assert_eq!(log(&a.space()), log(&c.space()));
    // its notes deleted, with the server stopped
    c.kill();
    let lines = log(&c.space());
    fs::remove_dir_all(c.space().join(".lorefile/bucket")).unwrap();
    let mut c = Server::start(&c.dir.clone(), &place);
    assert_eq!(log(&c.space()), lines, "its notes deleted");
    fails(&c, &first[3]);
    // the copies it puts back from are gone: they come from the bucket
    fs::remove_dir_all(c.space().join(".lorefile/bucket/files")).unwrap();
    fails(&c, &first[4]);
    // without them and without the bucket it says what to do, and goes on by itself when it can
    fs::remove_dir_all(c.space().join(".lorefile/bucket/files")).unwrap();
    b.rule(|c| if c.write && c.file.ends_with("current.json") || !c.write && !c.file.ends_with("current.json") { Act::Say(403) } else { Act::Do });
    let (st, j) = not_now(&c, &first[5]);
    assert!(st == 503 && j["error"].as_str().unwrap().contains("move the folder away, and start again with an empty one"), "{}", j);
    c.kill();
    let said = Server::try_start(&c.dir.clone(), &place, &[]).err().unwrap();
    assert!(said.contains("move the folder away, and start again with an empty one"), "{}", said);
    b.well();
    let mut c = Server::start(&c.dir.clone(), &place);
    assert_eq!(not_now(&c, &first[5]).0, 200);
    // the bucket has a new name
    a.entities();
    a.kill();
    c.kill();
    for (name, bytes) in b.files() {
        b.put(&name.replacen("hr/", "staff/", 1), &bytes);
    }
    let lines = log(&c.space());
    let moved = Place { address: "gs://restaurant/staff".into(), ..place.clone() };
    let c = Server::start(&c.dir.clone(), &moved);
    assert_eq!(log(&c.space()), lines, "a bucket with a new name");
    assert!(c.publish("Priya", "Table"));
    assert_eq!(log(&Server::start(&s.join("new/hr"), &moved).space()), log(&c.space()));
    let _ = fs::remove_dir_all(&s);
}

/// A private file changed by hand: its save goes in, and nobody hears of it for a while. It is the same on
/// both sides then, and nothing to stop for; nor is a commit made with git.
#[test]
fn the_same_change_on_both_sides_is_no_clash() {
    let (b, s) = (StandIn::start(), scratch("same"));
    let place = Place::of(&b);
    restaurant(&s.join("a/hr"));
    let mut a = Server::start(&s.join("a/hr"), &place);
    a.entities();
    for (n, by_hand) in ["private/glossary.yaml", "glossary.yaml"].iter().enumerate() {
        b.lose_the_next_swap();
        let text = fs::read_to_string(a.space().join(by_hand)).unwrap() + &format!("  - term: night rate {}\n    means: Customer\n", n);
        fs::write(a.space().join(by_hand), text).unwrap();
        commit_by_hand(&a.space(), "By hand");
        a.entities();
        wait_for(by_hand, || {
            a.http("GET", "/api/summary", &[("Authorization", &format!("Bearer {}", TOKEN))], None);
            b.reached(Act::DoAndCut) && a.get("/api/storage", "Dana")["problem"].is_string()
        });
        b.well();
        if n == 1 {
            a.kill();
            a = Server::start(&a.dir.clone(), &place);
        }
        let (st, j) = a.draft("Sam", &format!("Shift{}", n));
        assert_eq!(st, 200, "{}: {}", by_hand, j);
        assert!(a.get("/api/storage", "Dana")["problem"].is_null());
    }
    let new = Server::start(&s.join("new/hr"), &place);
    for f in ["private/glossary.yaml", "glossary.yaml", ".lorefile/activity.jsonl"] {
        assert_eq!(fs::read(new.space().join(f)).unwrap(), fs::read(a.space().join(f)).unwrap(), "{}", f);
    }
    let _ = fs::remove_dir_all(&s);
}

/// How long people wait to read while somebody's save gets no answer. And a server that was killed in a save
/// leaves no lock that the next one waits for.
#[test]
fn reading_waits_a_few_seconds_at_most_for_a_save_that_gets_no_answer() {
    let (b, s) = (StandIn::start(), scratch("waits"));
    let place = Place::of(&b);
    restaurant(&s.join("a/hr"));
    let mut a = Server::start(&s.join("a/hr"), &place);
    assert_eq!(a.draft("Sam", "Shift").0, 200);
    let cookie = a.cookie();
    for (tag, act, most) in [("uploads get no answer", Act::Hang, 12), ("the bucket is busy", Act::Say(429), 20)] {
        b.rule(move |c| if c.write { act } else { Act::Do });
        let slowest = std::thread::scope(|t| {
            let save = t.spawn(|| a.http("POST", "/api/draft/publish", &[("X-Lorefile", "page"), ("X-Lorefile-Me", "Sam"), ("Cookie", &cookie)], Some(&json!({}))));
            wait_for(tag, || b.reached(act));
            let mut slowest = Duration::ZERO;
            while !save.is_finished() {
                let since = Instant::now();
                assert_eq!(a.http("GET", "/api/summary", &[("Cookie", &cookie)], None).0, 200);
                slowest = slowest.max(since.elapsed());
            }
            let (st, j) = save.join().unwrap();
            assert!(st == 503 && j["written"] == false, "{} {}", st, j);
            slowest
        });
        println!("{}: the slowest read took {:?}", tag, slowest);
        assert!(slowest < Duration::from_secs(most), "{}: {:?}", tag, slowest);
        b.well();
    }
    a.kill();
    for lock in ["trust.lock", "decide.lock", "commit.lock", "team.lock", "tokens.lock"] {
        // a process that is gone by now
        let gone = std::process::Command::new("true").spawn().map(|mut c| (c.id(), c.wait())).unwrap().0;
        fs::write(a.space().join(".lorefile").join(lock), if lock == "team.lock" { String::new() } else { gone.to_string() }).unwrap();
    }
    let a = Server::start(&a.dir.clone(), &place);
    let since = Instant::now();
    let (st, j) = a.page("/api/draft/publish", "Sam", json!({}));
    assert_eq!(st, 200, "{}", j);
    assert!(since.elapsed() < Duration::from_secs(10), "it waited {:?} for a server that is gone", since.elapsed());
    let _ = fs::remove_dir_all(&s);
}

/// A copy of a folder, started as a second server: who is only on its own lists is named, all in one message,
/// with one line that takes them off, pasted as it is, also when the folder's path has a space in it. And
/// another space is told apart by its `main` first, whatever its drafts are called.
#[test]
fn a_folder_with_people_of_its_own_is_told_all_of_them_at_once() {
    let (b, s) = (StandIn::start(), scratch("own-people"));
    let place = Place::of(&b);
    let dir = s.join("a/hr");
    restaurant(&dir);
    let a = Server::start(&dir, &place);
    assert_eq!(a.draft("Sam", "Rota").0, 200);
    drop(a);
    let copy = s.join("copy of it/hr");
    copy_dir(&dir, &copy);
    fs::remove_dir_all(copy.join(".lorefile/bucket")).unwrap();
    for (op, name) in [("team", "Lee"), ("team", "Zoe O'Hara"), ("token", "nightly")] {
        let o = command(&[op, "add", name, "--dir", copy.to_str().unwrap()], &place).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let said = Server::try_start(&copy, &place, &[]).err().expect("it started");
    assert!(said.contains("Lee, Zoe O'Hara and the token nightly are on this folder's own lists") && said.contains("add them again only if none does"), "{}", said);
    let commands = said.split_once("take them off here: ").unwrap().1.split_once("  They come back").unwrap().0;
    let o = shell(commands, &place);
    assert!(o.status.success(), "{}: {}", commands, String::from_utf8_lossy(&o.stderr));
    drop(Server::start(&copy, &place));
    // another space, with a draft of Sam's too
    let other = s.join("other/hr");
    restaurant(&other);
    fs::write(other.join("glossary.yaml"), "terms:\n  - term: cook\n    means: Customer\n").unwrap();
    commit_by_hand(&other, "Another start");
    git(&other, &["branch", "drafts/sam"]);
    let said = Server::try_start(&other, &place, &[]).err().expect("it started");
    assert!(said.contains("hold two different spaces (main went two ways)"), "{}", said);
    let _ = fs::remove_dir_all(&s);
}

/// A git that was killed left its lock, so a refused save can't be taken out of the folder yet. Whatever else
/// comes in meanwhile, the rest of that save is nobody's change: it goes once the lock does, or the server is
/// started again.
#[test]
fn a_refused_save_stays_refused_while_git_is_stuck() {
    for restart in [false, true] {
        let (b, s) = (StandIn::start(), scratch(&format!("stuck-git-{}", restart)));
        let place = Place::of(&b);
        restaurant(&s.join("a/hr"));
        let (a, mut c) = (Server::start(&s.join("a/hr"), &place), Server::start(&s.join("c/hr"), &place));
        let link = a.page("/api/team", "Dana", json!({ "name": "Sam" })).1["added"]["token"].as_str().unwrap().to_string();
        c.entities();
        assert_eq!(c.draft("Dana", "Shift").0, 200);
        let (main, lock) = (git(&c.space(), &["rev-parse", "main"]), c.space().join(".git/index.lock"));
        fs::write(&lock, "").unwrap();
        let (st, j) = c.page("/api/draft/publish", "Dana", json!({}));
        assert!(st == 503 && j["error"].as_str().unwrap().contains("Start this server again"), "{} {}", st, j);
        // Sam signs in on the other server, and that news comes in here
        a.http("GET", &format!("/?token={}", link), &[], None);
        assert!(a.publish("Priya", "Till"));
        c.entities();
        if restart {
            c.kill();
            c = Server::start(&c.dir.clone(), &place);
        } else {
            fs::remove_file(&lock).unwrap();
        }
        assert!(c.entities().contains("Till") && !c.entities().contains("Shift"));
        assert!(c.get("/api/storage", "Dana")["problem"].is_null());
        assert_eq!(git(&c.space(), &["status", "--porcelain"]), "");
        assert_ne!(git(&c.space(), &["rev-parse", "main"]), main);
        let (st, j) = c.page("/api/draft/publish", "Dana", json!({}));
        assert!(st == 200 || j["error"].as_str().unwrap().contains("Update"), "{} {}", st, j);
        let _ = fs::remove_dir_all(&s);
    }
}

/// Saved from the page or by a script: what the bucket can't have is refused, and nothing is written.
#[test]
fn a_name_the_bucket_cannot_have_is_refused_at_the_edit() {
    let (b, s) = (StandIn::start(), scratch("edit-names"));
    let place = Place::of(&b);
    restaurant(&s.join("hr"));
    let a = Server::start(&s.join("hr"), &place);
    for (file, words) in [("private/pay/data/x.yaml", "a folder named data"), ("words/git~1/x.yaml", "read as .git or .lorefile"), ("private/git~1/x.yaml", "read as .git or .lorefile"), ("private/Thumbs.db/y.yaml", "named like a computer's own file")] {
        for mark in ["page", "write"] {
            let (st, j) = a.http("POST", "/api/edit", &[("X-Lorefile", mark), ("X-Lorefile-Me", "Dana"), ("Cookie", &a.cookie())], Some(&json!({ "file": file, "content": "terms:\n  - term: night rate\n    means: Customer\n" })));
            assert!(st != 200 && j.to_string().contains(words), "{} {}: {} {}", file, mark, st, j);
            assert!(!a.space().join(file).exists());
        }
    }
    assert!(a.publish("Dana", "Shift"));
    assert!(!String::from_utf8(b.files()["hr/current.json"].clone()).unwrap().contains("x.yaml"));
    let _ = fs::remove_dir_all(&s);
}

/// The server's key in the folder it saves would go into the history, the bucket and GitHub.
#[test]
fn a_key_file_in_the_folder_stops_the_start() {
    let (b, s) = (StandIn::start(), scratch("key-inside"));
    let dir = s.join("hr");
    restaurant(&dir);
    fs::write(dir.join("key.json"), "{\"made\": \"up\"}").unwrap();
    std::os::unix::fs::symlink(dir.join("key.json"), s.join("to-the-key")).unwrap();
    // (an env file with a space after the `=`: the sign-in doesn't mind it, so neither may this)
    for key in [dir.join("key.json").display().to_string(), s.join("to-the-key").display().to_string(), format!(" {}\n", dir.join("key.json").display())] {
        let mut place = Place::of(&b);
        place.env.push(("GOOGLE_APPLICATION_CREDENTIALS".into(), key));
        let said = Server::try_start(&dir, &place, &[]).err().expect("it started");
        assert!(said.contains("Move the key out of the folder") && !said.contains("made"), "{}", said);
        assert!(b.files().is_empty() && !dir.join(".git").exists(), "nothing was committed or saved");
    }
    fs::rename(dir.join("key.json"), s.join("key.json")).unwrap();
    let mut place = Place::of(&b);
    place.env.push(("GOOGLE_APPLICATION_CREDENTIALS".into(), s.join("key.json").display().to_string()));
    drop(Server::start(&dir, &place));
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
    let mine = fs::read_to_string(a.space().join("glossary.yaml")).unwrap() + "  - term: by hand\n    means: Customer\n";
    fs::write(a.space().join("glossary.yaml"), &mine).unwrap();
    assert!(c.publish("Priya", "Shift"));
    assert!(!a.entities().contains("Shift"), "the news stay out");
    let (st, j) = a.draft("Dana", "Rota");
    assert!(st == 503 && j["error"].as_str().unwrap().contains("glossary.yaml was changed in the folder"), "{} {}", st, j);
    assert!(a.get("/api/storage", "Dana")["problem"].as_str().unwrap().contains("git add glossary.yaml"));
    assert_eq!(fs::read_to_string(a.space().join("glossary.yaml")).unwrap(), mine);
    // undone, the news come in
    git(&a.space(), &["checkout", "--", "glossary.yaml"]);
    assert!(a.entities().contains("Shift"));
    // committed with git, it is saved like any change
    fs::write(a.space().join("glossary.yaml"), &mine).unwrap();
    git(&a.space(), &["commit", "-qam", "By hand"]);
    a.entities();
    c.entities();
    assert_eq!(fs::read_to_string(c.space().join("glossary.yaml")).unwrap(), mine);
    // a note beside the space is nobody's business
    fs::write(a.space().join("notes.txt"), "mine").unwrap();
    assert!(a.publish("Dana", "Rota"));
    assert!(a.space().join("notes.txt").exists());
    // committed here while the bucket went another way: both stay as they are, and people are told
    b.rule(|c| if c.write { Act::Do } else { Act::Say(304) });
    fs::write(a.space().join("glossary.yaml"), mine.replace("by hand", "by my hand")).unwrap();
    git(&a.space(), &["commit", "-qam", "By my hand"]);
    let my = git(&a.space(), &["rev-parse", "main"]);
    drop(a);
    b.well();
    assert!(c.publish("Priya", "Till"));
    let a = Server::start(&s.join("a/hr"), &place);
    let (st, j) = a.draft("Dana", "Table");
    assert!(st == 503 && j["error"].as_str().unwrap().starts_with("main was changed in the folder"), "{} {}", st, j);
    assert_eq!(git(&a.space(), &["rev-parse", "main"]), my);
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
        assert_eq!(now()["branches"]["main"]["tip"], git(&a.space(), &["rev-parse", "main"]), "{}", what);
        assert_eq!(git(&a.space(), &["status", "--porcelain"]), "", "{}", what);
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
    assert!(fs::read_to_string(a.space().join("glossary.yaml")).unwrap().contains("covers"));
    press("an AI app's token revoked", "/api/tokens/claude/revoke", "Dana", json!({}));
    // another server has all of it
    let c = Server::start(&s.join("new/hr"), &place);
    assert_eq!(git(&c.space(), &["for-each-ref", "refs/heads"]), git(&a.space(), &["for-each-ref", "refs/heads"]));
    assert_eq!(c.get("/api/activity", "Dana"), a.get("/api/activity", "Dana"));
    assert_eq!(c.tool(&claude, "search", json!({ "query": "client" })).0, 401, "revoked everywhere");
    assert!(c.entities().contains("Table"));
    whole(&c.space());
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
    assert!(!dir_has(&a.space(), "types/rota.yaml"));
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
    let main = git(&a.space(), &["rev-parse", "main"]);
    git(&a.space(), &["reset", "-q", "--hard", "HEAD~1"]);
    let (st, j) = a.draft("Sam", "Till");
    assert!(st == 503 && j["error"].as_str().unwrap().contains(&format!("git reset --hard {}", main)), "{} {}", st, j);
    assert!(cut.entities().contains("Rota"));
    git(&a.space(), &["reset", "-q", "--hard", &main]);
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
    let access = allow(a, &a.cookie());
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
        assert!(git(&third.space(), &["branch", "--contains", c]).contains("main"), "{} is in everybody's main", c);
    }
    let _ = fs::remove_dir_all(&s);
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
        for (n, after) in [50, 200, 400, 700, 850, 950, 1050, 1600].into_iter().enumerate() {
            let mut a = Server::start(&s.join("hr"), p);
            let name = format!("Thing{}", n);
            assert_eq!(a.draft("Sam", &name).0, 200);
            // signed in before the clock starts: on a real bucket that takes a while of its own
            let cookie = a.cookie();
            let said = std::thread::scope(|t| {
                let (port, dir) = (a.port, a.dir.clone());
                let asked = t.spawn(move || {
                    let began = Instant::now();
                    let srv = std::mem::ManuallyDrop::new(Server { child: Command::new("true").spawn().unwrap(), port, dir });
                    let (said, _) = srv.http("POST", "/api/draft/publish", &[("X-Lorefile", "page"), ("X-Lorefile-Me", "Sam"), ("Cookie", &cookie)], Some(&json!({})));
                    println!("  answered {} after {:?}", said, began.elapsed());
                    said
                });
                std::thread::sleep(Duration::from_millis(after));
                a.kill();
                asked.join().unwrap()
            });
            let (same, new) = (Server::start(&a.dir, p), Server::start(&s.join(format!("new{}/hr", n)), p));
            let went_in = new.entities().contains(&name);
            println!("  killed after {} ms: {}", after, if went_in { "published" } else { "not published" });
            assert!(went_in || said != 200, "the page was told it is published, and the bucket doesn't have it");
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
