//! `ServeOptions::bucket` (#110): the server inside an app, with no program, its space in a bucket. The bucket
//! is the stand-in of tests/support/bucket.rs, which this process is pointed at, so it is a file of its own.
#![cfg(feature = "bucket")]

#[path = "support/bucket.rs"]
mod support;

use lorefile::{Error, ServeOptions, Server};
use std::io::{Read, Write};

fn ask(s: &Server, method: &str, path: &str, more: &str, body: &str) -> String {
    let mut c = std::net::TcpStream::connect(s.addr()).unwrap();
    write!(c, "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}\r\n{}", method, path, s.addr(), body.len(), more, body).unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn an_apps_server_keeps_its_space_in_a_bucket() {
    let b = support::StandIn::start();
    std::env::set_var("STORAGE_EMULATOR_HOST", &b.url);
    let at = std::env::temp_dir().join(format!("lorefile-bucket-library-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.join("a/hr")).unwrap();
    std::fs::write(at.join("a/hr/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    std::fs::write(at.join("a/hr/types.yaml"), "entities:\n  - entity: Shift\n    description: One person's hours on one day.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
    let options = ServeOptions::new().allow_edit(true).bucket("gs://restaurant/hr");
    let a = Server::start(at.join("a/hr"), &options).unwrap();
    let cookie = ask(&a, "GET", a.login_url().split_once(&format!("{}", a.addr())).unwrap().1, "", "").lines().find_map(|l| l.strip_prefix("Set-Cookie: ").map(|c| c.split(';').next().unwrap().to_string())).unwrap();
    let said = ask(&a, "POST", "/api/patch", &format!("Cookie: {}\r\nX-Lorefile: page\r\nX-Lorefile-Me: Sam\r\n", cookie), r#"{"op":"set_type_description","type":"Shift","text":"A line on the rota."}"#);
    assert!(said.starts_with("HTTP/1.1 200"), "{}", said);
    a.stop().unwrap();

    // the app's computer is another one now; the folder is made
    let c = Server::start(at.join("c/hr"), &options).unwrap();
    let me = |s: &Server| format!("Authorization: Bearer {}\r\nX-Lorefile-Me: Sam\r\n", s.agent_token());
    assert!(ask(&c, "GET", "/api/describe?name=Shift", &me(&c), "").contains("A line on the rota."), "Sam's draft");
    assert!(ask(&c, "GET", "/api/storage", &me(&c), "").contains("gs://restaurant/hr"));
    c.stop().unwrap();

    // a working copy is served with its bucket or not at all, and an address that is none is said
    let refused = |dir: &str, o: &ServeOptions| match Server::start(at.join(dir), o) {
        Err(Error::Refused { message }) => message,
        Err(e) => panic!("{}", e),
        Ok(_) => panic!("it started"),
    };
    assert!(refused("c/hr", &ServeOptions::new()).contains("is the working copy of a space kept in gs://restaurant/hr"));
    assert!(refused("c/hr", &ServeOptions::new().bucket("restaurant/hr")).contains("no Google Cloud Storage address"));
    let _ = std::fs::remove_dir_all(&at);
}
