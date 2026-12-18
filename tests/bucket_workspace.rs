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
