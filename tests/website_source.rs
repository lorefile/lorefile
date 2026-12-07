//! Websites as a source kind (0.3.6, #10; specs/2026-12-02-format-4-agent-features.md, Step B), end to
//! end: validate, MCP `where_is` (by entity and by address), `instances`, `describe`, `summary`, the
//! ops that save what an agent learns about a site, and the exports.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-site-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

const SOCIAL: &str = "connection: social
kind: website
description: The brand's page on a social network.
url: https://social.example
account: Acme Shop            # the name the site shows when signed in; never a login
pages:
  posts:      /acme/posts/*
  inbox:      /acme/inbox/*
  publishing: /acme/publishing_tools
notes:
  - The account switcher is the avatar, top right. Check the name before posting.
  - Scheduled posts live under Publishing tools, not the feed.
sensitivity: internal
";

/// The spec's shop: a website source, Post bound to its `posts` page, Reply to `inbox`.
fn shop(name: &str) -> PathBuf {
    let d = scratch(name);
    let files = [
        ("ontology.yaml", "name: acme-shop\nversion: 0.1.0\nformat: 5\ndescription: A shop's social page.\n"),
        ("sources/social.yaml", SOCIAL),
        ("types/post.yaml", "entity: Post\ndescription: A post on the brand's page.\nproperties:\n  post_id: { type: string, key: true }\n  author: string\nsource: { connection: social, table: posts, key: post_id, filter: { author: Acme Shop } }\n"),
        ("types/reply.yaml", "entity: Reply\ndescription: A reply in the page's inbox.\nproperties:\n  reply_id: { type: string, key: true }\nsource: { connection: social, table: inbox, key: reply_id }\n"),
    ];
    for (rel, text) in files {
        let p = d.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    d
}

fn validate(dir: &Path) -> Json {
    let out = bin().args(["--json", "validate", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn codes(dir: &Path) -> Vec<(String, String)> {
    validate(dir)["diagnostics"].as_array().cloned().unwrap_or_default().iter().map(|d| (d["code"].as_str().unwrap_or("").to_string(), d["message"].as_str().unwrap_or("").to_string())).collect()
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text))
}

#[test]
fn the_source_validates_with_no_warning_and_is_only_a_warning_to_a_copy_that_doesnt_know_the_kind() {
    let d = shop("clean");
    let c = codes(&d);
    assert!(c.is_empty(), "{:?}", c);
    // under 0.3.4's rules the kind is unknown: the same files with another kind word give one W138 and no error
    fs::write(d.join("sources/social.yaml"), SOCIAL.replace("kind: website", "kind: websitex")).unwrap();
    let c = codes(&d);
    assert!(c.iter().all(|(code, _)| code.starts_with('W')), "{:?}", c);
    assert!(c.iter().any(|(code, _)| code == "W138"), "{:?}", c);
}

#[test]
fn where_is_says_which_page_to_open_signed_in_as_whom() {
    let d = shop("where");
    let mut a = Agent::start(&d);
    let j = json_of(&a.tool("where_is", json!({ "type": "Post" })));
    assert_eq!(j["kind"], "website");
    assert_eq!(j["page"], "posts");
    // `open` is the pattern's fixed start; `matches` the pattern, which the sentence names (0.3.6 review, S6)
    assert_eq!(j["open"], "https://social.example/acme/posts/");
    assert_eq!(j["matches"], "https://social.example/acme/posts/*");
    assert_eq!(j["signed_in_as"], "Acme Shop");
    assert_eq!(j["readable_here"], false);
    assert_eq!(j["notes"].as_array().map(|n| n.len()), Some(2), "{}", j);
    assert_eq!(j["recipe"]["how"], "browse");
    let words = j["recipe"]["words"].as_str().unwrap();
    assert!(words.contains("Open a page that matches https://social.example/acme/posts/*") && words.contains("signed in as Acme Shop") && words.contains("Lorefile never opens a site"), "{}", words);
    assert!(words.contains("Keep only the rows where author is Acme Shop"), "{}", words);
    assert!(j.get("config").is_none(), "no settings block for a website: {}", j);
}

#[test]
fn where_is_by_address_finds_the_page_and_never_repeats_the_query() {
    let d = shop("url");
    let mut a = Agent::start(&d);
    let text = a.tool("where_is", json!({ "url": "https://Social.Example/acme/posts/123?token=s3cr3tvalue#top" }));
    assert!(!text.contains("s3cr3tvalue") && !text.contains("token"), "{}", text);
    let j = json_of(&text);
    assert_eq!(j["url"], "https://social.example/acme/posts/123");
    assert_eq!(j["page"], "posts");
    assert_eq!(j["pattern"], "/acme/posts/*");
    assert_eq!(j["holds"], json!(["Post"]));
    assert_eq!(j["signed_in_as"], "Acme Shop");
    // one segment only: an edit page is not a post
    let (text, error) = a.call("where_is", json!({ "url": "https://other.example/x?session=abc123" }));
    assert!(error, "{}", text);
    // the refusal never repeats the address (0.3.6 review, S7): it lists the sites known
    assert!(text.contains("No website source here covers that address") && text.contains("social (https://social.example)") && !text.contains("other.example"), "{}", text);
    assert!(!text.contains("abc123"), "{}", text);
    // the activity log never has the address's query
    let log = fs::read_to_string(d.join(".lorefile/activity.jsonl")).unwrap_or_default();
    assert!(!log.contains("s3cr3tvalue") && !log.contains("abc123"), "{}", log);
}

#[test]
fn instances_describe_and_summary_say_where_the_site_is() {
    let d = shop("describe");
    let mut a = Agent::start(&d);
    let j = json_of(&a.tool("instances", json!({ "type": "Post" })));
    assert_eq!(j["readable_here"], false);
    assert!(j["hint"].as_str().unwrap().contains("on a website (`social`, page `posts`)"), "{}", j);
    let text = a.tool("describe", json!({ "name": "social" }));
    assert!(text.contains("https://social.example/acme/posts/*") && text.contains("Acme Shop"), "{}", text);
    let s = a.summary(json!({}));
    assert!(s.contains("signed in as Acme Shop · 3 pages"), "{}", s);
}

#[test]
fn a_page_that_isnt_there_an_address_for_an_account_and_a_cookie_are_said() {
    let d = shop("w158");
    fs::write(d.join("types/post.yaml"), "entity: Post\nproperties:\n  post_id: { type: string, key: true }\nsource: { connection: social, table: post, key: post_id }\n").unwrap();
    let c = codes(&d);
    assert!(c.iter().any(|(code, m)| code == "W158" && m.contains("`social` has no page `post`") && m.contains("posts, inbox, publishing")), "{:?}", c);
    fs::write(d.join("sources/social.yaml"), SOCIAL.replace("account: Acme Shop", "account: sam@social.example\ncookie: abcdef0123456789")).unwrap();
    let c = codes(&d);
    assert!(c.iter().any(|(code, m)| code == "W158" && m.contains("account")), "{:?}", c);
    assert!(c.iter().any(|(code, m)| code == "W130" && m.contains("cookie")), "{:?}", c);
    let mut a = Agent::start(&d);
    let text = a.tool("where_is", json!({ "type": "Reply" }));
    assert!(!text.contains("abcdef0123456789"), "{}", text);
}

#[test]
fn two_accounts_on_one_site_are_two_sources() {
    let d = shop("two");
    fs::write(d.join("sources/social_owner.yaml"), "connection: social_owner\nkind: website\ndescription: The owner's own profile on the same network.\nurl: https://social.example\naccount: Sam Rivera\npages:\n  profile: /sam/posts/*\n").unwrap();
    fs::write(d.join("types/note.yaml"), "entity: Note\ndescription: A post on the owner's profile.\nproperties:\n  note_id: { type: string, key: true }\nsource: { connection: social_owner, table: profile, key: note_id }\n").unwrap();
    assert!(codes(&d).is_empty(), "{:?}", codes(&d));
    let mut a = Agent::start(&d);
    assert_eq!(json_of(&a.tool("where_is", json!({ "type": "Post" })))["signed_in_as"], "Acme Shop");
    assert_eq!(json_of(&a.tool("where_is", json!({ "type": "Note" })))["signed_in_as"], "Sam Rivera");
}

#[test]
fn a_page_or_a_note_an_agent_adds_always_waits_for_a_person() {
    let d = shop("ops");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    for op in [
        json!({ "op": "add_site_page", "connection": "social", "page": "insights", "pattern": "/acme/insights", "reason": "Seen while posting." }),
        json!({ "op": "add_site_note", "connection": "social", "note": "Drafts autosave every 30 seconds.", "reason": "Seen while posting." }),
    ] {
        let j = json_of(&a.tool("propose_patch", op.clone()));
        assert_eq!(j["written"], false, "{} {}", op, j);
        assert!(j["queued"].as_str().is_some(), "{} {}", op, j);
    }
    // a note with an address, a page with a regular expression, a binding to no page: refused before anything is queued
    for op in [
        json!({ "op": "add_site_note", "connection": "social", "note": "Log in at https://social.example/login first." }),
        json!({ "op": "add_site_page", "connection": "social", "page": "any", "pattern": "/acme/(posts|inbox)" }),
        json!({ "op": "set_source", "type": "Reply", "connection": "social", "table": "replies" }),
        json!({ "op": "add_source", "connection": "mail", "kind": "website", "url": "https://mail.example", "account": "sam@mail.example" }),
        json!({ "op": "add_source", "connection": "mail", "kind": "website", "url": "https://mail.example", "account": "Sam", "notes": ["password=hunter2 for the shared login"] }),
    ] {
        let (text, error) = a.call("propose_patch", op.clone());
        assert!(error, "{} was not refused: {}", op, text);
        assert!(!text.contains("hunter2"), "{}", text);
    }
    let (text, _) = a.call("propose_patch", json!({ "op": "set_source", "type": "Reply", "connection": "social", "table": "replies" }));
    assert!(text.contains("posts, inbox, publishing"), "{}", text);
    // add_source takes the pages and notes
    let j = json_of(&a.tool("propose_patch", json!({ "op": "add_source", "connection": "mail", "kind": "website", "description": "Webmail.", "url": "https://mail.example", "account": "Sam Rivera", "pages": { "inbox": "/inbox/**" }, "notes": ["Folders are on the left."], "reason": "Seen while answering mail." })));
    assert!(j["queued"].as_str().is_some() || j["written"] == true, "{}", j);
}

#[cfg(feature = "rdf")]
#[test]
fn an_export_and_import_keeps_the_four_settings() {
    let d = shop("export");
    let work = scratch("export-work");
    let ttl = work.join("space.ttl");
    let out = bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(&d).arg("--out").arg(&ttl).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let imp = work.join("imp");
    let out = bin().arg("import").arg("--from-rdf").arg(&ttl).arg("--into").arg(&imp).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut a = Agent::start(&imp);
    let j = json_of(&a.tool("where_is", json!({ "type": "Post" })));
    assert_eq!((j["matches"].as_str(), j["signed_in_as"].as_str()), (Some("https://social.example/acme/posts/*"), Some("Acme Shop")), "{}", j);
    assert_eq!(j["notes"].as_array().map(|n| n.len()), Some(2), "{}", j);
}
