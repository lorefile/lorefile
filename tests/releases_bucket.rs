//! Named releases on several servers and one bucket (specs/2026-12-16-releases-and-email.md, A4 and step 5): a
//! release is a branch to the bucket, so it is kept with no change to `current.json` (layout 1); one marked on one
//! server is read on the other within one look; two servers that mark the same name at the same moment can't both
//! have it. Made-up people only.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::time::Duration;
use support::StandIn;

fn current(b: &StandIn) -> Json {
    serde_json::from_slice(&b.files()["hr/current.json"]).unwrap()
}

#[test]
fn two_servers_keep_one_release_each_and_never_two_of_one_name() {
    let (b, s) = (StandIn::start(), scratch("releases"));
    let place = Place::of(&b);
    restaurant(&s.join("0/hr"));
    let srv: Vec<Server> = (0..2).map(|i| Server::try_start(&s.join(format!("{}/hr", i)), &place, &[]).unwrap_or_else(|e| panic!("{}", e))).collect();
    std::thread::sleep(Duration::from_millis(300));

    // marked on one server: the bucket keeps it as a branch, with no new layout
    let (st, j) = srv[0].page("/api/releases/mark", "Priya Shah", json!({ "name": "November release", "note": "Before the new menu" }));
    assert_eq!(st, 200, "{}", j);
    let c = current(&b);
    assert_eq!(c["layout"], 1, "{}", c);
    assert!(c["branches"].get("releases/november-release").is_some(), "the release is the bucket's: {}", c["branches"]);
    // read on the other within one look
    std::thread::sleep(Duration::from_millis(2100));
    let rl = srv[1].get("/api/releases", "Sam Lee");
    assert_eq!(rl["releases"][0]["name"], "November release", "{}", rl);
    assert_eq!(rl["releases"][0]["note"], "Before the new menu", "{}", rl);
    let (st, j) = srv[1].tool(AGENT, "describe", json!({ "name": "Customer", "release": "november-release" }));
    assert_eq!(st, 200, "{}", j);
    let text = j["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("\"read_from\"") && text.contains("November release"), "{}", text);

    // the same name on both servers at the same moment: one has it, the other is told
    let go = std::sync::Barrier::new(2);
    let said = at_once(vec![
        Box::new(|| { go.wait(); srv[0].page("/api/releases/mark", "Priya Shah", json!({ "name": "December release" })) }) as Box<dyn FnOnce() -> (u16, Json) + Send>,
        Box::new(|| { go.wait(); srv[1].page("/api/releases/mark", "Sam Lee", json!({ "name": "December release" })) }),
    ]);
    let won: Vec<&(u16, Json)> = said.iter().filter(|(st, _)| *st == 200).collect();
    assert_eq!(won.len(), 1, "exactly one has it: {:?}", said);
    let lost = said.iter().find(|(st, _)| *st != 200).unwrap();
    let words = lost.1["error"].as_str().unwrap_or_default();
    assert!(words.starts_with("There is already a release called December release") || words.starts_with("Others are saving the same thing"), "{:?}", lost);
    // whoever asks again is told it is taken
    if words.starts_with("Others") {
        std::thread::sleep(Duration::from_millis(2100));
        let again = srv[1].page("/api/releases/mark", "Sam Lee", json!({ "name": "December release" }));
        assert_eq!(again.0, 409, "{:?}", again);
    }
    let winner = won[0].1["release"]["by"].as_str().unwrap().to_string();
    std::thread::sleep(Duration::from_millis(2100));
    for x in &srv {
        let rl = x.get("/api/releases", "Dana");
        let decembers: Vec<&Json> = rl["releases"].as_array().unwrap().iter().filter(|r| r["id"] == "december-release").collect();
        assert_eq!(decembers.len(), 1, "{}", rl);
        assert_eq!(decembers[0]["by"].as_str(), Some(winner.as_str()), "both servers name the same one: {}", rl);
    }
    assert_eq!(current(&b)["layout"], 1);
    srv.iter().for_each(|x| whole(&x.space()));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}
