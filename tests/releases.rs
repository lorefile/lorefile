//! Named releases (specs/2026-12-16-releases-and-email.md, Part A), end to end with the real program: Priya
//! marks the December release on the page, ChatGPT reads main and says how it stands to the release, reads the
//! release when asked, is refused a check at it; Go back is one save on Priya's branch that Publish takes to main;
//! the page reads the release ("Read it") and can't write while it does; Remove takes the name only. Made-up
//! people and a made-up restaurant only.
#![cfg(all(unix, feature = "cli"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::fs;
use std::path::Path;

/// A server on this folder, with no bucket.
fn here(dir: &Path, extra: &[&str]) -> Server {
    Server::try_start(dir, &Place { address: String::new(), env: vec![] }, extra).unwrap_or_else(|e| panic!("{}", e))
}

/// An MCP tool call on the agent token: (the answer's text, whether it is an error).
fn ai(srv: &Server, tool: &str, args: Json) -> (String, bool) {
    let (st, j) = srv.tool(AGENT, tool, args);
    assert_eq!(st, 200, "{}", j);
    (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string(), j["result"]["isError"] == true)
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON: {}", text))
}

/// The restaurant's space with its history begun, as a person who started it would have it.
fn space(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let s = scratch(&format!("releases-{}", tag));
    let dir = s.join("hr");
    restaurant(&dir);
    commit_by_hand(&dir, "First");
    (s, dir)
}

#[test]
fn priyas_december_release_end_to_end() {
    let (s, dir) = space("priya");
    let srv = here(&dir, &[]);
    let main_before = git(&dir, &["rev-parse", "HEAD"]);

    // nothing yet: the list is empty, and summary says nothing of releases
    let rl = srv.get("/api/releases", "Priya Shah");
    assert_eq!((rl["on"].as_bool(), rl["releases"].as_array().map(|a| a.len()), rl["can_mark"].as_bool()), (Some(true), Some(0), Some(true)), "{}", rl);
    assert!(rl["main_now"]["entities"].as_u64().is_some(), "{}", rl);
    let (sum, _) = ai(&srv, "summary", json!({}));
    assert!(!sum.contains("Latest release"), "{}", sum);

    // an agent never marks one: its token is refused on the page's address
    let (st, j) = srv.http("POST", "/api/releases/mark", &[("X-Lorefile", "page"), ("Authorization", &format!("Bearer {}", AGENT))], Some(&json!({ "name": "Sneaky release", "by": "Priya Shah" })));
    assert_eq!(st, 403, "{}", j);
    // and no MCP tool marks, removes or goes back
    let (t, err) = ai(&srv, "releases", json!({ "name": "nothing" }));
    assert!(err && t.contains("no release yet"), "{}", t);

    // Priya marks it on the page
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "December release", "note": "Agreed with Sam for the board pack" }));
    assert_eq!(st, 200, "{}", j);
    assert_eq!(j["release"]["id"], "december-release", "{}", j);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), main_before, "main does not move");
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the folder stays on main");
    // the same id again is refused, in words
    let (st, j) = srv.page("/api/releases/mark", "Sam Lee", json!({ "name": "december RELEASE" }));
    assert_eq!(st, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().starts_with("There is already a release called December release"), "{}", j);
    // a name is needed, and a short one
    assert_eq!(srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "  " })).0, 409);
    assert_eq!(srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "x".repeat(61) })).0, 409);
    let log = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap();
    assert!(log.contains("marked the release 'December release'"), "{}", log);

    // Needs you and the lanes don't count it
    let lanes = srv.get("/api/git/log?lanes=1&limit=100", "Priya Shah");
    assert!(!lanes.to_string().contains("releases/"), "{}", lanes["lanes"]);

    // the next day: a Partner, published
    assert!(srv.publish("Priya Shah", "Partner"));
    let rl = srv.get("/api/releases", "Priya Shah");
    assert_eq!(rl["releases"][0]["changes_since"], 1, "{}", rl);
    assert_eq!(rl["releases"][0]["changed"], json!(["Partner"]), "{}", rl);

    // finance asks ChatGPT: summary says how main stands to the release, and never a private word
    let (sum, _) = ai(&srv, "summary", json!({}));
    assert!(sum.contains("Latest release: December release, ") && sum.contains("by Priya Shah") && sum.contains("`main` has 1 change since (Partner)."), "{}", sum);
    assert!(!sum.contains("golden handshake"), "{}", sum);
    // describe at the release: Partner is not in it, and main has it
    let (t, err) = ai(&srv, "describe", json!({ "name": "Partner", "release": "december-release" }));
    assert!(err && t.starts_with("Read from the December release (") && t.contains("by Priya Shah), not from main.") && t.contains("Partner is not in the December release: it is on main now"), "{}", t);
    // what it does have, with `read_from` first
    let (t, err) = ai(&srv, "describe", json!({ "name": "Customer", "release": "December release" }));
    assert!(!err, "{}", t);
    assert!(t.trim_start().starts_with("{\n  \"read_from\""), "{}", t);
    assert_eq!(json_of(&t)["read_from"]["release"]["id"], "december-release");
    let (t, _) = ai(&srv, "list", json!({ "kind": "entity", "release": "december-release" }));
    assert!(!t.contains("\"Partner\""), "{}", t);
    let (t, _) = ai(&srv, "list", json!({ "kind": "entity" }));
    assert!(t.contains("Partner"), "main has it: {}", t);
    // checks answer from main
    for tool in ["validate", "constraints_for"] {
        let (t, err) = ai(&srv, tool, json!({ "action": "close_account", "name": "Customer", "release": "december-release" }));
        assert!(err && t.starts_with("Checks answer from main"), "{}: {}", tool, t);
    }
    // an unknown release is refused with the list
    let (t, err) = ai(&srv, "search", json!({ "query": "customer", "release": "november" }));
    assert!(err && t.contains("no release called \u{201c}november\u{201d}") && t.contains("December release"), "{}", t);
    // the releases tool: the list, and what changed since one
    let (t, _) = ai(&srv, "releases", json!({}));
    let j = json_of(&t);
    assert_eq!((j["releases"][0]["name"].as_str(), j["releases"][0]["changes_since"].as_u64()), (Some("December release"), Some(1)), "{}", t);
    let (t, _) = ai(&srv, "releases", json!({ "name": "december-release" }));
    let j = json_of(&t);
    assert_eq!(j["changes"][0]["label"], "Partner", "{}", t);
    assert!(j["say"].as_str().unwrap().starts_with("`main` has 1 change since (Partner)"), "{}", t);

    // Read it: the page reads the release, and can't write while it does
    let me = [("X-Lorefile-Me", "Priya Shah"), ("X-Lorefile-Release", "december-release")];
    let cookie = srv.cookie();
    let (st, j) = srv.http("GET", "/api/list?kind=entity&limit=50", &[me[0], me[1], ("Cookie", &cookie)], None);
    assert_eq!(st, 200, "{}", j);
    assert!(!j.to_string().contains("Partner"), "{}", j);
    let (st, j) = srv.http("GET", "/api/yaml?file=types/partner.yaml", &[me[0], me[1], ("Cookie", &cookie)], None);
    assert_eq!(st, 404, "{}", j);
    let (st, j) = srv.http("POST", "/api/create", &[me[0], me[1], ("Cookie", &cookie), ("X-Lorefile", "page")], Some(&json!({ "kind": "type", "name": "Rota", "content": "entity: Rota\ndescription: x.\nproperties:\n  id: { type: string, key: true, description: x. }\n" })));
    assert_eq!((st, j["reading_release"].as_bool()), (403, Some(true)), "{}", j);
    let (st, j) = srv.http("POST", "/api/check", &[me[0], me[1], ("Cookie", &cookie), ("X-Lorefile", "page")], Some(&json!({ "action": "close_account", "inputs": {} })));
    assert!(st == 403 && j["error"].as_str().unwrap_or_default().starts_with("Checks answer from main"), "{} {}", st, j);
    let (st, _) = srv.http("GET", "/api/summary", &[me[0], ("X-Lorefile-Release", "gone-release"), ("Cookie", &cookie)], None);
    assert_eq!(st, 404);

    // What changed since, on the page
    let since = srv.get("/api/releases/since?id=december-release", "Priya Shah");
    assert_eq!(since["changes_since"], 1, "{}", since);

    // Go back: one save on Priya's branch; main unchanged until she publishes
    let main_now = git(&dir, &["rev-parse", "HEAD"]);
    let (st, j) = srv.page("/api/releases/go_back", "Priya Shah", json!({ "id": "december-release" }));
    assert_eq!(st, 200, "{}", j);
    assert!(j["summary"].as_str().unwrap().starts_with("Go back to the December release: puts back 1 definition"), "{}", j);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), main_now, "main waits for Publish");
    assert!(dir.join("types/partner.yaml").exists());
    let saves = srv.get("/api/draft/saves", "Priya Shah");
    assert_eq!(saves["unpublished"], 1, "{}", saves);
    let (st, j) = srv.page("/api/draft/publish", "Priya Shah", json!({}));
    assert_eq!(st, 200, "{}", j);
    // every definition file is the release's again; History keeps every commit
    for f in ["types/customer.yaml", "constraints/basics.yaml", "glossary.yaml"] {
        assert_eq!(git(&dir, &["rev-parse", &format!("HEAD:{}", f)]), git(&dir, &["rev-parse", &format!("releases/december-release:{}", f)]), "{}", f);
    }
    assert!(!dir.join("types/partner.yaml").exists());
    assert!(git(&dir, &["log", "--format=%s"]).contains("Partner"), "History keeps it");
    // nothing more to put back
    let (st, j) = srv.page("/api/releases/go_back", "Priya Shah", json!({ "id": "december-release" }));
    assert_eq!(st, 409, "{}", j);

    // Remove: the name only
    let marker = git(&dir, &["rev-parse", "releases/december-release"]);
    let (st, j) = srv.page("/api/releases/remove", "Priya Shah", json!({ "id": "december-release" }));
    assert_eq!(st, 200, "{}", j);
    assert_eq!(srv.get("/api/releases", "Priya Shah")["releases"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(git(&dir, &["cat-file", "-t", &marker]), "commit", "the commit stays");
    let (sum, _) = ai(&srv, "summary", json!({}));
    assert!(!sum.contains("Latest release"), "{}", sum);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// What changed since a release is said as an AI reads the space: a kind that picks other rows by a private field now
/// does so, and neither which field nor which value is said.
#[test]
fn what_a_kind_picks_by_is_not_said_in_what_changed_since_a_release() {
    let (s, dir) = space("picks");
    let acme = |d: &str, v: &str| format!("entity: Acme\ndescription: {}\nextends: Buyer\nwhere: {{ email: {} }}\n", d, v);
    fs::write(dir.join("types/buyer.yaml"), "entity: Buyer\ndescription: Who buys.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  email: { type: string, private: true, description: Where to write. }\n").unwrap();
    fs::write(dir.join("types/acme.yaml"), acme("The one.", "priya@acme.example")).unwrap();
    commit_by_hand(&dir, "Acme");
    let srv = here(&dir, &[]);
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "December release" }));
    assert_eq!(st, 200, "{}", j);
    // the value alone: for who may not see it nothing changed
    fs::write(dir.join("types/acme.yaml"), acme("The one.", "lee@acme.example")).unwrap();
    commit_by_hand(&dir, "They moved");
    let (t, err) = ai(&srv, "releases", json!({ "name": "december-release" }));
    assert!(!err && json_of(&t)["changes_since"] == 0 && !t.contains("@acme.example"), "{}", t);
    fs::write(dir.join("types/acme.yaml"), acme("Our first buyer.", "lee@acme.example")).unwrap();
    commit_by_hand(&dir, "Said better");
    let (t, err) = ai(&srv, "releases", json!({ "name": "december-release" }));
    assert!(!err && t.contains("Acme now picks Buyer's rows where a private field has a certain value"), "{}", t);
    for args in [json!({ "name": "Acme" }), json!({ "name": "Acme", "release": "december-release" }), json!({ "name": "Buyer", "release": "december-release" })] {
        let (d, err) = ai(&srv, "describe", args);
        assert!(!err && d.contains("a private field has a certain value"), "{}", d);
        assert!(!format!("{}{}", t, d).contains("@acme.example"), "{}{}", t, d);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn with_a_required_review_going_back_waits_for_another_person() {
    let (s, dir) = space("review");
    let srv = here(&dir, &["--require-review"]);
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "December release" }));
    assert_eq!(st, 200, "a person may still mark one: it changes no definition: {}", j);
    // a word added on main (by somebody else's accepted branch: here, by hand)
    fs::write(dir.join("glossary.yaml"), fs::read_to_string(dir.join("glossary.yaml")).unwrap() + "  - term: regular\n    means: Customer\n").unwrap();
    commit_by_hand(&dir, "A word");
    let (st, j) = srv.page("/api/releases/go_back", "Priya Shah", json!({ "id": "december-release" }));
    assert_eq!(st, 200, "{}", j);
    assert!(j["waits"].as_str().unwrap().contains("ask for a review"), "{}", j);
    let (st, j) = srv.page("/api/draft/publish", "Priya Shah", json!({}));
    assert_eq!(st, 403, "Publish waits for another person: {}", j);
    let (st, j) = srv.page("/api/draft/ask", "Priya Shah", json!({}));
    assert_eq!(st, 200, "{}", j);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_release_name_that_names_a_private_definition_is_never_told() {
    let (s, dir) = space("private");
    let srv = here(&dir, &[]);
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "Golden handshake release", "note": "Before the golden handshake" }));
    assert_eq!(st, 200, "{}", j);
    let (sum, _) = ai(&srv, "summary", json!({}));
    assert!(sum.contains("Latest release: ") && !sum.to_lowercase().contains("golden handshake"), "{}", sum);
    let (t, _) = ai(&srv, "releases", json!({}));
    assert!(!t.to_lowercase().contains("golden handshake"), "{}", t);
    let (t, _) = ai(&srv, "describe", json!({ "name": "Customer", "release": "golden-handshake-release" }));
    assert!(!t.to_lowercase().contains("golden handshake"), "{}", t);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// The security review's B1 (0.4.23): a release is guarded by what main keeps private now. A word under
/// `private/` (which no release holds) named in a public description, and a definition made private after the
/// release, are never told to an AI that may not see private definitions; a read at a release counts nothing.
#[test]
fn a_release_is_guarded_by_what_main_keeps_private_now() {
    let (s, dir) = space("guarded");
    fs::write(dir.join("types/perk.yaml"), "entity: Perk\ndescription: A perk for staff, paid on the golden handshake terms.\nproperties:\n  perk_id: { type: string, key: true, description: Its id. }\n").unwrap();
    fs::write(dir.join("types/bonus.yaml"), "entity: Bonus\ndescription: A bonus for the head chef, agreed at the quokka review. See the Silver parachute rule before you pay one.\nproperties:\n  bonus_id: { type: string, key: true, description: Its id. }\n").unwrap();
    // a guardrail kept only under private/, which no release holds (the security re-check's B1b): its name too
    fs::write(dir.join("private/rules.yaml"), "constraints:\n  - id: PAY-009\n    name: Silver parachute rule\n    applies_to: Perk\n    rule: perk_id != ''\n    severity: warn\n    rationale: Kept between the partners.\n").unwrap();
    fs::write(dir.join("types/tip.yaml"), "entity: Tip\ndescription: Tips for the floor staff. See the Silver parachute rule before you share them.\nproperties:\n  tip_id: { type: string, key: true, description: Its id. }\n").unwrap();
    commit_by_hand(&dir, "Perk, Bonus and Tip");
    let srv = here(&dir, &[]);
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "December release" }));
    assert_eq!(st, 200, "{}", j);
    // after the release, Bonus is made private: its file moves under private/, which history never holds
    fs::create_dir_all(dir.join("private/types")).unwrap();
    fs::rename(dir.join("types/bonus.yaml"), dir.join("private/types/bonus.yaml")).unwrap();
    commit_by_hand(&dir, "Bonus is private now");
    let at = |tool: &str, args: Json| {
        let mut args = args;
        args["release"] = json!("december-release");
        ai(&srv, tool, args)
    };
    // main scrubs the private word; the release does too
    let (t, _) = ai(&srv, "describe", json!({ "name": "Perk" }));
    assert!(t.contains("(private)") && !t.to_lowercase().contains("golden handshake"), "main: {}", t);
    let (t, _) = at("describe", json!({ "name": "Perk" }));
    assert!(t.starts_with("{") && t.contains("read_from") && !t.to_lowercase().contains("golden handshake"), "at the release: {}", t);
    for tool in ["summary", "list"] {
        let (t, _) = at(tool, json!({ "kind": "entity" }));
        assert!(!t.to_lowercase().contains("golden handshake") && !t.contains("Bonus") && !t.contains("quokka"), "{} at the release: {}", tool, t);
    }
    let (t, _) = ai(&srv, "describe", json!({ "name": "Tip" }));
    assert!(t.contains("(private)") && !t.contains("Silver parachute"), "main: {}", t);
    let (t, _) = at("describe", json!({ "name": "Tip" }));
    assert!(t.contains("read_from") && !t.contains("Silver parachute"), "a private guardrail's name at the release: {}", t);
    let (t, _) = at("search", json!({ "query": "Silver parachute" }));
    assert!(!t.contains("Tip"), "search at the release: {}", t);
    let (t, _) = at("search", json!({ "query": "golden handshake" }));
    assert!(!t.contains("Perk") && t.contains("No matches"), "search at the release: {}", t);
    // a definition made private since is not there for this caller, at the release as on main
    let (t, err) = ai(&srv, "describe", json!({ "name": "Bonus" }));
    assert!(err && !t.contains("quokka"), "main: {}", t);
    let (t, _) = at("describe", json!({ "name": "Bonus" }));
    assert!(!t.contains("quokka") && !t.contains("head chef"), "at the release: {}", t);
    let (t, _) = at("search", json!({ "query": "quokka" }));
    assert!(!t.contains("Bonus") && !t.contains("quokka review"), "search at the release: {}", t);
    let (t, _) = ai(&srv, "releases", json!({ "name": "december-release" }));
    assert!(!t.contains("Bonus") && !t.contains("(private)"), "what changed since: {}", t);
    // reads at a release are not counted; a read of main is, and a save writes the counts
    ai(&srv, "describe", json!({ "name": "Customer" }));
    let (st, j) = srv.page("/api/releases/mark", "Priya Shah", json!({ "name": "January release" }));
    assert_eq!(st, 200, "{}", j);
    let counts: Json = serde_json::from_str(&fs::read_to_string(dir.join(".lorefile/usage.json")).unwrap_or_default()).unwrap_or_default();
    // three reads of main (Perk, Tip, Customer); Bonus's error and the reads at the release count nothing
    assert_eq!((counts["space"]["total"].as_u64(), counts["read"]["entity:Perk"]["total"].as_u64(), counts["read"]["entity:Customer"]["total"].as_u64()), (Some(3), Some(1), Some(1)), "{:#}", counts);
    assert!(!counts.to_string().contains("Bonus"), "{:#}", counts);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}
