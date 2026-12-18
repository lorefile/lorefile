//! What AIs read (specs/2026-12-16-usage-and-flags.md, Part 1, 0.4.23), end to end with the real program. Acme's AIs
//! ask about Partner every day; PartnerScorecard nobody has asked for since October. The server counts what a
//! connected AI asks for by name, keeps it in `.lorefile/usage.json`, and Needs you asks once about the ones no AI read
//! in 30 days. Every name is made up.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use support::StandIn;

/// Acme's space: Globex's source and five entities, and a private one.
fn acme(dir: &Path) {
    for d in ["types", "sources", "private"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\ndescription: Acme's partners and the data they send.\n").unwrap();
    for e in ["Partner", "PartnerScorecard", "Brand", "Campaign", "Region"] {
        let source = if e == "Partner" { "source: { connection: globex_weekly, table: partners, key: partner_id }\n" } else { "" };
        fs::write(dir.join(format!("types/{}.yaml", e.to_lowercase())), format!("entity: {}\ndescription: One {} of Acme's.\nowner: Sam Lee\nproperties:\n  {}_id: {{ type: string, key: true, description: Its id. }}\n{}", e, e.to_lowercase(), e.to_lowercase(), source)).unwrap();
    }
    fs::write(dir.join("sources/globex.yaml"), "connection: globex_weekly\nkind: csv\npath: data\ndescription: Globex's impressions file, sent every Monday.\nowner: Sam Lee\n").unwrap();
    fs::write(dir.join("private/payroll.yaml"), "entity: PayrollRun\ndescription: Each month's pay.\nproperties:\n  run_id: { type: string, key: true, description: Its id. }\n").unwrap();
}

/// A server that writes what it counts at once (the program waits 10 minutes).
fn at_once_place() -> Place {
    Place { address: String::new(), env: vec![("LOREFILE_TEST_USAGE_EVERY_MS".into(), "0".into())] }
}

fn usage(dir: &Path) -> Json {
    fs::read_to_string(dir.join(".lorefile/usage.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Json::Null)
}

fn reads(dir: &Path, key: &str) -> u64 {
    usage(dir)["read"][key]["total"].as_u64().unwrap_or(0)
}

fn day(back: i64) -> String {
    (chrono::Utc::now().date_naive() - chrono::Duration::days(back)).format("%Y-%m-%d").to_string()
}

fn ok(r: &(u16, Json)) {
    assert_eq!(r.0, 200, "{}", r.1);
    assert!(r.1["result"]["isError"].as_bool() != Some(true), "{}", r.1);
}

fn text_of(r: &Json) -> Json {
    serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap_or("")).unwrap_or(Json::Null)
}

#[test]
fn what_an_ai_asks_for_by_name_is_counted_and_nothing_else() {
    let s = scratch("usage-counts");
    let dir = s.join("acme");
    acme(&dir);
    commit_by_hand(&dir, "Acme's space");
    let srv = Server::start(&dir, &at_once_place());
    // describe(Partner) twice: two reads
    ok(&srv.tool(AGENT, "describe", json!({ "name": "Partner" })));
    ok(&srv.tool(AGENT, "describe", json!({ "name": "partner" })));
    assert_eq!(reads(&dir, "entity:Partner"), 2, "{}", usage(&dir));
    // summary and search name Partner too: not a read; the space counts each call, and search shows it
    ok(&srv.tool(AGENT, "summary", json!({})));
    ok(&srv.tool(AGENT, "search", json!({ "query": "partner" })));
    let u = usage(&dir);
    assert_eq!(u["read"]["entity:Partner"]["total"], 2, "{}", u);
    assert!(u["read"]["entity:Partner"]["shown"].as_u64().unwrap_or(0) >= 1, "{}", u);
    assert_eq!(u["space"]["total"], 4, "{}", u);
    assert_eq!(u["since"].as_str(), Some(day(0).as_str()));
    // where_is reads the entity and the source it names
    ok(&srv.tool(AGENT, "where_is", json!({ "type": "Partner" })));
    assert_eq!((reads(&dir, "entity:Partner"), reads(&dir, "source:globex_weekly")), (3, 1), "{}", usage(&dir));
    // a name that isn't there counts nothing; a private definition, even for a caller who may read it, is never written
    let before = usage(&dir);
    let r = srv.tool(AGENT, "describe", json!({ "name": "Nobody" }));
    assert_eq!(r.1["result"]["isError"].as_bool(), Some(true), "{}", r.1);
    assert_eq!(usage(&dir), before, "an error counts nothing");
    let r = srv.tool(AGENT, "describe", json!({ "name": "PayrollRun", "include_private": true }));
    ok(&r);
    assert!(text_of(&r.1)["name"] == "PayrollRun", "the agent token may read it: {}", r.1);
    let text = fs::read_to_string(dir.join(".lorefile/usage.json")).unwrap();
    assert!(!text.contains("Payroll") && !text.contains("payroll"), "{}", text);
    // the page's own requests count nothing: its tool box, its describe
    let (st, j) = srv.page("/api/tool", "Sam Lee", json!({ "name": "describe", "arguments": { "name": "Brand" } }));
    assert_eq!(st, 200, "{}", j);
    let _ = srv.get("/api/describe?name=Brand", "Sam Lee");
    assert_eq!(reads(&dir, "entity:Brand"), 0, "{}", usage(&dir));
    // nothing of what an AI sent, nor who it is
    let text = fs::read_to_string(dir.join(".lorefile/usage.json")).unwrap();
    for never in ["partner\"", "query", "agent", "Sam", "T0", ":00"] {
        assert!(!text.contains(never), "{} in {}", never, text);
    }
    // the history and the YAML are untouched, and the check gives the same answer with the file and without it
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    let check = |d: &Path| {
        let out = command(&["--json", "validate", "--no-examples", "--dir", d.to_str().unwrap()], &at_once_place()).output().unwrap();
        serde_json::from_slice::<Json>(&out.stdout).unwrap()["diagnostics"].clone()
    };
    let with = check(&dir);
    let aside = s.join("usage.json");
    fs::rename(dir.join(".lorefile/usage.json"), &aside).unwrap();
    assert_eq!(with, check(&dir), "counts are not in the files a check reads");
    fs::rename(&aside, dir.join(".lorefile/usage.json")).unwrap();
    // the one-file export holds none of it
    let tar = s.join("acme.tar");
    let out = command(&["export", "--to", tar.to_str().unwrap(), "--dir", dir.to_str().unwrap()], &at_once_place()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let bytes = fs::read(&tar).unwrap();
    assert!(!bytes.windows(10).any(|w| w == b"usage.json"), "the export holds no usage.json");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_page_says_how_often_and_settings_turns_it_off() {
    let s = scratch("usage-page");
    let dir = s.join("acme");
    acme(&dir);
    // counting began 40 days ago: Partner was read this week, PartnerScorecard last on day 33
    let mut c = json!({ "v": 1, "counting": true, "since": day(40), "read": {
        "entity:Partner": { "last": day(0), "total": 96, "days": { day(0): 5, day(3): 9 }, "shown": 40 },
        "entity:PartnerScorecard": { "last": day(33), "total": 2, "days": { day(33): 2 } },
        "source:globex_weekly": { "last": day(1), "total": 6, "days": { day(1): 6 } }
    } });
    fs::create_dir_all(dir.join(".lorefile")).unwrap();
    fs::write(dir.join(".lorefile/usage.json"), c.to_string()).unwrap();
    commit_by_hand(&dir, "Acme's space");
    let srv = Server::start(&dir, &at_once_place());
    let u = srv.get("/api/usage", "Sam Lee");
    assert_eq!((u["server"].as_bool(), u["counting"].as_bool(), u["may_change"].as_bool()), (Some(true), Some(true), Some(true)), "{}", u);
    assert_eq!(u["words"]["entity:Partner"], "AIs read this 14 times this week · last today", "{}", u);
    assert_eq!(u["words"]["source:globex_weekly"], "AIs read this 6 times this week · last yesterday", "{}", u);
    assert!(u["words"]["entity:PartnerScorecard"].as_str().unwrap().starts_with("No AI has read this in 30 days · last "), "{}", u);
    assert_eq!(u["words"]["entity:Brand"], "No AI has read this in 30 days");
    assert_eq!(u["words"]["entity:PayrollRun"], "Private: reads are not counted.");
    assert_eq!(u["shown"]["entity:Partner"], 40);
    // 20 reads in 30 days: Needs you asks once about the four no AI read, never the private one
    let unread = &u["unread"];
    let names: Vec<&str> = unread["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Brand", "Campaign", "Region", "PartnerScorecard"], "{}", unread);
    assert_eq!((unread["items"].as_u64(), unread["reads"].as_u64()), (Some(4), Some(20)), "{}", unread);
    let sum = srv.get("/api/summary", "Sam Lee");
    let g = sum["needs"]["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "unread").cloned().unwrap_or_else(|| panic!("{}", sum["needs"]));
    assert_eq!((g["total"].as_u64(), g["items"].as_u64()), (Some(1), Some(4)), "counts 1 in the total: {}", g);
    let (_, r) = srv.tool(AGENT, "needs_you", json!({}));
    let g = text_of(&r)["groups"].as_array().unwrap().iter().find(|g| g["kind"] == "unread").cloned().unwrap_or_else(|| panic!("{}", r));
    assert_eq!((g["items"].as_u64(), g["rows"][0]["name"].as_str()), (Some(4), Some("Brand")), "{}", g);
    // Keep: not asked about for 90 days; nothing in the definition changes
    let (st, j) = srv.page("/api/usage/keep", "Sam Lee", json!({ "kind": "entity", "name": "brand" }));
    assert_eq!((st, j["until"].as_str()), (200, Some(day(-90).as_str())), "{}", j);
    assert_eq!(usage(&dir)["keep"]["entity:Brand"].as_str(), Some(day(-90).as_str()));
    let u = srv.get("/api/usage", "Sam Lee");
    assert_eq!(u["unread"]["items"], 3, "{}", u["unread"]);
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    // a private definition can't be kept: it isn't there for this
    let (st, _) = srv.page("/api/usage/keep", "Sam Lee", json!({ "kind": "entity", "name": "PayrollRun" }));
    assert_eq!(st, 404);
    // Off: the counts are deleted, the lines go, and nothing more is counted
    let (st, j) = srv.page("/api/usage", "Sam Lee", json!({ "counting": false }));
    assert_eq!((st, j["counting"].as_bool()), (200, Some(false)), "{}", j);
    let text = fs::read_to_string(dir.join(".lorefile/usage.json")).unwrap();
    assert!(!text.contains("Partner") && text.contains("\"counting\": false"), "{}", text);
    let u = srv.get("/api/usage", "Sam Lee");
    assert!(u["words"].is_null() && u["unread"].is_null(), "{}", u);
    ok(&srv.tool(AGENT, "describe", json!({ "name": "Partner" })));
    assert_eq!(reads(&dir, "entity:Partner"), 0);
    assert!(!srv.get("/api/summary", "Sam Lee")["needs"]["groups"].as_array().unwrap().iter().any(|g| g["kind"] == "unread"));
    // On again: counting starts today
    let (st, _) = srv.page("/api/usage", "Sam Lee", json!({ "counting": true }));
    assert_eq!(st, 200);
    ok(&srv.tool(AGENT, "describe", json!({ "name": "Partner" })));
    assert_eq!((reads(&dir, "entity:Partner"), usage(&dir)["since"].as_str()), (1, Some(day(0).as_str())));
    drop(srv);

    // day 29 of counting, or 19 reads: Needs you asks nothing
    c["since"] = json!(day(29));
    fs::write(dir.join(".lorefile/usage.json"), c.to_string()).unwrap();
    let srv = Server::start(&dir, &at_once_place());
    assert!(srv.get("/api/usage", "Sam Lee")["unread"].is_null());
    drop(srv);
    c["since"] = json!(day(40));
    c["read"]["entity:Partner"]["days"] = json!({ day(0): 5, day(3): 8 });
    fs::write(dir.join(".lorefile/usage.json"), c.to_string()).unwrap();
    let srv = Server::start(&dir, &at_once_place());
    assert!(srv.get("/api/usage", "Sam Lee")["unread"].is_null(), "19 reads");
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn no_usage_counts_nothing_and_writes_no_file() {
    let s = scratch("usage-off");
    let dir = s.join("acme");
    acme(&dir);
    let srv = Server::try_start(&dir, &at_once_place(), &["--no-usage"]).unwrap();
    ok(&srv.tool(AGENT, "describe", json!({ "name": "Partner" })));
    ok(&srv.tool(AGENT, "search", json!({ "query": "partner" })));
    assert!(!dir.join(".lorefile/usage.json").exists());
    let u = srv.get("/api/usage", "Sam Lee");
    assert_eq!((u["server"].as_bool(), u["counting"].as_bool()), (Some(false), Some(false)), "{}", u);
    let (st, _) = srv.page("/api/usage", "Sam Lee", json!({ "counting": true }));
    assert_eq!(st, 409);
    let _ = fs::remove_dir_all(&s);
}

/// A definition only on Sam's branch is not counted until it is published.
#[test]
fn a_definition_only_on_a_persons_branch_is_not_counted() {
    let s = scratch("usage-branch");
    let dir = s.join("acme");
    acme(&dir);
    // a space that keeps private definitions has every change of an AI that may not read them wait (review of #27):
    // no branch then
    fs::remove_dir_all(dir.join("private")).unwrap();
    commit_by_hand(&dir, "Acme's space");
    let srv = Server::start(&dir, &at_once_place());
    let (st, j) = srv.page("/api/team", "Dana", json!({ "name": "Sam Lee" }));
    assert_eq!(st, 200, "{}", j);
    let sams = j["added"]["token"].as_str().unwrap().to_string();
    let (_, raw) = srv.raw("GET", &format!("/?token={}", sams), "", "");
    let cookie = raw.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).and_then(|c| c.split(';').next()).unwrap().to_string();
    let (st, j) = srv.http("POST", "/api/tokens", &[("X-Lorefile", "page"), ("Cookie", &cookie)], Some(&json!({ "app": "Claude" })));
    assert_eq!(st, 200, "{}", j);
    let claude = j["made"]["token"].as_str().unwrap().to_string();
    let r = srv.tool(&claude, "propose_patch", json!({ "op": "add_type", "name": "Station", "description": "Where a partner's data lands.", "key": "station_id", "reason": "Sam said so" }));
    ok(&r);
    assert_eq!(text_of(&r.1)["saved_to"], "your branch", "{}", r.1);
    ok(&srv.tool(&claude, "describe", json!({ "name": "Station" })));
    ok(&srv.tool(&claude, "describe", json!({ "name": "Partner" })));
    let text = fs::read_to_string(dir.join(".lorefile/usage.json")).unwrap();
    assert!(!text.contains("Station") && reads(&dir, "entity:Partner") == 1, "{}", text);
    let _ = fs::remove_dir_all(&s);
}

/// Two servers of one bucket count 3 and 4 reads of Partner: the bucket ends with 7.
#[test]
fn two_servers_of_a_bucket_add_their_counts_up() {
    let (b, s) = (StandIn::start(), scratch("usage-bucket"));
    let mut place = Place::of(&b);
    place.env.push(("LOREFILE_TEST_USAGE_EVERY_MS".into(), "0".into()));
    let (one, two) = (s.join("one/acme"), s.join("two/acme"));
    acme(&one);
    let a = Server::start(&one, &place);
    let c = Server::start(&two, &place);
    // server two's empty folder is laid out as a workspace (workspace in a bucket, decision 9): the bucket's space is
    // its first space, in a folder named by the address's last part (gs://restaurant/hr → hr/)
    let two_space = two.join("hr");
    for _ in 0..3 {
        ok(&a.tool(AGENT, "describe", json!({ "name": "Partner" })));
    }
    for _ in 0..4 {
        ok(&c.tool(AGENT, "describe", json!({ "name": "Partner" })));
    }
    // each server's next looks bring the other's in
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let (x, y) = (reads(&one, "entity:Partner"), reads(&two_space, "entity:Partner"));
        if (x, y) == (7, 7) {
            break;
        }
        assert!(Instant::now() < until, "one has {}, two has {}: {} / {}", x, y, usage(&one), usage(&two_space));
        std::thread::sleep(Duration::from_millis(2100));
        let _ = a.get("/api/usage", "Sam Lee");
        let _ = c.get("/api/usage", "Sam Lee");
    }
    assert!(!two.join(".lorefile/usage.json").exists(), "no counts at the workspace's top");
    // kept by a plain name, which a Lorefile from before it leaves alone
    assert!(b.files().iter().any(|(name, bytes)| name.ends_with("current.json") && String::from_utf8_lossy(bytes).contains("\"usage.json\"")), "current.json names usage.json");
    let _ = fs::remove_dir_all(&s);
}

/// The engineer's review (0.4.23): counts are written on a timer, not only when a later request comes. Three reads,
/// then nobody asks: the file is there once the wait is over, with no request after.
#[test]
fn counts_are_written_once_they_have_waited_with_no_request_after() {
    let s = scratch("usage-timer");
    let dir = s.join("acme");
    acme(&dir);
    commit_by_hand(&dir, "Acme's space");
    let place = Place { address: String::new(), env: vec![("LOREFILE_TEST_USAGE_EVERY_MS".into(), "800".into())] };
    let srv = Server::start(&dir, &place);
    for _ in 0..3 {
        ok(&srv.tool(AGENT, "describe", json!({ "name": "Partner" })));
    }
    let until = Instant::now() + Duration::from_secs(20);
    while reads(&dir, "entity:Partner") < 3 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(reads(&dir, "entity:Partner"), 3, "{}", usage(&dir));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}
