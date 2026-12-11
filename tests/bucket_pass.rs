//! `ServeOptions::bucket_pass` (#115): the app lends Lorefile a short-lived pass for its bucket, and there is no key
//! anywhere. The bucket is the stand-in of tests/support/bucket.rs, which this process is pointed at and which lets
//! in only the passes the test says, so it is a file of its own.
#![cfg(feature = "bucket")]

#[path = "support/bucket.rs"]
mod support;

use lorefile::{Error, ServeOptions, Server};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

fn ask(s: &Server, method: &str, path: &str, more: &str, body: &str) -> String {
    let mut c = std::net::TcpStream::connect(s.addr()).unwrap();
    write!(c, "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}\r\n{}", method, path, s.addr(), body.len(), more, body).unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    out
}

/// What the app's keyless sign-in hands out next, and how often it was asked.
type Lent = Arc<Mutex<(Result<(String, SystemTime), String>, usize)>>;

fn lasting(token: &str, d: Duration) -> Result<(String, SystemTime), String> {
    Ok((token.to_string(), SystemTime::now() + d))
}

#[test]
fn an_app_lends_a_pass_and_no_key_is_anywhere() {
    let b = support::StandIn::start();
    let at = std::env::temp_dir().join(format!("lorefile-bucket-pass-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.join("a/hr")).unwrap();
    std::fs::write(at.join("a/hr/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    std::fs::write(at.join("a/hr/types.yaml"), "entities:\n  - entity: Shift\n    description: One person's hours on one day.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
    std::env::set_var("STORAGE_EMULATOR_HOST", &b.url);
    // a key file that is none, and is never read: with a pass, no key is
    std::fs::write(at.join("not-a-key.json"), "not a key").unwrap();
    std::env::set_var("GOOGLE_APPLICATION_CREDENTIALS", at.join("not-a-key.json"));

    // the first pass lasts an hour: asked for once, however slow this computer is
    b.passes(&["pass-one"]);
    let lent: Lent = Arc::new(Mutex::new((lasting("pass-one", Duration::from_secs(3600)), 0)));
    let given = lent.clone();
    let options = ServeOptions::new().allow_edit(true).bucket("gs://restaurant/hr").bucket_pass(move || {
        let mut l = given.lock().unwrap();
        l.1 += 1;
        l.0.clone()
    });
    let set = |next: Result<(String, SystemTime), String>| lent.lock().unwrap().0 = next;
    let asked = || lent.lock().unwrap().1;
    let a = Server::start(at.join("a/hr"), &options).unwrap();
    let cookie = ask(&a, "GET", a.login_url().split_once(&format!("{}", a.addr())).unwrap().1, "", "").lines().find_map(|l| l.strip_prefix("Set-Cookie: ").map(|c| c.split(';').next().unwrap().to_string())).unwrap();
    let me = |s: &Server| format!("Authorization: Bearer {}\r\nX-Lorefile-Me: Sam\r\n", s.login_url().split_once("token=").unwrap().1);
    let mut answers = Vec::new();
    let mut edit = |text: &str| {
        let said = ask(&a, "POST", "/api/patch", &format!("Cookie: {}\r\nX-Lorefile: page\r\nX-Lorefile-Me: Sam\r\n", cookie), &format!(r#"{{"op":"set_type_description","type":"Shift","text":"{}"}}"#, text));
        answers.push(said.clone());
        said
    };
    assert!(edit("A line on the rota.").starts_with("HTTP/1.1 200"));
    assert!(edit("A line on the rota, again.").starts_with("HTTP/1.1 200"));
    assert_eq!(asked(), 1, "one pass while it lasts");
    let storage = ask(&a, "GET", "/api/storage", &me(&a), "");
    assert!(storage.contains("with a pass the app lends") && storage.contains("not at Google"), "{}", storage);

    // Google takes it back early: another is asked for once, and the save goes in. This one ends in a
    // minute and ten seconds, so Lorefile keeps it for ten, plenty for one save
    b.passes(&["pass-two"]);
    set(lasting("pass-two", Duration::from_secs(70)));
    assert!(edit("A line on the rota, with a second pass.").starts_with("HTTP/1.1 200"));
    assert_eq!(asked(), 2);

    // it ends within the minute: the next one is asked for while Google still takes the old one, and no
    // save fails on the way
    set(lasting("pass-three", Duration::from_secs(3600)));
    std::thread::sleep(Duration::from_secs(11));
    b.passes(&["pass-two", "pass-three"]);
    let before = b.heard().len();
    assert!(edit("A line on the rota, with a third pass.").starts_with("HTTP/1.1 200"));
    let since = b.heard()[before..].to_vec();
    assert!(!since.is_empty() && since.iter().all(|(h, _)| h.to_ascii_lowercase().contains("authorization: bearer pass-three")), "the old pass was still sent");
    assert_eq!(asked(), 3);

    // the app has no pass: a save is refused with the app's sentence, and people can still read
    b.passes(&["pass-four"]);
    set(Err("the app's sign-in to Google is down".into()));
    let said = edit("Never saved.");
    assert!(!said.starts_with("HTTP/1.1 200") && said.contains("the app's sign-in to Google is down"), "{}", said);
    assert!(ask(&a, "GET", "/api/describe?name=Shift", &me(&a), "").contains("with a third pass"));
    // one that has ended when it is lent is said to be so
    set(Ok(("pass-old".into(), SystemTime::now() - Duration::from_secs(10))));
    let said = edit("Never saved either.");
    assert!(!said.starts_with("HTTP/1.1 200") && said.contains("had ended"), "{}", said);
    set(lasting("pass-four", Duration::from_secs(3600)));
    assert!(edit("A line on the rota, back again.").starts_with("HTTP/1.1 200"));
    let page = ask(&a, "GET", "/api/storage", &me(&a), "");
    a.stop().unwrap();

    // the app's computer is another one now, with no key either
    let c = Server::start(at.join("c/hr"), &options).unwrap();
    assert!(ask(&c, "GET", "/api/describe?name=Shift", &me(&c), "").contains("back again"));
    c.stop().unwrap();
    // and a new one whose pass fails says why, with nothing changed
    set(Err("no pass for this function".into()));
    match Server::start(at.join("d/hr"), &options) {
        Err(Error::Refused { message }) => assert!(message.contains("no pass for this function"), "{}", message),
        Err(e) => panic!("{}", e),
        Ok(_) => panic!("it started"),
    }

    // the passes went to the bucket in the head of each call, and nowhere else: no sign-in, no file, no answer
    let heard = b.heard();
    assert!(heard.iter().all(|(h, _)| !h.starts_with("POST /token ")), "Google's sign-in was asked");
    assert!(heard.iter().all(|(h, _)| h.to_ascii_lowercase().contains("authorization: bearer pass-")), "a call went without the pass");
    let passes = ["pass-one", "pass-two", "pass-three", "pass-four", "pass-old"];
    let clean = |what: &str, text: &str| assert!(passes.iter().all(|p| !text.contains(p)), "a pass is in {}", what);
    for (h, body) in &heard {
        let h = h.lines().filter(|l| !l.to_ascii_lowercase().starts_with("authorization:")).collect::<Vec<_>>().join("\n");
        clean("a call to the bucket", &format!("{}{}", h, String::from_utf8_lossy(body)));
    }
    for (name, bytes) in b.files() {
        clean(&name, &String::from_utf8_lossy(&bytes));
    }
    for e in walkdir_files(&at) {
        clean(&e.display().to_string(), &String::from_utf8_lossy(&std::fs::read(&e).unwrap()));
    }
    answers.iter().chain([&storage, &page]).for_each(|a| clean("an answer", a));
    clean("the options", &format!("{:?}", options));
    let _ = std::fs::remove_dir_all(&at);
}

fn walkdir_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walkdir_files(&p));
        } else {
            out.push(p);
        }
    }
    out
}
