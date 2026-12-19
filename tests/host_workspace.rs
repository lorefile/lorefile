//! `lorefile::Host` (#117) with a workspace kept in a bucket (slice B, specs/2026-12-18-workspace-in-a-bucket.md): one
//! host name for the workspace, a folder of spaces, `/s/<id>/` picking the space, and one pass from the app for all of
//! them. The bucket is the stand-in of tests/support/bucket.rs, which this process is pointed at through the
//! environment, so this is a file of its own.
#![cfg(all(feature = "serve", feature = "bucket"))]

use lorefile::{Ask, Host, ServeOptions};
use serde_json::json;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/bucket.rs"]
mod stand_in;

const LOGIN: &str = "host-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "host-test-agent-token-0123456789abcdefghijklmn";
const ADDRESS: Option<&str> = Some("gs://restaurant/acme");

fn text(host: &Host, dir: &Path, ask: Ask) -> (u16, String) {
    let reply = host.answer("acme", dir, ADDRESS, ask).unwrap();
    let status = reply.status;
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    (status, text)
}

fn sign_in(host: &Host, dir: &Path) -> String {
    let reply = host.answer("acme", dir, ADDRESS, Ask::new("GET", &format!("/?token={}", LOGIN))).unwrap();
    assert_eq!(reply.status, 303);
    reply.headers.iter().find(|(k, _)| k == "Set-Cookie").unwrap().1.split(';').next().unwrap().to_string()
}

fn post(host: &Host, dir: &Path, cookie: &str, path: &str, body: serde_json::Value) -> (u16, String) {
    let body = body.to_string();
    let ask = Ask::new("POST", path).header("Cookie", cookie).header("X-Lorefile", "page").header("X-Lorefile-Me", "Dana").header("Content-Type", "application/json").body(Some(body.len() as u64), std::io::Cursor::new(body.into_bytes()));
    text(host, dir, ask)
}

fn describe(host: &Host, dir: &Path, cookie: &str, space: &str, name: &str) -> String {
    text(host, dir, Ask::new("GET", &format!("/s/{}/api/describe?name={}", space, name)).header("Cookie", cookie).header("X-Lorefile-Me", "Dana")).1
}

#[test]
fn a_host_answers_a_workspace_kept_in_a_bucket_with_one_pass_for_all_its_spaces() {
    let b = stand_in::StandIn::start();
    std::env::set_var("STORAGE_EMULATOR_HOST", &b.url);
    b.passes(&["host-pass"]);
    let at = std::env::temp_dir().join(format!("lorefile-host-workspace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    fs::create_dir_all(at.join("a/acme")).unwrap();
    fs::write(at.join("a/acme/ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
    fs::write(at.join("a/acme/types.yaml"), "entities:\n  - entity: Invoice\n    description: What a client pays.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let lend = |asked: Arc<AtomicUsize>| {
        ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).bucket_pass(move || {
            asked.fetch_add(1, Ordering::SeqCst);
            Ok(("host-pass".to_string(), std::time::SystemTime::now() + Duration::from_secs(3600)))
        })
    };
    let one = Host::new(&lend(asked.clone()));
    let cookie = sign_in(&one, &at.join("a"));
    // New space, through the host: a folder of its own in the workspace's, and in the bucket
    let (st, said) = post(&one, &at.join("a"), &cookie, "/s/acme/api/spaces", json!({ "name": "globex" }));
    assert_eq!(st, 200, "{}", said);
    let (st, said) = post(&one, &at.join("a"), &cookie, "/s/globex/api/edit", json!({ "file": "types.yaml", "content": "entities:\n  - entity: Campaign\n    description: What Globex runs.\n    properties:\n      id: { type: string, key: true }\n" }));
    assert_eq!(st, 200, "{}", said);
    // (a person's edit is on their own branch until they publish it)
    let (st, said) = post(&one, &at.join("a"), &cookie, "/s/globex/api/draft/publish", json!({}));
    assert_eq!(st, 200, "{}", said);
    assert!(at.join("a/globex/types.yaml").exists());
    assert!(b.files().keys().any(|n| n.starts_with("acme/spaces/") && n.ends_with("/current.json")));
    assert_eq!(asked.load(Ordering::SeqCst), 1, "one pass for the workspace and both its spaces");
    // another host (another process of the app) on an empty folder: both spaces, each by its address
    let two = Host::new(&lend(Arc::new(AtomicUsize::new(0))));
    let cookie_two = sign_in(&two, &at.join("b"));
    assert_eq!(cookie_two, cookie, "one cookie for the workspace, on every process");
    assert!(describe(&two, &at.join("b"), &cookie, "globex", "Campaign").contains("What Globex runs."));
    assert!(describe(&two, &at.join("b"), &cookie, "acme", "Invoice").contains("What a client pays."));
    // a space of the workspace is nowhere in the other's answers
    assert!(!describe(&two, &at.join("b"), &cookie, "acme", "Campaign").contains("What Globex runs."));
    drop((one, two));
    let _ = fs::remove_dir_all(&at);
}
