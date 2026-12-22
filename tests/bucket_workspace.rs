//! A workspace kept in a bucket (slice B, specs/2026-12-18-workspace-in-a-bucket.md), end to end: the real program,
//! several servers, one stand-in bucket. A bucket of one space made by today's kind of server becomes a workspace when a
//! server on an empty folder makes a second space on its page; each space saves by itself; spaces of the workspace build
//! on each other; a server on one space's folder of a workspace is refused, and one on today's kind of folder says how
//! to serve the rest.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::collections::BTreeSet;
use std::fs;
use support::StandIn;

fn place(b: &StandIn) -> Place {
    Place { address: "gs://restaurant/acme".into(), env: vec![("STORAGE_EMULATOR_HOST".into(), b.url.clone())] }
}

/// The spaces a server lists, by id.
fn spaces(srv: &Server) -> BTreeSet<String> {
    let j = srv.get("/api/spaces", "Dana");
    let all = j["spaces"].as_array().or(j.as_array()).cloned().unwrap_or_default();
    all.iter().filter(|s| s["builtin"] != true).filter_map(|s| s["id"].as_str().map(str::to_string)).collect()
}

/// A new entity of `who`'s in `space`, on their draft, then published: whether the server said so.
fn publish_in(srv: &Server, space: &str, who: &str, name: &str) -> bool {
    let body = json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: Made by {}.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name, who) });
    let (s, j) = srv.page(&format!("/s/{}/api/create", space), who, body);
    if s != 200 {
        println!("{} in {}: the draft was refused ({}): {}", name, space, s, j);
        return false;
    }
    let (s, j) = srv.page(&format!("/s/{}/api/draft/publish", space), who, json!({}));
    if s != 200 {
        println!("{} in {}: Publish was refused ({}): {}", name, space, s, j);
    }
    s == 200
}

/// The entities on `main` of `space` on this server, once it had time to look.
fn entities_in(srv: &Server, space: &str) -> BTreeSet<String> {
    std::thread::sleep(std::time::Duration::from_millis(2100));
    let (s, j) = srv.http("GET", &format!("/s/{}/api/list?kind=entity&limit=500", space), &[("Authorization", &format!("Bearer {}", TOKEN))], None);
    assert_eq!(s, 200, "{}", j);
    ["rows", "items", "entities"].iter().find_map(|k| j[*k].as_array()).unwrap_or_else(|| panic!("{}", j)).iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect()
}

fn current(b: &StandIn, name: &str) -> Json {
    serde_json::from_slice(&b.files()[name]).unwrap()
}

#[test]
fn a_bucket_of_one_space_becomes_a_workspace_whose_spaces_save_by_themselves() {
    let (b, s) = (StandIn::start(), scratch("ws-grow"));
    let place = place(&b);
    // today's kind of server: the folder is the space
    let old_dir = s.join("acme");
    restaurant(&old_dir);
    let old = Server::start(&old_dir, &place);
    assert!(old.publish("Dana", "Shift"));
    let before = b.files();
    // a server on an empty folder: a workspace of one space, laid out as one, and nothing written to the bucket
    let a = Server::start(&s.join("a"), &place);
    assert!(s.join("a/acme/ontology.yaml").exists() && s.join("a/.lorefile/team.json").exists() == s.join("acme/.lorefile/team.json").exists());
    assert_eq!(b.files(), before, "opening a bucket of one space as a workspace writes nothing");
    assert_eq!(spaces(&a), BTreeSet::from(["acme".to_string()]));
    // New space on its page: its own folder under spaces/, and one line more in the first space's current.json
    let (st, j) = a.page("/api/spaces", "Dana", json!({ "name": "globex" }));
    assert_eq!(st, 200, "{}", j);
    // the switcher (0.4.31): acme, the first space, is the main space and heads the workspace; globex sits beside it
    let listed = a.get("/api/spaces", "Dana");
    let row = |id: &str| listed["spaces"].as_array().unwrap().iter().find(|s| s["id"] == id).cloned().unwrap_or(Json::Null);
    assert_eq!((listed["workspace"].clone(), row("acme")["main"].as_bool()), (row("acme")["name"].clone(), Some(true)), "the heading is the main space's name: {}", listed);
    assert!(row("globex").get("main").is_none() && row("globex").get("builds_on").is_none(), "beside it, never under it: {}", listed);
    assert!(listed.get("workspace_space").is_none() && listed.get("workspace_folder").is_none(), "{}", listed);
    let first = current(&b, "acme/current.json");
    let named = first["files"]["spaces.json"].as_str().unwrap_or_else(|| panic!("no list in {}; the bucket has {:?}; the page said {}", first, b.files().keys().collect::<Vec<_>>(), j));
    let list: Json = serde_json::from_slice(&b.files()[&format!("acme/{}", named)]).unwrap();
    let folder = list["spaces"]["globex"]["folder"].as_str().unwrap_or_else(|| panic!("{}", list)).to_string();
    let globex = current(&b, &format!("acme/{}/current.json", folder));
    for at in ["team.json", "tokens.json", "oauth.json", "oauth.key", "spaces.json"] {
        assert!(globex["files"][at].is_null(), "{} is the first space's alone", at);
    }
    for (name, bytes) in &before {
        assert!(name.ends_with("current.json") || b.files().get(name) == Some(bytes), "{} stays as it was", name);
    }
    // another server on an empty folder has both, and today's kind of server says how to serve them
    let bb = Server::start(&s.join("b"), &place);
    assert_eq!(spaces(&bb), BTreeSet::from(["acme".to_string(), "globex".to_string()]));
    std::thread::sleep(std::time::Duration::from_millis(2100));
    let storage = old.get("/api/storage", "Dana");
    assert!(storage["note"].as_str().is_some_and(|n| n.contains("holds 2 spaces") && n.contains("empty folder")), "{}", storage);
    // two people in two spaces on two servers, at the same moment, three times each
    let done = at_once(vec![
        Box::new(|| (1..=3).map(|i| publish_in(&a, "acme", "Sam", &format!("Rota{}", i))).collect::<Vec<_>>()),
        Box::new(|| (1..=3).map(|i| publish_in(&bb, "globex", "Priya", &format!("Campaign{}", i))).collect::<Vec<_>>()),
    ]);
    assert!(done.iter().flatten().all(|ok| *ok), "nobody waits for anybody in another space: {:?}", done);
    // a new server on an empty folder has every one
    let c = Server::start(&s.join("c"), &place);
    let (acme, gl) = (entities_in(&c, "acme"), entities_in(&c, "globex"));
    assert!(["Shift", "Rota1", "Rota2", "Rota3"].iter().all(|e| acme.contains(*e)) && !acme.contains("Campaign1"), "{:?}", acme);
    assert!(["Campaign1", "Campaign2", "Campaign3"].iter().all(|e| gl.contains(*e)) && !gl.contains("Rota1"), "{:?}", gl);
    // and today's kind of server goes on with the first space
    assert!(entities_in(&old, "acme").contains("Rota3"));
}

#[test]
fn spaces_of_a_workspace_in_a_bucket_build_on_each_other() {
    let (b, s) = (StandIn::start(), scratch("ws-uses"));
    let place = place(&b);
    restaurant(&s.join("a/acme"));
    let a = Server::start(&s.join("a"), &place);
    let (st, j) = a.page("/api/spaces", "Dana", json!({ "name": "dev" }));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = a.page("/s/dev/api/edit", "Dana", json!({ "file": "ontology.yaml", "content": "name: dev\nformat: 5\nuses:\n  - space: acme\n" }));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = a.page("/s/dev/api/draft/publish", "Dana", json!({}));
    assert_eq!(st, 200, "{}", j);
    let here = entities_in(&a, "dev");
    let base = entities_in(&a, "acme");
    assert!(!base.is_empty() && base.iter().all(|e| here.contains(e)), "dev reads what acme defines: {:?} {:?}", base, here);
    // on a new server too
    let c = Server::start(&s.join("c"), &place);
    assert_eq!(entities_in(&c, "dev"), here);
    // a space beside the workspace, with a word found nowhere else, is never read
    restaurant(&s.join("outside"));
    fs::write(s.join("outside/types/zebracorn.yaml"), "entity: Zebracorn\ndescription: Somebody else's.\nproperties:\n  id: { type: string, key: true, description: Its number. }\n").unwrap();
    let (st, _) = a.page("/s/dev/api/edit", "Dana", json!({ "file": "ontology.yaml", "content": "name: dev\nformat: 5\nuses:\n  - space: ../outside\n" }));
    let published = st == 200 && a.page("/s/dev/api/draft/publish", "Dana", json!({})).0 == 200;
    let after = if published { entities_in(&a, "dev") } else { BTreeSet::new() };
    assert!(!after.contains("Zebracorn"));
}

#[test]
fn one_space_of_a_workspace_is_not_served_alone() {
    let (b, s) = (StandIn::start(), scratch("ws-alone"));
    let place = place(&b);
    restaurant(&s.join("a/acme"));
    let mut a = Server::start(&s.join("a"), &place);
    a.kill();
    let said = Server::try_start(&s.join("a/acme"), &place, &[]).err().unwrap();
    assert!(said.contains("one space of a workspace"), "{}", said);
    drop(b);
}

/// A key-making key made on one server's page (customer keys, spec Part 3.2) is a write like any other: `tokens.json` is in
/// the bucket before the answer leaves, so a server that was running already takes the key at once; a customer key it makes
/// there answers on the first server; and a revoke on the second server holds on the first.
#[test]
fn a_key_making_key_made_on_one_server_works_on_another_and_its_revoke_holds() {
    let (b, s) = (StandIn::start(), scratch("ws-maker"));
    let place = place(&b);
    restaurant(&s.join("a/acme"));
    let a = Server::start(&s.join("a"), &place);
    let (st, j) = a.page("/api/spaces", "Dana", json!({ "name": "globex" }));
    assert_eq!(st, 200, "{}", j);
    // the second server is running before the key is made
    let bb = Server::start(&s.join("b"), &place);
    assert_eq!(spaces(&bb), BTreeSet::from(["acme".to_string(), "globex".to_string()]));
    let (st, made) = a.page("/api/keys/makers", "Dana", json!({ "name": "onboarding", "spaces": ["globex"] }));
    assert_eq!(st, 200, "{}", made);
    let maker = made["key"].as_str().unwrap().to_string();
    // in the bucket already, under the first space, the lists' own; never the key, its hash only
    let first = current(&b, "acme/current.json");
    let kept = String::from_utf8(b.files()[&format!("acme/{}", first["files"]["tokens.json"].as_str().unwrap_or_else(|| panic!("{}", first)))].clone()).unwrap();
    assert!(kept.contains("\"onboarding\"") && kept.contains("\"makes_keys\": true") && !kept.contains(&maker), "{}", kept);
    // the other server takes it on its next look at the bucket, which a key it doesn't know asks for once a fifth of a
    // second has gone since its last (`look_soon`); the customer key it makes there answers on the first
    std::thread::sleep(std::time::Duration::from_millis(300));
    let bearer = |k: &str| format!("Bearer {}", k);
    let (st, key) = bb.http("POST", "/api/keys", &[("Authorization", &bearer(&maker))], Some(&json!({ "name": "globex", "space": "globex" })));
    assert_eq!(st, 200, "{}", key);
    let key = key["key"].as_str().unwrap().to_string();
    let (st, j) = a.tool(&key, "summary", json!({}));
    assert_eq!(st, 200, "{}", j);
    // listed to the owner on both
    for srv in [&a, &bb] {
        let listed = srv.get("/api/keys", "Dana");
        assert!(listed["makers"].as_array().unwrap().iter().any(|m| m["name"] == "onboarding" && m["spaces"] == json!(["globex"])), "{}", listed);
    }
    // the owner revokes it on the second server's page: the first refuses it from the next write, and every read soon
    let (st, j) = bb.page("/api/keys/makers/onboarding/revoke", "Dana", json!({}));
    assert_eq!(st, 200, "{}", j);
    let (st, j) = a.http("POST", "/api/keys", &[("Authorization", &bearer(&maker))], Some(&json!({ "name": "late", "space": "globex" })));
    assert_eq!(st, 401, "{}", j);
    wait_for("the first server to refuse the revoked key-making key", || a.http("GET", "/api/keys", &[("Authorization", &bearer(&maker))], None).0 == 401);
    // the key it made goes on, on both servers
    for srv in [&a, &bb] {
        assert_eq!(srv.tool(&key, "summary", json!({})).0, 200);
    }
    // and the team's log in the bucket has both lines: the make from the first server, the revoke from the second (the
    // 0.4.30 engineer review: each server's own copy alone would not show it went through the bucket)
    let first = current(&b, "acme/current.json");
    let at = first["files"]["team-log.jsonl"].as_str().unwrap_or_else(|| panic!("no team log in the bucket: {}", first)).to_string();
    let log = String::from_utf8(b.files()[&format!("acme/{}", at)].clone()).unwrap();
    assert!(log.contains("made the key-making key onboarding, for globex") && log.contains("revoked the key-making key onboarding, for globex"), "{}", log);
}

/// House rules (0.4.34) are a workspace file of their own: set on one server's page, from any space, they are in the
/// bucket before the answer leaves, under the first space by their plain name, and a server that was running already
/// gives them to its AIs when they connect. A suggestion an AI makes on one server is decided on the other.
#[test]
fn house_rules_set_on_one_server_reach_the_ais_of_another() {
    let (b, s) = (StandIn::start(), scratch("ws-rules"));
    let place = place(&b);
    restaurant(&s.join("a/acme"));
    let a = Server::start(&s.join("a"), &place);
    let (st, j) = a.page("/api/spaces", "Dana", json!({ "name": "globex" }));
    assert_eq!(st, 200, "{}", j);
    let bb = Server::start(&s.join("b"), &place);
    let (st, j) = a.page("/s/globex/api/house-rules", "Dana", json!({ "rules": ["One space per customer."] }));
    assert_eq!(st, 200, "{}", j);
    let first = current(&b, "acme/current.json");
    let at = first["files"]["workspace-house-rules.json"].as_str().unwrap_or_else(|| panic!("not in the bucket: {}", first)).to_string();
    assert!(String::from_utf8(b.files()[&format!("acme/{}", at)].clone()).unwrap().contains("One space per customer."));
    let told = |srv: &Server| {
        let (_, r) = srv.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT)), ("Accept", "application/json, text/event-stream")], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
        r["result"]["instructions"].as_str().unwrap_or("").to_string()
    };
    wait_for("the other server's AIs to read the house rule", || told(&bb).contains("1. One space per customer."));
    // an AI's suggestion on the other server waits in the bucket, and the owner adds it on the first
    let (st, r) = bb.tool(AGENT, "propose_patch", json!({ "op": "suggest_house_rule", "rule": "Keep acme generic.", "reason": "said twice" }));
    assert_eq!(st, 200, "{}", r);
    let id = serde_json::from_str::<Json>(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap_or_else(|_| panic!("{}", r))["suggested"].as_str().unwrap().to_string();
    wait_for("the first server to list the suggestion", || a.get("/api/house-rules", "Dana")["suggested"].as_array().is_some_and(|s| s.iter().any(|x| x["id"] == id.as_str())));
    let (st, j) = a.page("/api/house-rules/suggested/add", "Dana", json!({ "id": id }));
    assert_eq!(st, 200, "{}", j);
    wait_for("the other server's AIs to read the added rule", || told(&bb).contains("2. Keep acme generic."));
}
