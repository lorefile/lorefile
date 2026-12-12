//! 0.4.14: History's lanes read the same from a space kept in a bucket (#110) as from a local folder. An agent's
//! suggestion accepted on one server and another set aside: a new server on the same bucket, with an empty folder,
//! draws the same lanes, the agent's own step and who set the other aside included. The bucket is the stand-in of
//! tests/support/bucket.rs.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use support::StandIn;

/// What a lane is, without the times a clock words differently.
fn lanes(log: &Json) -> Vec<Json> {
    let mut out: Vec<Json> = log["lanes"].as_array().unwrap_or_else(|| panic!("no lanes: {}", log)).iter().map(|l| json!({ "kind": l["kind"], "state": l["state"], "who": l["who"], "proposal": l["proposal"], "joined": l["joined"], "from": l["from"], "ended_by": l["ended_by"], "why": l["why"], "steps": l["steps"].as_array().unwrap().iter().map(|s| s["hash"].clone()).collect::<Vec<_>>() })).collect();
    out.sort_by_key(|l| l.to_string());
    out
}

#[test]
fn a_new_server_on_the_same_bucket_draws_the_same_lanes() {
    let (b, s) = (StandIn::start(), scratch("lanes"));
    let place = Place::of(&b);
    let dir = s.join("hr");
    restaurant(&dir);
    let mut a = Server::start(&dir, &place);
    let claude = token(&dir, "claude", &place);
    let taken = a.suggest(&claude, "patron");
    let seen = a.get(&format!("/api/proposals/{}/review", taken), "Priya")["fingerprint"].clone();
    let (st, j) = a.page("/api/proposals/accept", "Priya", json!({ "id": taken, "seen": seen }));
    assert_eq!(st, 200, "{}", j);
    let aside = a.suggest(&claude, "diner");
    let (st, j) = a.page("/api/proposals/dismiss", "Dana", json!({ "id": aside, "why": "we say guest" }));
    assert_eq!(st, 200, "{}", j);
    let waits = a.suggest(&claude, "regular");

    let log = a.get("/api/git/log?lanes=1", "Dana");
    let here = lanes(&log);
    let find = |id: &str| here.iter().find(|l| l["proposal"] == id).cloned().unwrap_or_else(|| panic!("no lane for {} in {:?}", id, here));
    let (t, s_, w) = (find(&taken), find(&aside), find(&waits));
    assert_eq!((t["state"].as_str(), t["kind"].as_str()), (Some("joined"), Some("suggestion")), "{}", t);
    assert_eq!(t["steps"].as_array().map(|v| v.len()), Some(1), "the agent's own step: {}", t);
    assert!(t["steps"][0].is_string() && t["joined"].is_string() && t["from"].is_string(), "{}", t);
    assert_eq!((s_["state"].as_str(), s_["ended_by"].as_str(), s_["why"].as_str()), (Some("set aside"), Some("Dana"), Some("we say guest")), "{}", s_);
    assert_eq!(w["state"], "waiting", "{}", w);

    // the server and its disk are gone; a new one on the same bucket draws the same lanes
    a.kill();
    fs::remove_dir_all(&dir).unwrap();
    let other = Server::start(&s.join("other/hr"), &place);
    assert_eq!(lanes(&other.get("/api/git/log?lanes=1", "Dana")), here, "the same lanes from the bucket");
    let _ = fs::remove_dir_all(&s);
}
