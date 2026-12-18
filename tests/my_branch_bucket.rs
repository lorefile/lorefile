//! My branch on several servers and one bucket (specs/2026-12-15-my-branch.md, Part 7): Sam's AI saves to Sam's
//! branch through any server, two saves at the same moment both land or the second is told to send again, an
//! AI connection with no MCP session reads the same branch on every server, and a long branch folds its packs.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::Path;
use support::StandIn;

/// The restaurant's space with nothing private, so a person's AI app may save to its branch.
fn space(dir: &Path) {
    restaurant(dir);
    let _ = fs::remove_dir_all(dir.join("private"));
}

/// An MCP tool call with this bearer, on this server: the answer's text.
fn call(srv: &Server, bearer: &str, tool: &str, args: Json) -> String {
    let auth = format!("Bearer {}", bearer);
    let (st, j) = srv.http("POST", "/mcp", &[("Authorization", auth.as_str()), ("Accept", "application/json, text/event-stream")], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } })));
    assert_eq!(st, 200, "{}", j);
    j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string()
}

/// Sam, on the team, with a token for Claude: (Sam's cookie, Claude's token).
fn sam(srv: &Server) -> (String, String) {
    let dana = srv.cookie();
    let (st, j) = srv.http("POST", "/api/team", &[("Cookie", dana.as_str()), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana")], Some(&json!({ "name": "Sam" })));
    assert_eq!(st, 200, "{}", j);
    let link = j["added"]["token"].as_str().unwrap().to_string();
    let (_, all) = srv.raw("GET", &format!("/?token={}", link), "", "");
    let cookie = all.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).map(|c| c.split(';').next().unwrap().to_string()).unwrap();
    let (st, j) = srv.http("POST", "/api/tokens", &[("Cookie", cookie.as_str()), ("X-Lorefile", "page")], Some(&json!({ "app": "Claude" })));
    assert_eq!(st, 200, "{}", j);
    (cookie, j["made"]["token"].as_str().unwrap().to_string())
}

#[test]
fn two_servers_save_to_one_branch_and_read_it_alike() {
    let (b, s) = (StandIn::start(), scratch("my-branch"));
    let place = Place::of(&b);
    space(&s.join("0/hr"));
    let flags = ["--no-mcp-sessions", "--public-url", "https://hr.restaurant.test"];
    let srv: Vec<Server> = (0..2).map(|i| Server::try_start(&s.join(format!("{}/hr", i)), &place, &flags).unwrap_or_else(|e| panic!("{}", e))).collect();
    let (sams, claude) = sam(&srv[0]);
    std::thread::sleep(std::time::Duration::from_millis(300));

    // two saves at the same moment, one on each server: each lands, one after the other, or is told to send again
    let go = std::sync::Barrier::new(2);
    let said = at_once(vec![
        Box::new(|| { go.wait(); call(&srv[0], &claude, "propose_patch", json!({ "op": "add_term", "term": "double", "means": "Customer", "reason": "x" })) }) as Box<dyn FnOnce() -> String + Send>,
        Box::new(|| { go.wait(); call(&srv[1], &claude, "propose_patch", json!({ "op": "add_term", "term": "split", "means": "Customer", "reason": "x" })) }),
    ]);
    let landed: Vec<&String> = said.iter().filter(|t| t.contains("\"saved_to\": \"your branch\"")).collect();
    assert!(landed.len() == 2 || said.iter().any(|t| t.contains("send it again")), "{:?}", said);
    let current: Json = serde_json::from_slice(&b.files()["hr/current.json"]).unwrap();
    assert!(current["branches"].get("drafts/sam").is_some(), "the branch is the bucket's: {}", current);

    // no MCP session: any server reads Sam's branch, marked
    for x in &srv {
        let found = call(x, &claude, "search", json!({ "query": "double" }));
        if landed.iter().any(|t| t.contains("double")) {
            assert!(found.contains("in your branch, not yet published"), "{}", found);
        }
    }
    // the page of Sam's on the other server sees the same saves
    let (_, d) = srv[1].http("GET", "/api/draft/saves", &[("Cookie", sams.as_str())], None);
    assert_eq!(d["unpublished"].as_u64(), Some(landed.len() as u64), "{}", d);

    // a long branch: sixty saves, and its packs are folded so a cold server reads few files
    for i in 0..60 {
        let t = call(&srv[i % 2], &claude, "propose_patch", json!({ "op": "add_term", "term": format!("rota{}", i), "means": "Customer", "reason": "x" }));
        assert!(t.contains("saved_to"), "{}", t);
    }
    // what counts is what current.json names: older packs may wait in the bucket until they are swept
    let current: Json = serde_json::from_slice(&b.files()["hr/current.json"]).unwrap();
    let packs = current["branches"]["drafts/sam"]["packs"].as_array().map(|a| a.len()).unwrap_or_else(|| panic!("{}", current["branches"]));
    assert!(packs < 50, "{} packs for one branch of 62 saves", packs);
    let (_, d) = srv[0].http("GET", "/api/draft/saves", &[("Cookie", sams.as_str())], None);
    assert_eq!(d["unpublished"].as_u64(), Some(landed.len() as u64 + 60));
    srv.iter().for_each(|x| whole(&x.space()));
    let _ = fs::remove_dir_all(&s);
}
