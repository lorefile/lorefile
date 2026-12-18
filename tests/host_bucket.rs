//! `lorefile::Host` (#117) with spaces kept in a bucket (#110): the bucket is the stand-in of
//! tests/support/bucket.rs, which this process is pointed at through the environment, so these tests are a
//! file of their own, apart from tests that run beside them.
#![cfg(all(feature = "serve", feature = "bucket"))]

use lorefile::{Ask, Error, Host, ServeOptions, Server};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const LOGIN: &str = "host-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "host-test-agent-token-0123456789abcdefghijklmn";

fn options() -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT)
}

/// A space kept in a bucket (#110), through a host: closing it lets go of its folder, opening it again
/// reads the bucket, and two hosts (two processes, each with a folder of its own) on one bucket keep every
/// save. The bucket is the stand-in of tests/support/bucket.rs, which this process is pointed at.
#[path = "support/bucket.rs"]
mod stand_in;

#[test]
fn a_space_in_a_bucket_closes_opens_again_and_two_hosts_keep_every_save() {
    let b = stand_in::StandIn::start();
    std::env::set_var("STORAGE_EMULATOR_HOST", &b.url);
    let at = std::env::temp_dir().join(format!("lorefile-host-bucket-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    fs::create_dir_all(at.join("a/hr")).unwrap();
    fs::write(at.join("a/hr/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    fs::write(at.join("a/hr/types.yaml"), "entities:\n  - entity: Shift\n    description: One person's hours on one day.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
    let opts = options().allow_edit(true);
    let (one, two) = (Host::new(&opts), Host::new(&opts));
    let address = Some("gs://restaurant/hr");
    let sign_in = |host: &Host, dir: &Path| -> String {
        let reply = host.answer("hr", dir, address, Ask::new("GET", &format!("/?token={}", LOGIN))).unwrap();
        assert_eq!(reply.status, 303);
        reply.headers.iter().find(|(k, _)| k == "Set-Cookie").unwrap().1.split(';').next().unwrap().to_string()
    };
    let edit = |host: &Host, dir: &Path, cookie: &str, text: &str| {
        let body = json!({ "op": "set_type_description", "type": "Shift", "text": text }).to_string();
        let ask = Ask::new("POST", "/api/patch").header("Cookie", cookie).header("X-Lorefile", "page").header("X-Lorefile-Me", "Sam").header("Content-Type", "application/json").body(Some(body.len() as u64), std::io::Cursor::new(body.into_bytes()));
        host.answer("hr", dir, address, ask).unwrap().status
    };
    let describe = |host: &Host, dir: &Path, cookie: &str| {
        let reply = host.answer("hr", dir, address, Ask::new("GET", "/api/describe?name=Shift").header("Cookie", cookie).header("X-Lorefile-Me", "Sam")).unwrap();
        let mut text = String::new();
        reply.into_reader().read_to_string(&mut text).unwrap();
        text
    };
    let cookie = sign_in(&one, &at.join("a/hr"));
    assert!(cookie.starts_with("lorefile-"), "{}", cookie);
    assert_eq!(edit(&one, &at.join("a/hr"), &cookie, "A line on the rota."), 200);

    // closed: the folder is let go of, so a server can take it at once
    one.close("hr").unwrap();
    assert_eq!(one.open_spaces(), 0);
    let server = Server::start(at.join("a/hr"), &opts.clone().bucket("gs://restaurant/hr")).unwrap();
    server.stop().unwrap();

    // a host with an empty folder of its own fills it from the bucket; the cookie is the same, as a
    // server's on the same bucket is
    let cookie_two = sign_in(&two, &at.join("b/hr"));
    assert_eq!(cookie_two, cookie);
    let seen = describe(&two, &at.join("b/hr"), &cookie);
    assert!(seen.contains("A line on the rota."), "Sam's draft: {}", seen);

    // both at once, each on its own folder: every save is kept
    std::thread::scope(|s| {
        let a = s.spawn(|| (0..5).map(|i| edit(&one, &at.join("a/hr"), &cookie, &format!("one {}", i))).collect::<Vec<_>>());
        let b2 = s.spawn(|| (0..5).map(|i| edit(&two, &at.join("b/hr"), &cookie, &format!("two {}", i))).collect::<Vec<_>>());
        assert!(a.join().unwrap().iter().chain(b2.join().unwrap().iter()).all(|s| *s == 200));
    });
    let log = |host: &Host, dir: &Path| {
        let reply = host.answer("hr", dir, address, Ask::new("GET", "/api/activity").header("Cookie", &cookie).header("X-Lorefile-Me", "Sam")).unwrap();
        let mut text = String::new();
        reply.into_reader().read_to_string(&mut text).unwrap();
        text
    };
    // the first save and all ten, in the log each host reads from the bucket (a read looks at the bucket
    // every few seconds, as a server's does)
    let saves = |seen: &str| serde_json::from_str::<Json>(seen).unwrap()["activity"].as_array().unwrap().iter().filter(|e| e["text"].as_str().is_some_and(|t| t.starts_with("described Shift"))).count();
    for (who, host, dir) in [("one", &one, at.join("a/hr")), ("two", &two, at.join("b/hr"))] {
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let mut seen = log(host, &dir);
        while saves(&seen) < 11 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(250));
            seen = log(host, &dir);
        }
        assert_eq!(saves(&seen), 11, "host {}: {}", who, seen);
    }
    let last = describe(&one, &at.join("a/hr"), &cookie);
    assert!(last.contains("one 4") || last.contains("two 4"), "{}", last);

    // a host whose first fill of an empty folder is cut off halfway (out of open files, made so in a debug
    // build) says why, and leaves the folder empty, as a server's start does (#118); its next request opens it
    let three = Host::new(&opts);
    let cut = at.join("c/hr");
    std::env::set_var("LOREFILE_TEST_BUCKET_FAULT", "fill:5");
    let said = three.answer("hr", &cut, address, Ask::new("GET", "/healthz"));
    std::env::remove_var("LOREFILE_TEST_BUCKET_FAULT");
    match said {
        Err(Error::Refused { message }) => assert!(message.contains("Too many open files"), "{}", message),
        r => panic!("{:?}", r.map(|r| r.status)),
    }
    assert!(!cut.join("ontology.yaml").exists() && !cut.join("types.yaml").exists(), "the folder is empty again");
    assert_eq!(three.open_spaces(), 0);
    assert_eq!(three.answer("hr", &cut, address, Ask::new("GET", "/healthz")).unwrap().status, 200);
    // (an empty folder is a workspace's working copy: the space is in a folder of its own, named by the address)
    assert!(cut.join("hr/ontology.yaml").exists());

    // a close while a request is still answered holds the name until it is done (engineer review): a
    // request for the space meanwhile waits, then opens it anew, never a second copy on the same folder
    struct Slow(std::io::Cursor<Vec<u8>>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.position() == 0 {
                std::thread::sleep(Duration::from_secs(2));
            }
            self.0.read(buf)
        }
    }
    let closing = Host::new(&opts);
    let dir = at.join("d/hr");
    assert_eq!(closing.answer("hr", &dir, address, Ask::new("GET", "/healthz")).unwrap().status, 200);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let bearer = format!("Bearer {}", AGENT);
    std::thread::scope(|s| {
        let slow = s.spawn(|| {
            let ask = Ask::new("POST", "/mcp").header("Authorization", &bearer).header("Content-Type", "application/json").body(Some(list.len() as u64), Slow(std::io::Cursor::new(list.clone().into_bytes())));
            closing.answer("hr", &dir, address, ask).unwrap().status
        });
        std::thread::sleep(Duration::from_millis(300));
        let close = s.spawn(|| closing.close("hr"));
        std::thread::sleep(Duration::from_millis(300));
        let asked = std::time::Instant::now();
        assert_eq!(closing.answer("hr", &dir, address, Ask::new("GET", "/healthz")).unwrap().status, 200);
        assert!(asked.elapsed() < Duration::from_secs(8), "it waited for the close, not for another copy's folder lock: {:?}", asked.elapsed());
        assert_eq!(slow.join().unwrap(), 200);
        close.join().unwrap().unwrap();
    });
    assert_eq!(closing.open_spaces(), 1);
    drop(closing);

    // a short login token the app gives is refused before the bucket fills the folder (engineer review)
    let before = b.files().len();
    let fresh = at.join("e/hr");
    match Host::new(&ServeOptions::new().login_token("short-login").agent_token(AGENT)).answer("hr-e", &fresh, Some("gs://restaurant/e"), Ask::new("GET", "/healthz")) {
        Err(Error::Refused { message }) => assert!(message.contains("at least 16") && !message.contains("short-login"), "{}", message),
        r => panic!("{:?}", r.map(|r| r.status)),
    }
    assert!(!fresh.exists() || fs::read_dir(&fresh).unwrap().next().is_none(), "nothing was laid in the folder");
    assert_eq!(b.files().len(), before, "nothing was written to the bucket");

    // the app lends one pass (#115): the bucket lets in nothing else, and a host asks for it once for all
    // its spaces, not once each
    b.passes(&["host-pass"]);
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let lending = Host::new(&opts.clone().bucket_pass(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(("host-pass".to_string(), std::time::SystemTime::now() + Duration::from_secs(3600)))
    }));
    for i in 0..3 {
        let dir = at.join(format!("p{}/hr", i));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ontology.yaml"), format!("name: hr-{}\nformat: 5\n", i)).unwrap();
        let reply = lending.answer(&format!("hr-{}", i), &dir, Some(&format!("gs://restaurant/p{}", i)), Ask::new("GET", "/healthz")).unwrap();
        assert_eq!(reply.status, 200);
    }
    assert_eq!(lending.open_spaces(), 3);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "one pass for three spaces");
    let _ = fs::remove_dir_all(&at);
}
