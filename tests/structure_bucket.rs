//! Changing a workspace's spaces on your branch (specs/2026-12-18-changing-spaces-on-your-branch.md) on a workspace
//! kept in a bucket (slice B): the real program, several servers, one stand-in bucket. Every move and every step of
//! Publish is one save of one space; the record of a branch's structure and of a publish in progress are the
//! workspace's own files, saved with the team; a space made on a branch is listed as `branch` until it goes live.
//!
//! acme is today's kind of bucket of one space (the restaurant's starter: Customer, whose link `owns` goes to Account).
//! Priya splits Account off into a new space, `globex-eu`, while Sam keeps editing acme on main.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use support::StandIn;

fn place(b: &StandIn) -> Place {
    Place { address: "gs://restaurant/acme".into(), env: vec![("STORAGE_EMULATOR_HOST".into(), b.url.clone())] }
}

fn current(b: &StandIn, name: &str) -> Json {
    serde_json::from_slice(&b.files()[name]).unwrap()
}

/// The workspace's list of spaces as the bucket has it (slice B's `spaces.json`).
fn list(b: &StandIn) -> Json {
    let first = current(b, "acme/current.json");
    let named = first["files"]["spaces.json"].as_str().unwrap_or_else(|| panic!("no list in {}", first)).to_string();
    serde_json::from_slice(&b.files()[&format!("acme/{}", named)]).unwrap()
}

/// The workspace's own files the bucket keeps with the team: their names.
fn workspace_files(b: &StandIn) -> Vec<String> {
    let first = current(b, "acme/current.json");
    first["files"].as_object().map(|o| o.keys().filter(|k| k.starts_with("workspace-")).cloned().collect()).unwrap_or_default()
}

/// A bucket of one space made by today's kind of server, and a server that opens it as a workspace.
fn acme(tag: &str) -> (StandIn, std::path::PathBuf, Place, Server) {
    let (b, s) = (StandIn::start(), scratch(tag));
    let place = place(&b);
    let old_dir = s.join("acme");
    restaurant(&old_dir);
    {
        let old = Server::start(&old_dir, &place);
        assert!(old.publish("Dana", "Shift"));
    }
    let a = Server::start(&s.join("a"), &place);
    (b, s, place, a)
}

fn ok(srv: &Server, path: &str, who: &str, body: Json) -> Json {
    let (st, j) = srv.page(path, who, body);
    assert_eq!(st, 200, "POST {} as {}: {}", path, who, j);
    j
}

/// A file of a space on main, in a server's working copy, once it had time to look.
fn on_main(srv: &Server, rel: &str) -> String {
    std::thread::sleep(std::time::Duration::from_millis(2100));
    srv.http("GET", "/healthz", &[], None);
    srv.get("/api/spaces", "Dana");
    fs::read_to_string(srv.dir.join(rel)).unwrap_or_default()
}

#[test]
fn priyas_week_on_a_bucket() {
    let (b, s, place, a) = acme("st-week");
    // Mon: a space on Priya's branch, listed as `branch`, hers; the record of it is a workspace file in the bucket
    ok(&a, "/api/structure/space", "Priya", json!({ "name": "globex-eu" }));
    let l = list(&b);
    assert_eq!((l["spaces"]["globex-eu"]["state"].as_str(), l["spaces"]["globex-eu"]["by"].as_str()), (Some("branch"), Some("Priya")), "{}", l);
    assert!(workspace_files(&b).contains(&"workspace-branch-priya.json".to_string()), "{:?}", workspace_files(&b));
    // the move: Account to globex-eu; Customer still links to it, so a retired stub stays in acme
    let moved = ok(&a, "/s/acme/api/structure/move", "Priya", json!({ "to": "globex-eu", "names": [{ "kind": "entity", "name": "Account" }] }));
    // the word wallet, which means Account, comes with it
    assert_eq!((moved["moved"].as_u64(), moved["stubs"].as_u64()), (Some(2), Some(1)), "{}", moved);
    assert!(moved.to_string().contains("wallet came with Account"), "{}", moved);
    // its guardrails would go with it, but close_account, which stays, checks them: they stay, and the answer says so
    assert!(moved.to_string().contains("ACC-001, ACC-002 stay in acme, since something there still names them"), "{}", moved);
    assert!(!workspace_files(&b).iter().any(|f| f.starts_with("workspace-moving-")), "the move in progress is gone once every save is in");
    // Tue: Sam changes Account on main
    ok(&a, "/s/acme/api/patch", "Sam", json!({ "op": "set_type_description", "type": "Account", "text": "A balance one customer holds, in euros." }));
    ok(&a, "/s/acme/api/draft/publish", "Sam", json!({}));
    // Wed: Update my branch follows it
    let up = ok(&a, "/api/structure/update", "Priya", json!({}));
    assert!(up["summary"].as_str().unwrap().contains("followed it to globex-eu"), "{}", up);
    // the per-space Publish is refused; the branch publishes as one
    let (st, j) = a.page("/s/acme/api/draft/publish", "Priya", json!({}));
    assert_eq!(st, 409, "{}", j);
    // Fri: Publish, each step one save of one space
    let done = ok(&a, "/api/structure/publish", "Priya", json!({}));
    assert!(done["summary"].as_str().unwrap().starts_with("Published Priya's branch"), "{}", done);
    // a server that opens the bucket now has it all
    let c = Server::start(&s.join("c"), &place);
    let account = on_main(&c, "globex-eu/types/account.yaml");
    assert!(account.contains("entity: Account") && account.contains("in euros"), "Account is live in globex-eu, Sam's change in it: {}", account);
    let customer = on_main(&c, "acme/types/customer.yaml");
    assert!(customer.contains("use: globex-eu:entity:Account"), "a retired stub stays in acme: {}", customer);
    assert_eq!(list(&b)["spaces"]["globex-eu"]["state"].as_str(), None, "live now (live is said by saying nothing): {}", list(&b));
    assert!(workspace_files(&b).iter().all(|f| !f.starts_with("workspace-branch-") && f != "workspace-publishing.json"), "{:?}", workspace_files(&b));
    drop((a, c));
}

#[test]
fn an_interrupted_publish_on_a_bucket_is_finished_by_a_second_server() {
    let (b, s, place, mut a) = acme("st-resume");
    ok(&a, "/s/acme/api/structure/split", "Priya", json!({ "name": "globex-eu", "names": [{ "kind": "entity", "name": "Account" }] }));
    ok(&a, "/s/acme/api/patch", "Priya", json!({ "op": "set_type_description", "type": "Customer", "text": "A person or company that signed up with us, anywhere." }));
    ok(&a, "/s/acme/api/patch", "Sam", json!({ "op": "set_property_description", "type": "Customer", "property": "country", "text": "Where they live, as a two-letter code." }));
    ok(&a, "/s/acme/api/draft/publish", "Sam", json!({}));
    // step 3 (Account out of acme) is refused: main changed customer.yaml since the branch began
    let (st, j) = a.page("/api/structure/publish", "Priya", json!({}));
    assert_eq!(st, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("Step 3 of 3"), "{}", j);
    assert!(workspace_files(&b).contains(&"workspace-publishing.json".to_string()), "the publish in progress is in the bucket");
    // the server stops as a computer that loses its power
    a.kill();
    // a second server, on an empty folder: Account is in both places, never in neither
    let c = Server::start(&s.join("c"), &place);
    assert!(on_main(&c, "globex-eu/types/account.yaml").contains("entity: Account"));
    assert!(!on_main(&c, "acme/types/customer.yaml").contains("use: globex-eu"), "not taken out of acme yet");
    let seen = c.get("/api/structure", "Priya");
    assert_eq!(seen["publishing"]["words"].as_str(), Some("Publishing Priya's branch… 2 of 3 steps"), "{}", seen);
    ok(&c, "/api/structure/update", "Priya", json!({}));
    let done = ok(&c, "/api/structure/finish", "Priya", json!({}));
    assert!(done["summary"].as_str().unwrap().contains("3 steps"), "{}", done);
    // a third server: one place for Account, both changes to Customer
    let d = Server::start(&s.join("d"), &place);
    let customer = on_main(&d, "acme/types/customer.yaml");
    assert!(customer.contains("use: globex-eu:entity:Account") && customer.contains("anywhere") && customer.contains("two-letter code"), "{}", customer);
    assert!(on_main(&d, "globex-eu/types/account.yaml").contains("entity: Account"));
    assert!(workspace_files(&b).iter().all(|f| !f.starts_with("workspace-branch-") && f != "workspace-publishing.json"), "{:?}", workspace_files(&b));
    drop((c, d));
}

/// One of the workspace's own files as the bucket keeps it.
fn workspace_file(b: &StandIn, name: &str) -> Json {
    let first = current(b, "acme/current.json");
    let named = first["files"][name].as_str().unwrap_or_else(|| panic!("no {} in {}", name, first)).to_string();
    serde_json::from_slice(&b.files()[&format!("acme/{}", named)]).unwrap()
}

/// E-B2 of the engineering review: Ask for review, Not now and setting an AI's suggestion aside are saves like every
/// other structure write: in the bucket at once, and seen by a second server.
#[test]
fn an_ask_and_a_not_now_go_into_the_bucket_and_a_second_server_sees_them() {
    let (b, s, place, a) = acme("st-ask");
    ok(&a, "/api/structure/space", "Priya", json!({ "name": "globex-eu" }));
    ok(&a, "/s/acme/api/structure/move", "Priya", json!({ "to": "globex-eu", "names": [{ "kind": "entity", "name": "Account" }] }));
    ok(&a, "/api/structure/ask", "Priya", json!({ "says": "the EU arm" }));
    assert_eq!(workspace_file(&b, "workspace-branch-priya.json")["asked"]["says"].as_str(), Some("the EU arm"), "the ask is in the bucket");
    let other = Server::start(&s.join("b"), &place);
    let asked = other.get("/api/structure", "Lee")["asked_of_me"].clone();
    assert!(asked.to_string().contains("the EU arm"), "{}", asked);
    ok(&other, "/api/structure/not_now", "Lee", json!({ "draft": "priya", "says": "after the audit" }));
    assert_eq!(workspace_file(&b, "workspace-branch-priya.json")["not_now"]["says"].as_str(), Some("after the audit"));
    std::thread::sleep(std::time::Duration::from_millis(2100));
    assert!(a.get("/api/structure", "Priya")["mine"]["not_now"].to_string().contains("after the audit"), "the first server sees it after its look");
}

/// 0.4.32: a shared base split out on a bucket: the same two spaces a split writes, one save each. acme builds on
/// the new base and reads Account through it, with no retired stub left; a second server has it all.
#[test]
fn a_shared_base_split_out_on_a_bucket() {
    let (_b, s, place, a) = acme("st-base");
    let done = ok(&a, "/api/structure/split", "Priya", json!({ "space": "acme", "name": "acme-shapes", "names": [{ "kind": "entity", "name": "Account" }], "as_base": true, "description": "What every customer's space shares." }));
    assert!(!done.to_string().contains("retired stub"), "{}", done);
    let published = ok(&a, "/api/structure/publish", "Priya", json!({}));
    assert!(published["summary"].as_str().unwrap().starts_with("Published Priya's branch"), "{}", published);
    let c = Server::start(&s.join("c"), &place);
    let man = on_main(&c, "acme/ontology.yaml");
    assert!(man.contains("space: acme-shapes"), "acme builds on the base: {}", man);
    let base: String = fs::read_dir(c.dir.join("acme-shapes/types")).unwrap().flatten().map(|e| fs::read_to_string(e.path()).unwrap_or_default()).collect();
    assert!(base.contains("Account"), "{}", base);
    let customer = on_main(&c, "acme/types/customer.yaml");
    assert!(!customer.contains("acme-shapes:entity:Account") && !customer.contains("retired"), "no stub: {}", customer);
    drop((a, c));
}

/// 0.4.38, item 1 as the hosted app runs it: on a workspace in a bucket, a person's own AI makes a space, keeps the first
/// answers and saves into it in its next calls. The bucket has all three at once, a second server serves them, and the
/// page's own list of steps there is the same.
#[test]
fn an_ai_makes_a_space_on_a_bucket_and_a_second_server_has_it() {
    let (b, s, place, a) = acme("st-ai");
    // Sam, on the team, may edit every space; their Claude is set to suggest, as every connection starts
    let (st, j) = a.page("/api/team", "Dana", json!({ "name": "Sam", "access": { "every": { "role": "editor" } } }));
    assert_eq!(st, 200, "{}", j);
    let link = j["added"]["token"].as_str().unwrap().to_string();
    let (_, all) = a.raw("GET", &format!("/?token={}", link), "", "");
    let cookie = all.lines().find_map(|l| l.to_lowercase().starts_with("set-cookie:").then(|| l[11..].split(';').next().unwrap_or("").trim().to_string())).unwrap();
    let (st, j) = a.http("POST", "/api/tokens", &[("Cookie", cookie.as_str()), ("X-Lorefile", "page")], Some(&json!({ "app": "Claude" })));
    assert_eq!(st, 200, "{}", j);
    let claude = j["made"]["token"].as_str().unwrap().to_string();
    let call = |srv: &Server, tool: &str, args: Json| -> Json {
        let (st, j) = srv.tool(&claude, tool, args);
        assert!(st == 200 && j["result"]["isError"] != true, "{}: {} {}", tool, st, j);
        let t = j["result"]["content"][0]["text"].as_str().unwrap().to_string();
        serde_json::from_str(&t).unwrap_or_else(|_| json!({ "text": t }))
    };
    // (acme keeps a private definition, so in a space on it what an AI saves waits for a person, as it always has: this one
    // stands alone)
    let made = call(&a, "make_space", json!({ "name": "client-globex", "description": "Globex's shop.", "builds_on": [] }));
    assert_eq!(made["made"], "client-globex", "{:#}", made);
    let kept = call(&a, "propose_patch", json!({ "space": "client-globex", "op": "setup_answers", "answers": { "purpose": "Reporting for Globex" } }));
    assert_eq!(kept["kept"], "setup_answers", "{:#}", kept);
    let saved = call(&a, "propose_patch", json!({ "space": "client-globex", "op": "add_source", "connection": "globex_bigquery", "kind": "bigquery", "description": "Globex's warehouse", "reason": "Where their data is" }));
    assert_eq!(saved["ok"], true, "{:#}", saved);
    assert!(list(&b).to_string().contains("client-globex"), "{}", list(&b));
    assert!(workspace_file(&b, "workspace-advice.json").to_string().contains("Reporting for Globex"));
    let read = call(&a, "list", json!({ "space": "client-globex", "kind": "source" }));
    assert!(read.to_string().contains("globex_bigquery"), "Sam's Claude reads its own save where it saved it: {}", read);
    let other = Server::start(&s.join("b"), &place);
    let spaces = call(&other, "spaces", json!({}));
    assert!(spaces.to_string().contains("client-globex"), "{}", spaces);
    let read = call(&other, "list", json!({ "space": "client-globex", "kind": "source" }));
    assert!(read.to_string().contains("globex_bigquery"), "Sam's Claude reads its own save there: {}", read);
    let (st, steps) = other.http("GET", "/s/client-globex/api/next-steps", &[("Cookie", cookie.as_str()), ("X-Lorefile", "page")], None);
    assert!(st == 200 && steps["answered"].to_string().contains("Reporting for Globex"), "{} {}", st, steps);
}
