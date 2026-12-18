//! "This answer is wrong" (specs/2026-12-16-usage-and-flags.md, Part 2, 0.4.22), end to end with the real program.
//! Priya Shah's ChatGPT said Globex sends data daily; it is weekly. She flags the answer on the page, Sam Lee (who
//! owns the source) sees it first in Needs you, and closes it: fixed, or right as it is (a decision on the source),
//! or not about a definition. Every name is made up.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use support::StandIn;

const NOTE: &str = "It said Globex sends data daily. Globex sends it weekly, on Mondays.";

/// Acme's space: Globex's source and five entities, all owned by Sam Lee, and a private one.
fn acme(dir: &Path) {
    for d in ["types", "sources", "private"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\ndescription: Acme's partners and the data they send.\n").unwrap();
    for e in ["Partner", "Brand", "Campaign", "Channel", "Region"] {
        // Partner's rows are in Globex's file (where_is answers with its flag_at)
        let source = if e == "Partner" { "source: { connection: globex_weekly, table: partners, key: partner_id }\n" } else { "" };
        fs::write(dir.join(format!("types/{}.yaml", e.to_lowercase())), format!("entity: {}\ndescription: One {} of Acme's.\nowner: Sam Lee\nproperties:\n  {}_id: {{ type: string, key: true, description: Its id. }}\n{}", e, e.to_lowercase(), e.to_lowercase(), source)).unwrap();
    }
    fs::write(dir.join("sources/globex.yaml"), "connection: globex_weekly\nkind: csv\npath: data\ndescription: Globex's impressions file. Refreshed every day.\nowner: Sam Lee\n").unwrap();
    fs::write(dir.join("private/payroll.yaml"), "entity: PayrollRun\ndescription: Each month's pay.\nproperties:\n  run_id: { type: string, key: true, description: Its id. }\n").unwrap();
}

fn plain() -> Place {
    Place { address: String::new(), env: Vec::new() }
}

fn text_of(r: &Json) -> Json {
    serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap_or("")).unwrap_or(Json::Null)
}

fn flags(srv: &Server, who: &str) -> Json {
    srv.get("/api/flags", who)
}

/// The space's warnings, by code, as `lorefile validate` says them.
fn warnings(dir: &Path) -> Vec<String> {
    let out = command(&["--json", "validate", "--no-examples", "--dir", dir.to_str().unwrap()], &plain()).output().unwrap();
    let mut codes: Vec<String> = serde_json::from_slice::<Json>(&out.stdout).unwrap()["diagnostics"].as_array().cloned().unwrap_or_default().iter().map(|d| d["code"].as_str().unwrap_or("").to_string()).collect();
    codes.sort();
    codes
}

fn status(dir: &Path) -> String {
    git(dir, &["status", "--porcelain"])
}

#[test]
fn priyas_flag_from_the_answer_to_fixed() {
    let s = scratch("flags-priya");
    let dir = s.join("acme");
    acme(&dir);
    commit_by_hand(&dir, "Acme's space");
    let srv = Server::start(&dir, &plain());
    // the answer ChatGPT read: the source, with the link to the page and the one to flag it
    let (st, r) = srv.tool(AGENT, "describe", json!({ "name": "globex_weekly" }));
    assert_eq!(st, 200, "{}", r);
    let d = text_of(&r);
    let flag_at = d["flag_at"].as_str().unwrap_or_else(|| panic!("no flag_at: {}", d));
    assert!(flag_at.ends_with("/s/acme/?flag=source:globex_weekly") && d["open_at"].is_string(), "{}", d);
    assert!(d.get("flagged").is_none());
    // the other three answers that name one definition carry it too
    let (_, r) = srv.tool(AGENT, "where_is", json!({ "type": "Partner" }));
    assert!(text_of(&r)["flag_at"].as_str().is_some_and(|l| l.ends_with("?flag=entity:Partner")), "{}", r);
    // the instructions say what to do with it
    let (_, init) = srv.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT))], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
    assert!(init["result"]["instructions"].as_str().unwrap_or("").contains("`flag_at`"), "{}", init);

    // Priya flags it on the page: the names the link gave, and one that isn't there (left out without a word)
    let names = srv.get("/api/flags?names=source:globex_weekly,entity:partner,entity:Nobody", "Priya Shah");
    assert_eq!(names["names"], json!([{ "kind": "source", "name": "globex_weekly", "owner": "Sam Lee" }, { "kind": "entity", "name": "Partner", "owner": "Sam Lee" }]), "{}", names);
    let (st, j) = srv.page("/api/flags", "Priya Shah", json!({ "note": NOTE, "about": ["source:globex_weekly", "entity:Partner", "entity:Nobody"] }));
    assert_eq!(st, 200, "{}", j);
    let id = j["flag"]["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("f-") && j["flag"]["by"] == "Priya Shah" && j["flag"]["about"].as_array().unwrap().len() == 2, "{}", j);
    assert_eq!(status(&dir), "", "a flag is no change to the space's files");
    assert!(dir.join(format!(".lorefile/flags/{}.json", id)).is_file());
    // no name, no flag
    let (st, j) = srv.http("POST", "/api/flags", &[("X-Lorefile", "page"), ("Cookie", &srv.cookie())], Some(&json!({ "note": NOTE, "about": ["entity:Partner"] })));
    assert_eq!((st, j["name_needed"].as_bool()), (400, Some(true)), "{}", j);

    // the owner's AI hears of it: needs_you lists it with the note, describe says "flagged" without it
    let (_, r) = srv.tool(AGENT, "needs_you", json!({}));
    let needs = text_of(&r);
    let g = needs["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "flags").cloned().unwrap_or_else(|| panic!("{}", needs));
    assert_eq!((g["total"].as_u64(), g["words"].as_str()), (Some(1), Some("Answers flagged as wrong")));
    assert!(g["rows"][0]["note"].as_str().unwrap().contains("weekly, on Mondays") && g["rows"][0]["id"] == id.as_str(), "{}", g);
    let (_, r) = srv.tool(AGENT, "describe", json!({ "name": "globex_weekly" }));
    let d = text_of(&r);
    assert!(d["flagged"].as_str().is_some_and(|w| w.starts_with("A person flagged an answer that used this as wrong on ")), "{}", d);
    assert!(!d.to_string().contains("Mondays"), "the note stays out of describe");
    // Sam owns both: his list has it, marked his; the page's summary counts it in Needs you
    let open = flags(&srv, "Sam Lee");
    assert_eq!((open["open"].as_array().unwrap().len(), open["open"][0]["yours"].as_bool(), open["may_close"].as_bool()), (1, Some(true), Some(true)), "{}", open);
    let sum = srv.get("/api/summary", "Sam Lee");
    assert!(sum["needs"]["groups"].as_array().unwrap().iter().any(|g| g["kind"] == "flags" && g["total"] == 1), "{}", sum["needs"]);

    // Sam fixes the description on his branch and publishes it: the flag says the source changed since
    let (st, j) = srv.page("/api/patch", "Sam Lee", json!({ "op": "set_source_info", "connection": "globex_weekly", "description": "Sent every Monday. The file check runs daily." }));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = srv.page("/api/draft/publish", "Sam Lee", json!({}));
    assert_eq!((st, j["written"].as_bool()), (200, Some(true)), "{}", j);
    let open = flags(&srv, "Sam Lee");
    let about = &open["open"][0]["about"];
    assert_eq!((about[0]["name"].as_str(), about[0]["changed"].as_bool(), about[1]["changed"].as_bool()), (Some("globex_weekly"), Some(true), None), "{}", open);
    // It's fixed
    let (st, j) = srv.page("/api/flags/close", "Sam Lee", json!({ "id": id, "state": "fixed" }));
    assert_eq!((st, j["flag"]["state"].as_str()), (200, Some("fixed")), "{}", j);
    let (st, j) = srv.page("/api/flags/close", "Sam Lee", json!({ "id": id, "state": "fixed" }));
    assert_eq!(st, 409, "once: {}", j);
    let (_, r) = srv.tool(AGENT, "describe", json!({ "name": "globex_weekly" }));
    assert!(text_of(&r).get("flagged").is_none());
    // Priya sees what became of it, under Recently closed
    let mine = flags(&srv, "Priya Shah");
    assert!(mine["open"].as_array().unwrap().is_empty());
    assert_eq!((mine["recent"][0]["state"].as_str(), mine["recent"][0]["closed_by"].as_str()), (Some("fixed"), Some("Sam Lee")), "{}", mine);
    assert_eq!(status(&dir), "");
    // the activity log says both
    let log = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    assert!(log.contains(&format!("flagged an answer as wrong ({})", id)) && log.contains(&format!("closed flag {}: fixed", id)), "{}", log);
    assert!(!log.contains("Mondays"), "the note is no activity line");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn right_as_it_is_is_a_decision_that_closes_the_flag_once_it_is_on_main() {
    let s = scratch("flags-right");
    let dir = s.join("acme");
    acme(&dir);
    commit_by_hand(&dir, "Acme's space");
    let before = warnings(&dir);
    let srv = Server::start(&dir, &plain());
    let (st, j) = srv.page("/api/flags", "Priya Shah", json!({ "note": NOTE, "about": "source:globex_weekly" }));
    assert_eq!(st, 200, "{}", j);
    let id = j["flag"]["id"].as_str().unwrap().to_string();
    // Sam says why it is right, as a decision on the source: an ordinary edit, on his branch
    let (st, j) = srv.page("/api/patch", "Sam Lee", json!({ "op": "add_decision", "kind": "source", "name": "globex_weekly", "decided": { "by": "Sam Lee", "at": "2026-12-16", "statement": "Globex moved to daily delivery on 9 Dec.", "status": "decided", "extra": { "answers_flag": id } } }));
    assert_eq!((st, j["written"].as_bool()), (200, Some(true)), "{}", j);
    let (st, j) = srv.page("/api/flags/close", "Sam Lee", json!({ "id": id, "state": "right", "why": "Globex moved to daily delivery on 9 Dec." }));
    assert_eq!(st, 200, "{}", j);
    assert_eq!((j["flag"]["state"].as_str(), j["flag"]["answers"][0]["by"].as_str()), (Some("open"), Some("Sam Lee")), "answered, not yet published: {}", j);
    let (_, r) = srv.tool(AGENT, "describe", json!({ "name": "globex_weekly" }));
    assert!(text_of(&r)["flagged"].is_string(), "main has no answer yet");
    // published: on main, the flag is right as it is, by Sam
    let (st, j) = srv.page("/api/draft/publish", "Sam Lee", json!({}));
    assert_eq!((st, j["written"].as_bool()), (200, Some(true)), "{}", j);
    let one = srv.get(&format!("/api/flags?id={}", id), "Priya Shah");
    assert_eq!((one["flag"]["state"].as_str(), one["flag"]["closed_by"].as_str(), one["flag"]["why"].as_str()), (Some("right"), Some("Sam Lee"), Some("Globex moved to daily delivery on 9 Dec.")), "{}", one);
    let (_, r) = srv.tool(AGENT, "describe", json!({ "name": "globex_weekly" }));
    let d = text_of(&r);
    assert!(d.get("flagged").is_none() && d.to_string().contains("Globex moved to daily delivery on 9 Dec."), "the next AI reads the why: {}", d);
    // one decision, with its extra; no new warning
    let yaml = fs::read_to_string(dir.join("sources/globex.yaml")).unwrap();
    assert_eq!(yaml.matches("answers_flag").count(), 1, "{}", yaml);
    drop(srv);
    assert_eq!(warnings(&dir), before);
    let _ = fs::remove_dir_all(&s);
}

/// A server started without --allow-edit: anyone signed in may flag, nobody closes. One person may have 20 open.
#[test]
fn a_read_only_server_takes_flags_up_to_twenty_and_closes_none() {
    let s = scratch("flags-ro");
    let dir = s.join("acme");
    acme(&dir);
    let srv = read_only(&dir);
    let defs = ["source:globex_weekly", "entity:Partner", "entity:Brand", "entity:Campaign", "entity:Channel", "entity:Region"];
    let mut sets: Vec<Vec<&str>> = defs.iter().map(|d| vec![*d]).collect();
    for i in 0..defs.len() {
        for j in i + 1..defs.len() {
            sets.push(vec![defs[i], defs[j]]);
        }
    }
    let mut first = String::new();
    for (n, set) in sets.iter().take(20).enumerate() {
        let (st, j) = srv.page("/api/flags", "Priya Shah", json!({ "note": format!("Wrong, number {}.", n), "about": set }));
        assert_eq!(st, 200, "{}: {}", n, j);
        if n == 0 {
            first = j["flag"]["id"].as_str().unwrap().to_string();
        }
    }
    let (st, j) = srv.page("/api/flags", "Priya Shah", json!({ "note": "One more.", "about": sets[20] }));
    assert_eq!(st, 429, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("20 open flags"), "{}", j);
    // a repeat on the same definitions joins the first
    let (st, j) = srv.page("/api/flags", "Priya Shah", json!({ "note": "Still daily today.", "about": sets[0] }));
    assert_eq!((st, j["joined"].as_bool(), j["flag"]["id"].as_str()), (200, Some(true), Some(first.as_str())), "{}", j);
    // somebody else may still flag
    assert_eq!(srv.page("/api/flags", "Sam Lee", json!({ "note": "Mine.", "about": sets[20] })).0, 200);
    let list = flags(&srv, "Sam Lee");
    assert_eq!((list["open"].as_array().unwrap().len(), list["may_close"].as_bool()), (21, Some(false)));
    let (st, j) = srv.page("/api/flags/close", "Sam Lee", json!({ "id": first, "state": "fixed" }));
    assert_eq!(st, 403, "{}", j);
    let _ = fs::remove_dir_all(&s);
}

/// An AI app whose token may not read private definitions: a flag only on a private one is not in its Needs you,
/// and a flag on a private and a shown one says "a private definition".
#[test]
fn an_ai_that_may_not_see_private_definitions_never_reads_their_names_in_a_flag() {
    let s = scratch("flags-private");
    let dir = s.join("acme");
    acme(&dir);
    let srv = Server::start(&dir, &plain());
    let claude = token(&dir, "claude", &plain());
    assert_eq!(srv.page("/api/flags", "Priya Shah", json!({ "note": "Pay runs are monthly.", "about": ["entity:PayrollRun"] })).0, 200);
    assert_eq!(srv.page("/api/flags", "Priya Shah", json!({ "note": "Both were wrong.", "about": ["entity:PayrollRun", "entity:Partner"] })).0, 200);
    let (_, r) = srv.tool(&claude, "needs_you", json!({}));
    let text = r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(!text.contains("PayrollRun") && !text.contains("monthly"), "{}", text);
    let needs: Json = serde_json::from_str(&text).unwrap();
    let g = needs["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "flags").cloned().unwrap();
    assert_eq!(g["total"], 1, "{}", g);
    assert!(g["rows"][0]["on"].as_str().unwrap().contains("a private definition"), "{}", g);
    // the owner's own AI sees both
    let (_, r) = srv.tool(AGENT, "needs_you", json!({ "include_private": true }));
    let all = text_of(&r);
    assert_eq!(all["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "flags").map(|g| g["total"].clone()), Some(json!(2)), "{}", all);
    let _ = fs::remove_dir_all(&s);
}

/// The bucket carries the flags: one filed on one server is in the other's Needs you, and closing it on one closes
/// it on both.
#[test]
fn a_flag_filed_on_one_server_of_a_bucket_is_in_the_others_needs_you() {
    let (b, s) = (StandIn::start(), scratch("flags-bucket"));
    let place = Place::of(&b);
    let (one, two) = (s.join("one/acme"), s.join("two/acme"));
    acme(&one);
    let a = Server::start(&one, &place);
    let (st, j) = a.page("/api/flags", "Priya Shah", json!({ "note": NOTE, "about": ["source:globex_weekly"] }));
    assert_eq!(st, 200, "{}", j);
    let id = j["flag"]["id"].as_str().unwrap().to_string();
    // kept by a plain name, which a Lorefile from before flags leaves alone
    assert!(b.files().iter().any(|(name, bytes)| name.ends_with("current.json") && String::from_utf8_lossy(bytes).contains(&format!("\"flag-{}.json\"", id))), "current.json names the flag");
    // server two starts on an empty folder, which is laid out as a workspace (workspace in a bucket, decision 9): the
    // bucket's space is its first space, in a folder named by the address's last part (gs://restaurant/hr → hr/)
    let c = Server::start(&two, &place);
    let seen = in_the_end_flags(&c, &id);
    assert_eq!(seen["open"][0]["note"].as_str(), Some(NOTE));
    assert!(two.join(format!("hr/.lorefile/flags/{}.json", id)).is_file(), "the flag is in the space's folder");
    assert!(!two.join(".lorefile/flags").exists(), "and none is at the workspace's top");
    let (st, j) = c.page("/api/flags/close", "Sam Lee", json!({ "id": id, "state": "aside", "why": "The AI misread a correct definition." }));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = a.page("/api/flags/close", "Sam Lee", json!({ "id": id, "state": "fixed" }));
    assert_eq!(st, 409, "two servers closing one flag leave one outcome: {}", j);
    assert_eq!(a.get(&format!("/api/flags?id={}", id), "Priya Shah")["flag"]["state"].as_str(), Some("aside"));
    let _ = fs::remove_dir_all(&s);
}

fn in_the_end_flags(srv: &Server, id: &str) -> Json {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let j = srv.get("/api/flags", "Sam Lee");
        if j["open"].as_array().is_some_and(|o| o.iter().any(|f| f["id"] == id)) {
            return j;
        }
        assert!(Instant::now() < until, "the flag never came: {}", j);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A server of this folder started without --allow-edit.
fn read_only(dir: &Path) -> Server {
    let log = dir.with_extension("ro.log");
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let out = fs::File::create(&log).unwrap();
        let mut child = command(&["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples"], &plain()).stdout(Stdio::null()).stderr(out).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let ended = child.try_wait().unwrap().is_some();
            let said = fs::read_to_string(&log).unwrap_or_default();
            if said.contains("Open    http") && !ended {
                return Server { child, port, dir: dir.to_path_buf() };
            }
            if ended || Instant::now() > until {
                let _ = child.kill();
                let _ = child.wait();
                assert!(said.contains("cannot bind"), "{}", said);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
