//! `ServeOptions::bucket` (#110): the server inside an app, with no program, its space in a bucket. The bucket
//! is the stand-in of tests/support/bucket.rs, which this process is pointed at, so it is a file of its own.
#![cfg(feature = "bucket")]

#[path = "support/bucket.rs"]
mod support;

use lorefile::{Change, Decider, Error, McpOptions, McpSession, Note, ServeOptions, Server, Space, Team, TokenSpec, Tokens};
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
    // the app removes somebody, and makes a token, while a save waits for the bucket and can't go in: both hold
    let (team, tokens) = (Team::open(at.join("a/hr")).unwrap(), Tokens::open(at.join("a/hr")).unwrap());
    team.add("Priya").unwrap();
    team.add("Zoe").unwrap();
    let edit = |text: &str| ask(&a, "POST", "/api/patch", &format!("Cookie: {}\r\nX-Lorefile: page\r\nX-Lorefile-Me: Sam\r\n", cookie), &format!(r#"{{"op":"set_type_description","type":"Shift","text":"{}"}}"#, text));
    assert!(edit("A line on the rota, with Priya and Zoe in the bucket.").starts_with("HTTP/1.1 200"));
    b.rule(|c| if c.write { support::Act::Hang } else { support::Act::Do });
    std::thread::scope(|s| {
        let save = s.spawn(|| edit("Never saved."));
        while !b.reached(support::Act::Hang) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        team.remove("Priya").unwrap();
        tokens.add("till", &TokenSpec::read()).unwrap();
        assert!(save.join().unwrap().starts_with("HTTP/1.1 503"));
    });
    b.well();
    assert!(edit("A line on the rota.").starts_with("HTTP/1.1 200"));

    // an AI app suggests a word at the server. The app's own `Space` on the folder reads it, and changes
    // nothing: that could go away again with a save of the server's
    let suggest = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"op":"add_term","term":"rota","means":"Shift","reason":"They say it."}}}"#;
    let claude = tokens.add("claude", &TokenSpec::propose()).unwrap();
    assert!(ask(&a, "POST", "/mcp", &format!("Authorization: Bearer {}\r\n", claude), suggest).contains("queued"));
    let space = Space::load(at.join("a/hr")).unwrap();
    let waits = space.proposals().unwrap();
    assert_eq!(waits.len(), 1);
    let dana = Decider::person("Dana");
    let before = b.files().len();
    let word = Change::ops([serde_json::json!({ "op": "add_term", "term": "covers", "means": "Shift" })]);
    for (what, done) in [("accept", space.accept(&waits[0], &dana).map(drop)), ("dismiss", space.dismiss(&waits[0], &dana)), ("propose", space.propose(&word, &Note::new("x")).map(drop))] {
        match done {
            Err(Error::Refused { message }) => assert!(message.contains("is the working copy of a space kept in gs://restaurant/hr") && message.contains("POST /api/proposals/accept") && message.contains("/mcp"), "{}: {}", what, message),
            other => panic!("{}: {:?}", what, other),
        }
    }
    let mut session = McpSession::open(at.join("a/hr"), &McpOptions::new()).unwrap();
    assert!(session.handle(suggest).unwrap().contains("send this to that server's /mcp"));
    assert!(session.handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe","arguments":{"name":"Shift"}}}"#).unwrap().contains("One person's hours"));
    assert_eq!((space.refresh().unwrap().proposals().unwrap().len(), b.files().len()), (1, before));
    a.stop().unwrap();

    // the app's computer is another one now; the folder is made
    let c = Server::start(at.join("c/hr"), &options).unwrap();
    // (with a team, the agent token doesn't read the page)
    let me = |s: &Server| format!("Authorization: Bearer {}\r\nX-Lorefile-Me: Sam\r\n", s.login_url().split_once("token=").unwrap().1);
    assert!(ask(&c, "GET", "/api/describe?name=Shift", &me(&c), "").contains("A line on the rota."), "Sam's draft");
    assert!(ask(&c, "GET", "/api/storage", &me(&c), "").contains("gs://restaurant/hr"));
    let names = |dir: &str| (Team::open(at.join(dir)).unwrap().list().unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>(), Tokens::open(at.join(dir)).unwrap().list().unwrap().into_iter().map(|t| t.name).collect::<Vec<_>>());
    assert_eq!((names("a/hr"), names("c/hr")), ((vec!["Zoe".into()], vec!["till".into(), "claude".into()]), (vec!["Zoe".into()], vec!["till".into(), "claude".into()])));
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
