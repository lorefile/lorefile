//! One list of spaces, one meaning (`src/space_list.rs`): which space is archived is the workspace's list of spaces,
//! `.lorefile/spaces.json`, on a plain folder and on a workspace kept in a bucket alike (slice B). The access lane's
//! archive, restore and delete for good, its page and `/mcp` reach, and the structure lane's merge all read and write
//! that one list; a list that can't be read is said, never taken as every space closed. The real program, made-up names.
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
use support::StandIn;

fn plain() -> Place {
    Place { address: String::new(), env: Vec::new() }
}

fn bucket(b: &StandIn) -> Place {
    Place { address: "gs://restaurant/acme".into(), env: vec![("STORAGE_EMULATOR_HOST".into(), b.url.clone())] }
}

fn ids(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|s| s.to_string()).collect()
}

fn ok(srv: &Server, path: &str, body: Json) -> Json {
    let (st, j) = srv.page(path, "Dana", body);
    assert_eq!(st, 200, "POST {}: {}", path, j);
    j
}

/// Somebody added to the team as the owner says, signed in on `on` with the link: their browser's cookie.
fn add(srv: &Server, name: &str, access: Json) -> String {
    let link = ok(srv, "/api/team", json!({ "name": name, "access": access }))["added"]["token"].as_str().unwrap().to_string();
    open(srv, &link)
}

fn open(srv: &Server, link: &str) -> String {
    let (st, all) = srv.raw("GET", &format!("/?token={}", link), "", "");
    assert_eq!(st, 303, "{}", all);
    all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).map(|c| c.split(';').next().unwrap().to_string()).unwrap()
}

/// The workspace's own spaces a person's page lists.
fn sees(srv: &Server, cookie: &str) -> BTreeSet<String> {
    let (st, j) = srv.http("GET", "/api/spaces", &[("Cookie", cookie)], None);
    assert_eq!(st, 200, "{}", j);
    j["spaces"].as_array().unwrap().iter().filter(|s| s["builtin"] != true).filter_map(|s| s["id"].as_str().map(str::to_string)).collect()
}

/// What the owner's page lists as archived.
fn archived(srv: &Server) -> BTreeSet<String> {
    let j = srv.get("/api/workspace/spaces", "Dana");
    j["archived"].as_array().unwrap().iter().filter_map(|a| a["id"].as_str().map(str::to_string)).collect()
}

/// The list of spaces as the bucket has it.
fn bucket_list(b: &StandIn) -> Json {
    let first: Json = serde_json::from_slice(&b.files()["acme/current.json"]).unwrap();
    let named = first["files"]["spaces.json"].as_str().unwrap_or_else(|| panic!("no list in {}", first)).to_string();
    serde_json::from_slice(&b.files()[&format!("acme/{}", named)]).unwrap()
}

fn read(path: &Path) -> Json {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// A Reader of acme sees acme; a Suggester of acme and globex sees both; archive hides one and keeps the list whole;
/// restore brings it back; delete for good from Archived; and the access lane's first list is read into this one.
#[test]
fn one_list_of_spaces_on_a_plain_folder() {
    let s = scratch("list-plain");
    let ws = s.join("ws");
    for id in ["acme", "globex", "old"] {
        restaurant(&ws.join(id));
    }
    // the access lane's first list, from a build before this one: old is archived
    fs::create_dir_all(ws.join(".lorefile")).unwrap();
    fs::write(ws.join(".lorefile/spaces.json"), r#"{ "version": 1, "archived": [{ "id": "old", "at": "2026-12-17T10:00:00Z", "by": "Dana" }] }"#).unwrap();
    let srv = Server::start(&ws, &plain());
    assert_eq!(archived(&srv), ids(&["old"]), "read into the list");
    let kit = add(&srv, "Kit", json!({ "spaces": { "acme": { "role": "reader" } } }));
    let priya = add(&srv, "Priya", json!({ "spaces": { "acme": { "role": "suggester" }, "globex": { "role": "suggester" } } }));
    assert_eq!(sees(&srv, &kit), ids(&["acme"]));
    assert_eq!(sees(&srv, &priya), ids(&["acme", "globex"]));
    // archive globex: hidden from Priya, the list keeps both archived spaces, written as this list now
    ok(&srv, "/api/workspace/spaces/globex/archive", json!({}));
    assert_eq!((sees(&srv, &kit), sees(&srv, &priya)), (ids(&["acme"]), ids(&["acme"])));
    assert_eq!(archived(&srv), ids(&["globex", "old"]));
    let list = read(&ws.join(".lorefile/spaces.json"));
    assert_eq!((list["spaces"]["globex"]["state"].as_str(), list["spaces"]["globex"]["by"].as_str()), (Some("archived"), Some("Dana")), "{}", list);
    assert_eq!((list["spaces"]["old"]["state"].as_str(), list["spaces"]["old"]["at"].as_str()), (Some("archived"), Some("2026-12-17T10:00:00Z")), "{}", list);
    assert!(list.get("version").is_none() && list.get("first").is_none(), "{}", list);
    // restore: as before, and a live space has nothing to say on a plain folder's list
    ok(&srv, "/api/workspace/spaces/globex/restore", json!({}));
    assert_eq!(sees(&srv, &priya), ids(&["acme", "globex"]));
    assert!(read(&ws.join(".lorefile/spaces.json"))["spaces"].get("globex").is_none());
    // delete for good, from Archived only
    let (st, j) = srv.page("/api/workspace/spaces/globex/delete", "Dana", json!({ "confirm": "globex" }));
    assert!(st == 400 && j["error"].as_str().unwrap().contains("is not archived"), "{}", j);
    let j = ok(&srv, "/api/workspace/spaces/old/delete", json!({ "confirm": "old" }));
    assert_eq!(j["said"].as_str(), Some("deleted old for good"));
    assert!(!ws.join("old").exists() && read(&ws.join(".lorefile/spaces.json"))["spaces"].get("old").is_none());
    assert!(archived(&srv).is_empty());
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// A list this Lorefile can't read is said to whoever asks, on the page and in `/mcp`, the owner too: never every space
/// hidden, nor none archived.
#[test]
fn a_list_of_spaces_that_cant_be_read_is_said_never_taken_as_nothing() {
    let s = scratch("list-unread");
    let ws = s.join("ws");
    for id in ["acme", "globex"] {
        restaurant(&ws.join(id));
    }
    let srv = Server::start(&ws, &plain());
    let kit = add(&srv, "Kit", json!({ "spaces": { "acme": { "role": "reader" } } }));
    assert_eq!(sees(&srv, &kit), ids(&["acme"]));
    fs::write(ws.join(".lorefile/spaces.json"), r#"{ "spaces": { "globex": { "state": "archived" } }, "deleting": ["globex"] }"#).unwrap();
    let said = |st: u16, j: &Json| st == 503 && j["error"].as_str().is_some_and(|e| e.contains("list of spaces can't be read") && e.contains("spaces.json"));
    let (st, j) = srv.http("GET", "/api/spaces", &[("Cookie", &kit)], None);
    assert!(said(st, &j), "{} {}", st, j);
    let (st, j) = srv.http("GET", "/api/spaces", &[("Cookie", &srv.cookie())], None);
    assert!(said(st, &j), "the owner too: {} {}", st, j);
    let (st, j) = srv.tool(AGENT, "spaces", json!({}));
    assert!(said(st, &j), "an AI app: {} {}", st, j);
    // fixed: as before
    fs::remove_file(ws.join(".lorefile/spaces.json")).unwrap();
    assert_eq!(sees(&srv, &kit), ids(&["acme"]));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// The same on a workspace kept in a bucket: the list is the bucket's, saved with the first space, and a second server
/// reads it as the first wrote it.
#[test]
fn one_list_of_spaces_on_a_bucket() {
    let (b, s) = (StandIn::start(), scratch("list-bucket"));
    let place = bucket(&b);
    restaurant(&s.join("a/acme"));
    let a = Server::start(&s.join("a"), &place);
    for id in ["globex", "old"] {
        ok(&a, "/api/spaces", json!({ "name": id }));
    }
    let kit = add(&a, "Kit", json!({ "spaces": { "acme": { "role": "reader" } } }));
    let link = ok(&a, "/api/team", json!({ "name": "Priya", "access": { "spaces": { "acme": { "role": "suggester" }, "globex": { "role": "suggester" } } } }))["added"]["token"].as_str().unwrap().to_string();
    let priya = open(&a, &link);
    assert_eq!(sees(&a, &kit), ids(&["acme"]));
    assert_eq!(sees(&a, &priya), ids(&["acme", "globex"]));
    // archive globex: one save of the list; its entry keeps its folder, nothing leaves the list
    let before = bucket_list(&b);
    ok(&a, "/api/workspace/spaces/globex/archive", json!({}));
    let list = bucket_list(&b);
    assert_eq!((list["spaces"]["globex"]["state"].as_str(), list["spaces"]["globex"]["by"].as_str()), (Some("archived"), Some("Dana")), "{}", list);
    assert_eq!(list["spaces"]["globex"]["folder"], before["spaces"]["globex"]["folder"]);
    assert_eq!(list["spaces"].as_object().unwrap().len(), 3, "the list stays whole: {}", list);
    assert_eq!((list["first"].as_str(), list.get("version")), (Some("acme"), None), "{}", list);
    assert_eq!((sees(&a, &kit), sees(&a, &priya)), (ids(&["acme"]), ids(&["acme"])));
    assert_eq!(archived(&a), ids(&["globex"]));
    // a second server reads it from the bucket
    let c = Server::start(&s.join("c"), &place);
    let priya_c = open(&c, &link);
    assert_eq!(sees(&c, &priya_c), ids(&["acme"]));
    assert_eq!(archived(&c), ids(&["globex"]));
    // restore, on the second server; the first has it with its next look
    ok(&c, "/api/workspace/spaces/globex/restore", json!({}));
    assert_eq!(bucket_list(&b)["spaces"]["globex"].get("state"), None);
    assert_eq!(sees(&c, &priya_c), ids(&["acme", "globex"]));
    std::thread::sleep(std::time::Duration::from_millis(2100));
    assert_eq!(sees(&a, &priya), ids(&["acme", "globex"]));
    // delete for good, from Archived only: the entry leaves the list, its folder is never used again
    let (st, j) = a.page("/api/workspace/spaces/old/delete", "Dana", json!({ "confirm": "old" }));
    assert!(st == 400 && j["error"].as_str().unwrap().contains("is not archived"), "{}", j);
    ok(&a, "/api/workspace/spaces/old/archive", json!({}));
    let folder = bucket_list(&b)["spaces"]["old"]["folder"].as_str().unwrap().to_string();
    let j = ok(&a, "/api/workspace/spaces/old/delete", json!({ "confirm": "old" }));
    assert_eq!(j["said"].as_str(), Some("deleted old for good"), "{}", j);
    let list = bucket_list(&b);
    assert!(list["spaces"].get("old").is_none() && list["retired"] == json!([folder]), "{}", list);
    assert_eq!(list["spaces"].as_object().unwrap().len(), 2, "{}", list);
    // every server closes it with its next look
    a.get("/api/spaces", "Dana");
    assert!(!a.get("/api/spaces", "Dana").to_string().contains("\"old\""));
    std::thread::sleep(std::time::Duration::from_millis(2100));
    c.get("/api/spaces", "Dana");
    assert!(!c.get("/api/spaces", "Dana").to_string().contains("\"old\"") && archived(&c).is_empty());
    drop((a, c));
    let _ = fs::remove_dir_all(&s);
}

/// The structure lane's merge archives the space it merged from, on a bucket through the same list: the people who
/// open the workspace's spaces see what they did, less the merged one, and Restore brings it back.
#[test]
fn a_merge_on_a_bucket_archives_through_the_one_list() {
    let (b, s) = (StandIn::start(), scratch("list-merge"));
    let place = bucket(&b);
    restaurant(&s.join("a/acme"));
    let a = Server::start(&s.join("a"), &place);
    ok(&a, "/api/spaces", json!({ "name": "globex" }));
    ok(&a, "/s/globex/api/create", json!({ "kind": "type", "name": "Campaign", "content": "entity: Campaign\ndescription: A season's offer.\nproperties:\n  id: { type: string, key: true, description: Its number. }\n" }));
    ok(&a, "/s/globex/api/draft/publish", json!({}));
    let kit = add(&a, "Kit", json!({ "every": { "role": "reader" } }));
    assert_eq!(sees(&a, &kit), ids(&["acme", "globex"]));
    // the merge, then Publish: each step one save of one space; the last archives globex on the bucket's list
    ok(&a, "/s/globex/api/structure/merge", json!({ "into": "acme" }));
    let done = ok(&a, "/api/structure/publish", json!({}));
    assert!(done["summary"].as_str().unwrap().starts_with("Published"), "{}", done);
    let list = bucket_list(&b);
    assert_eq!(list["spaces"]["globex"]["state"].as_str(), Some("archived"), "{}", list);
    assert!(list["spaces"]["globex"]["folder"].is_string() && list["spaces"].as_object().unwrap().len() == 2, "kept whole: {}", list);
    assert_eq!(sees(&a, &kit), ids(&["acme"]));
    assert_eq!(archived(&a), ids(&["globex"]));
    // a second server: the same
    let c = Server::start(&s.join("c"), &place);
    assert!(fs::read_to_string(c.dir.join("acme/types/campaign.yaml")).unwrap_or_default().contains("entity: Campaign") || on_main_has(&c, "acme", "Campaign"), "Campaign is in acme now");
    assert_eq!(archived(&c), ids(&["globex"]));
    // Restore: Kit sees it again
    ok(&a, "/api/workspace/spaces/globex/restore", json!({}));
    assert_eq!(sees(&a, &kit), ids(&["acme", "globex"]));
    drop((a, c));
    let _ = fs::remove_dir_all(&s);
}

/// Whether `name` is an entity on main of `space`, as this server lists it.
fn on_main_has(srv: &Server, space: &str, name: &str) -> bool {
    let (st, j) = srv.http("GET", &format!("/s/{}/api/list?kind=entity&limit=500", space), &[("Authorization", &format!("Bearer {}", TOKEN))], None);
    st == 200 && j.to_string().contains(&format!("\"{}\"", name))
}
