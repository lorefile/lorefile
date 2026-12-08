//! Events for a host (#74): what `Space::on_event`, `McpOptions::on_event`,
//! `ServeOptions::on_event` and `lorefile serve --events-log` tell, and when. Each event comes once
//! its write or answer is complete; a check's event carries what the caller was shown; the
//! activity log is written as before.

#[path = "support/library_common.rs"]
mod common;

use common::*;
use lorefile::{Change, Decider, Event, Inputs, McpOptions, McpSession, Note, Space};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

type Callback = Arc<dyn Fn(&Event) + Send + Sync>;

/// What a callback was told, each event with what was on disk then.
type Told = Arc<Mutex<Vec<(Event, String)>>>;

/// A callback that keeps each event with what `look` said about the files when it was told.
fn catcher(look: impl Fn(&Event) -> String + Send + Sync + 'static) -> (Callback, Told) {
    let got: Told = Arc::default();
    let g = got.clone();
    (Arc::new(move |e: &Event| g.lock().unwrap().push((e.clone(), look(e)))), got)
}

fn take(got: &Told) -> Vec<(Event, String)> {
    std::mem::take(&mut *got.lock().unwrap())
}

fn kinds(events: &[(Event, String)]) -> Vec<&'static str> {
    events.iter().map(|(e, _)| e.kind()).collect()
}

/// Acme Shop: an Order, nothing proposed.
fn shop(tag: &str) -> (Scratch, std::path::PathBuf) {
    let s = Scratch::new(tag);
    let dir = s.0.join("shop");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    (s, dir)
}

fn term(word: &str) -> Change {
    Change::ops([json!({ "op": "add_term", "term": word, "means": "Order", "description": "What Support calls an order." })])
}

fn activity_lines(dir: &Path) -> usize {
    fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap_or_default().lines().count()
}

fn git_here() -> bool {
    std::process::Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_space_tells_each_proposal_and_save_once_it_is_written() {
    let (_s, dir) = shop("events-space");
    let d = dir.clone();
    // what was on disk when each event was told: never before the write
    let (cb, got) = catcher(move |e| match e {
        Event::ProposalCreated { id, .. } => format!("queued={}", d.join(".lorefile/proposals").join(format!("{}.json", id)).is_file()),
        Event::ProposalAccepted { .. } | Event::SpaceChanged { outside: false, .. } => format!("written={}", fs::read_to_string(d.join("glossary.yaml")).unwrap_or_default().contains("purchase")),
        _ => String::new(),
    });
    let space = Space::load(&dir).unwrap().on_event(cb);
    assert!(format!("{:?}", space).contains("on_event: true"));

    let queued = space.propose(&term("purchase"), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["proposal_created"]);
    match &told[0] {
        (Event::ProposalCreated { space, id, actor, files, summary, at, .. }, look) => {
            assert_eq!(space, "shop");
            assert_eq!(id, &queued.id);
            assert_eq!((actor.name.as_str(), actor.via.as_str(), actor.label.as_str(), actor.known_by.as_str()), ("shop-assistant", "library", "agent via library (shop-assistant)", "said"));
            assert_eq!(files, &["glossary.yaml"]);
            assert!(!summary.is_empty() && at.ends_with('Z'), "{} {}", summary, at);
            assert_eq!(look, "queued=true");
        }
        other => panic!("{:?}", other),
    }
    assert_eq!(activity_lines(&dir), 1, "the activity log is written as before");

    // Accept: the save, then the proposal, both once the file has the change
    let w = space.proposals().unwrap().remove(0);
    space.accept(&w, &Decider::person("Sam")).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["space_changed", "proposal_accepted"], "{:?}", told);
    match &told[0] {
        (Event::SpaceChanged { files, by, outside, .. }, look) => {
            assert!(files.contains(&"glossary.yaml".to_string()), "{:?}", files);
            assert_eq!(by.as_ref().map(|a| (a.name.as_str(), a.via.as_str())), Some(("Sam", "library")));
            assert!(!outside);
            assert_eq!(look, "written=true");
        }
        other => panic!("{:?}", other),
    }
    match &told[1] {
        (Event::ProposalAccepted { id, by, commit, files, partial, .. }, look) => {
            assert_eq!((id.as_str(), by.label.as_str(), commit, partial), (queued.id.as_str(), "Sam via library", &None, &false));
            assert_eq!(files, &["glossary.yaml"]);
            assert_eq!(look, "written=true");
        }
        other => panic!("{:?}", other),
    }
    assert_eq!(activity_lines(&dir), 2);

    // what this space's own accept wrote is no outside change
    assert!(space.is_stale());
    let space = space.refresh().unwrap();
    assert!(take(&got).is_empty(), "refresh after its own accept tells nothing");

    // Set aside
    space.propose(&term("basket"), &Note::new("Support says basket").from_agent("shop-assistant")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    space.dismiss(&w, &Decider::person("Priya").reason("not a word we use")).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["proposal_created", "proposal_dismissed"]);
    assert!(matches!(&told[1].0, Event::ProposalDismissed { by, .. } if by.label == "Priya via library"), "{:?}", told[1]);

    // an edit outside Lorefile: told by the refresh that reads it, once
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout, paid or not.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    let space = space.refresh().unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["space_changed"]);
    assert!(matches!(&told[0].0, Event::SpaceChanged { outside: true, by: None, files, space, .. } if files.is_empty() && space == "shop"), "{:?}", told[0]);
    let _space = space.refresh().unwrap();
    assert!(take(&got).is_empty(), "nothing changed since");
    // include_private keeps the callback
    let p = Space::load(&dir).unwrap().on_event(Arc::new(|_: &Event| {})).include_private();
    assert!(format!("{:?}", p).contains("on_event: true"));
}

#[test]
fn a_check_tells_blocked_or_passed_with_no_more_than_the_caller_was_shown() {
    let (_s, dir) = Scratch::copy("events-private", "tests/fixtures/private", "consultant");
    let (cb, got) = catcher(|_| String::new());
    let space = Space::load(&dir).unwrap().on_event(cb);
    let inputs = Inputs::new().set("engagement", "E-1").set("payer", "P-1");
    space.check("log_hours", &inputs).unwrap();
    space.include_private().check("log_hours", &inputs).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["check_blocked", "check_blocked"]);
    let (held, shown) = (&told[0].0, &told[1].0);
    match held {
        Event::CheckBlocked { space, action, verdict, failed: rules, .. } => {
            assert_eq!((space.as_str(), action.as_str(), verdict.as_str()), ("consultant", "log_hours", "fail"));
            assert!(rules.contains(&"EN-009".to_string()), "a private guardrail is named by its id: {:?}", rules);
        }
        other => panic!("{:?}", other),
    }
    let line = serde_json::to_string(held).unwrap();
    assert!(leaks(&line).is_empty(), "{:?} in {}", leaks(&line), line);
    assert!(matches!((held, shown), (Event::CheckBlocked { failed: a, .. }, Event::CheckBlocked { failed: b, .. }) if a == b), "private never changes what a check answers");
    // a refused check (an action this caller can't see) tells nothing
    assert!(space.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).is_err());
    assert!(take(&got).is_empty());

    // a pass, with the caller it was asked for
    let (cb, got) = catcher(|_| String::new());
    let shop = Space::load(root().join("examples/ecommerce")).unwrap().on_event(cb);
    let card = serde_json::json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active" });
    let ok = Inputs::new().set("order", "ORD-1007").set("rma", "RET-501").set("payment_method", card).set("customer", "CUS-0107").caller("support-agent");
    let check = shop.check("refund_order", &ok).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["check_passed"]);
    match &told[0].0 {
        Event::CheckPassed { space, action, caller, verdict, requires_approval_from, .. } => {
            assert_eq!((space.as_str(), action.as_str(), verdict.as_str()), ("ecommerce", "refund_order", "pass"));
            assert_eq!(requires_approval_from, &check.requires_approval_from);
            assert_eq!(caller.as_deref(), check.caller.as_ref().map(|c| c.name.as_str()));
        }
        other => panic!("{:?}", other),
    }
    // a space with no callback tells nothing and answers alike
    assert_eq!(Space::load(root().join("examples/ecommerce")).unwrap().check("refund_order", &ok).unwrap().verdict, check.verdict);
}

#[test]
fn events_leave_private_definitions_out_unless_the_host_asks_for_them() {
    // 0.4.5 review, security 2: the receiver is not the caller who may see private definitions
    let (_s, dir) = Scratch::copy("events-private-words", "tests/fixtures/private", "consultant");
    let words = ["Patron", "patron", "bill_quietly", "hourly_secret", "quiet hours", "private/glossary"];
    let found = |told: &[(Event, String)]| -> Vec<String> {
        let lines: String = told.iter().map(|(e, _)| serde_json::to_string(e).unwrap()).collect::<Vec<_>>().join("\n");
        words.iter().filter(|w| lines.contains(**w)).map(|w| w.to_string()).collect()
    };
    let run = |space: &Space, n: u32| {
        // the owner's app asks with include_private: a private action's check, a private entity's
        // description, a private field's description, and a word into private/glossary.yaml
        let owner = space.include_private();
        owner.check("bill_quietly", &Inputs::new().set("engagement", "E-1")).unwrap();
        for op in [
            json!({ "op": "set_type_description", "type": "Patron", "text": format!("Who pays, quietly ({}).", n) }),
            json!({ "op": "set_property_description", "type": "Engagement", "property": "hourly_secret", "text": format!("The rate, never quoted ({}).", n) }),
            json!({ "op": "add_term", "term": format!("quiet hours {}", n), "means": "Engagement", "description": "Hours never invoiced.", "file": "private/glossary.yaml" }),
        ] {
            let _ = owner.propose(&Change::ops([op]), &Note::new("clearer").from_agent("desk"));
        }
    };
    let (cb, got) = catcher(|_| String::new());
    run(&Space::load(&dir).unwrap().on_event(cb), 1);
    let told = take(&got);
    assert!(told.len() >= 3 && matches!(told[0].0.kind(), "check_blocked" | "check_passed"), "{:?}", told);
    assert!(found(&told).is_empty(), "{:?} in {:?}", found(&told), told);
    assert!(matches!(&told[0].0, Event::CheckBlocked { action, .. } | Event::CheckPassed { action, .. } if action == "(private)"));
    assert!(told.iter().any(|(e, _)| matches!(e, Event::ProposalCreated { summary, files, .. } if summary == "a change to a private definition" && files.iter().all(|f| f == "(private)"))), "{:?}", told);
    // asked for: the names as written
    let (cb, got) = catcher(|_| String::new());
    run(&Space::load(&dir).unwrap().on_event(cb).events_private(true), 2);
    let told = take(&got);
    let shown = found(&told);
    assert!(shown.contains(&"bill_quietly".to_string()) && shown.contains(&"Patron".to_string()), "{:?} in {:?}", shown, told);
}

#[test]
fn an_accept_with_history_tells_its_commit() {
    if !git_here() {
        return;
    }
    let (_s, dir) = shop("events-history");
    git(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    let (cb, got) = catcher(|_| String::new());
    let space = Space::load(&dir).unwrap().on_event(cb);
    space.propose(&term("purchase"), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Sam")).unwrap();
    let told = take(&got);
    let commit = told.iter().find_map(|(e, _)| match e {
        Event::ProposalAccepted { commit, .. } => Some(commit.clone()),
        _ => None,
    });
    assert_eq!(commit, Some(accepted.commit.clone()), "{:?}", told);
    assert!(accepted.commit.is_some());
}

fn session_call(s: &mut McpSession, name: &str, args: Json) -> Json {
    let reply = s.handle(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string()).unwrap();
    serde_json::from_str(&reply).unwrap()
}

#[test]
fn an_mcp_session_tells_its_clients_proposals_checks_and_outside_edits() {
    let (_s, dir) = shop("events-session");
    let (cb, got) = catcher(|_| String::new());
    let mut s = McpSession::open(&dir, &McpOptions::new().on_event(cb)).unwrap();
    s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Desk Helper" } } }).to_string());
    assert!(take(&got).is_empty(), "initialize tells nothing");
    session_call(&mut s, "propose_patch", json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." }));
    session_call(&mut s, "validate", json!({ "action": "nothing_here" }));
    let told = take(&got);
    assert_eq!(kinds(&told), ["proposal_created"], "an unknown action is no check: {:?}", told);
    assert!(matches!(&told[0].0, Event::ProposalCreated { actor, space, .. } if actor.name == "Desk Helper" && space == "shop"), "{:?}", told[0]);
    // the files changed outside the session: told once, by the call that read them
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout, paid or not.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
    session_call(&mut s, "summary", json!({}));
    session_call(&mut s, "summary", json!({}));
    let told = take(&got);
    assert_eq!(kinds(&told), ["space_changed"]);
    assert!(matches!(&told[0].0, Event::SpaceChanged { outside: true, .. }));

    // run(): each message's events are told once its reply is written
    let (_s2, dir2) = shop("events-run");
    let out: Arc<Mutex<Vec<u8>>> = Arc::default();
    let o = out.clone();
    let (cb, got) = catcher(move |_| o.lock().unwrap().iter().filter(|b| **b == b'\n').count().to_string());
    let mut s = McpSession::open(&dir2, &McpOptions::new().on_event(cb)).unwrap();
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." } } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "summary", "arguments": {} } }),
    ]
    .iter()
    .map(|m| m.to_string())
    .collect::<Vec<_>>()
    .join("\n");
    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    s.run(std::io::Cursor::new(input), Shared(out.clone())).unwrap();
    let told = take(&got);
    assert_eq!(kinds(&told), ["proposal_created"]);
    assert_eq!(told[0].1, "2", "told after its own reply, before the next message's");
}

// ---------------- the server (the `serve` feature) ----------------

#[cfg(feature = "serve")]
mod server {
    use super::*;
    use lorefile::{HostCaller, ServeOptions, Server, TokenLevel, TokenSpec, Tokens, Verified};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::{Duration, Instant};

    const LOGIN: &str = "events-login-token-0123456789abcdefghijklmnop";
    const AGENT: &str = "events-agent-token-0123456789abcdefghijklmnop";

    pub struct Resp {
        pub status: u16,
        pub head: String,
        pub body: String,
    }

    pub fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
        for (k, v) in headers {
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = s.read_to_end(&mut bytes);
        let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
        let head = String::from_utf8_lossy(&bytes[..at]).to_string();
        let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        Resp { status, head: head.clone(), body: String::from_utf8_lossy(&bytes[at..]).into_owned() }
    }

    fn header(r: &Resp, name: &str) -> Option<String> {
        r.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }

    pub fn mcp(addr: SocketAddr, bearer: &str, session: Option<&str>, msg: &Json) -> Resp {
        let auth = format!("Bearer {}", bearer);
        let mut h: Vec<(&str, &str)> = vec![("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
        if let Some(sid) = session {
            h.push(("Mcp-Session-Id", sid));
        }
        http(addr, "POST", "/mcp", &h, &msg.to_string())
    }

    pub fn initialize(addr: SocketAddr, bearer: &str) -> String {
        let r = mcp(addr, bearer, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
        assert_eq!(r.status, 200, "{}", r.body);
        header(&r, "Mcp-Session-Id").unwrap()
    }

    pub fn call(addr: SocketAddr, bearer: &str, session: Option<&str>, name: &str, args: Json) -> Json {
        let r = mcp(addr, bearer, session, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }));
        assert_eq!(r.status, 200, "{}", r.body);
        serde_json::from_str(&r.body).unwrap()
    }

    /// The events told so far, once `n` came (they come on the request's thread, just after its answer).
    pub fn wait_for(got: &Told, n: usize) -> Vec<(Event, String)> {
        let until = Instant::now() + Duration::from_secs(10);
        while got.lock().unwrap().len() < n && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        // and a moment for one too many to show
        std::thread::sleep(Duration::from_millis(150));
        take(got)
    }

    fn cookie_from(server: &Server) -> String {
        let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
        let r = http(server.addr(), "GET", &path, &[], "");
        assert_eq!(r.status, 303, "{}", r.head);
        header(&r, "Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string()
    }

    #[test]
    fn a_server_tells_tokens_proposals_checks_saves_and_outside_edits() {
        let (_s, dir) = shop("events-server");
        let secret = Tokens::open(&dir).unwrap().add("nightly", &TokenSpec::propose()).unwrap();
        let (cb, got) = catcher(|_| String::new());
        let server = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(cb)).unwrap();
        let addr = server.addr();

        // a named token: told at its session's first request, not at the next one
        let sid = initialize(addr, &secret);
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["token_used"]);
        assert!(matches!(&told[0].0, Event::TokenUsed { token, via, level, .. } if token == "nightly" && via == "token" && level == "propose"), "{:?}", told[0]);
        assert_eq!(told[0].0.space(), None);
        call(addr, &secret, Some(&sid), "validate", json!({ "action": "nothing_here" }));
        call(addr, &secret, Some(&sid), "propose_patch", json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." }));
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["proposal_created"], "no second token_used in the same session: {:?}", told);
        let id = match &told[0].0 {
            Event::ProposalCreated { id, actor, space, files, .. } => {
                assert_eq!((actor.name.as_str(), actor.via.as_str(), actor.token.as_deref(), actor.known_by.as_str(), space.as_str()), ("nightly", "token", Some("nightly"), "said", "shop"));
                assert!(actor.label.starts_with("agent via MCP (token \"nightly\""), "{}", actor.label);
                assert_eq!(files, &["glossary.yaml"]);
                id.clone()
            }
            other => panic!("{:?}", other),
        };
        // a new session is told again; the owner's agent token never is
        initialize(addr, &secret);
        initialize(addr, AGENT);
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["token_used"], "{:?}", told);

        // a person's Accept on the page: the save, then the proposal
        let cookie = cookie_from(&server);
        let r = http(addr, "POST", "/api/proposals/accept", &[("Cookie", &cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &json!({ "id": id, "by": "Sam" }).to_string());
        assert_eq!(r.status, 200, "{}", r.body);
        let told = wait_for(&got, 2);
        assert_eq!(kinds(&told), ["space_changed", "proposal_accepted"], "{:?}", told);
        assert!(matches!(&told[0].0, Event::SpaceChanged { by: Some(by), outside: false, files, summary: Some(_), .. } if by.label == "Sam via page" && by.via == "page" && files.contains(&"glossary.yaml".to_string())), "{:?}", told[0]);
        assert!(matches!(&told[1].0, Event::ProposalAccepted { by, partial: false, .. } if by.label == "Sam via page"), "{:?}", told[1]);

        // an edit outside: told by the request that read it, once
        fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One checkout, paid or not.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n").unwrap();
        call(addr, AGENT, None, "summary", json!({}));
        call(addr, AGENT, None, "summary", json!({}));
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["space_changed"], "{:?}", told);
        assert!(matches!(&told[0].0, Event::SpaceChanged { outside: true, by: None, space, .. } if space == "shop"));
        // a check by the owner's agent: one event, and the activity log has no line for it
        let lines = activity_lines(&dir);
        call(addr, AGENT, None, "validate", json!({ "action": "nothing_here" }));
        assert!(wait_for(&got, 1).is_empty(), "an unknown action is no check");
        assert_eq!(activity_lines(&dir), lines);
        server.stop().unwrap();
    }

    #[test]
    fn not_now_look_again_and_take_it_back_are_three_kinds_and_a_check_names_who_asked() {
        // 0.4.5 review, ontology S3 and S4
        let (_s, dir) = shop("events-kinds");
        fs::create_dir_all(dir.join("actions")).unwrap();
        fs::write(dir.join("actions/cancel_order.yaml"), "action: cancel_order\ndescription: Cancel an order before it ships.\ninputs:\n  order: { type: Order }\n").unwrap();
        let secret = Tokens::open(&dir).unwrap().add("reader", &TokenSpec::read()).unwrap();
        // what a propose token suggests waits, even on a server with edits on
        let proposer = Tokens::open(&dir).unwrap().add("nightly", &TokenSpec::propose()).unwrap();
        let (cb, got) = catcher(|_| String::new());
        let server = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(cb)).unwrap();
        let addr = server.addr();
        let id = |r: Json| -> String { serde_json::from_str::<Json>(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()["queued"].as_str().unwrap_or_else(|| panic!("{}", r)).to_string() };
        let p = id(call(addr, &proposer, None, "propose_patch", json!({ "op": "add_term", "term": "trolley", "means": "Order", "description": "What the warehouse calls an order.", "reason": "Seen on the floor" })));
        let cookie = cookie_from(&server);
        let page = |path: &str, body: Json| {
            let r = http(addr, "POST", path, &[("Cookie", &cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &body.to_string());
            assert_eq!(r.status, 200, "{} {}", path, r.body);
        };
        wait_for(&got, 2);
        page("/api/proposals/dismiss", json!({ "id": p, "by": "Kim", "why": "later" }));
        page("/api/proposals/reopen", json!({ "id": p, "by": "Kim" }));
        page("/api/proposals/accept", json!({ "id": p, "by": "Sam" }));
        page("/api/proposals/take_back", json!({ "id": p, "by": "Sam" }));
        let told = wait_for(&got, 6);
        assert_eq!(kinds(&told), ["proposal_dismissed", "proposal_reopened", "space_changed", "proposal_accepted", "space_changed", "proposal_taken_back"], "{:?}", told);
        assert!(matches!(&told[5].0, Event::ProposalTakenBack { by, files, .. } if by.name == "Sam" && files.contains(&"glossary.yaml".to_string())), "{:?}", told[5]);
        // a check names who asked: a named token, and a person on the page, are told apart
        let sid = initialize(addr, &secret);
        call(addr, &secret, Some(&sid), "validate", json!({ "action": "nothing_here" }));
        wait_for(&got, 1);
        let ask = json!({ "action": "cancel_order", "inputs": { "order": "O-1" } });
        let _ = http(addr, "POST", "/api/check", &[("Cookie", &cookie), ("Content-Type", "application/json")], &ask.to_string());
        let _ = call(addr, &secret, Some(&sid), "validate", ask.clone());
        let told = wait_for(&got, 2);
        let askers: Vec<(String, Option<String>)> = told.iter().filter_map(|(e, _)| match e {
            Event::CheckBlocked { actor, .. } | Event::CheckPassed { actor, .. } => Some((actor.via.clone(), actor.token.clone())),
            _ => None,
        }).collect();
        assert_eq!(askers, [("page".to_string(), None), ("token".to_string(), Some("reader".to_string()))], "{:?}", told);
        server.stop().unwrap();
    }

    #[test]
    fn a_caller_the_hosts_sign_in_verified_is_told_as_its_sign_in() {
        // lane I's host caller (#73) beside events (#74): `token_used` names the sign-in, as the
        // label `host "acme-sign-in"` does, and its proposal's actor is the verified name
        let (_s, dir) = shop("events-host");
        let (cb, got) = catcher(|_| String::new());
        let opts = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).on_event(cb).identify(|req| Some(HostCaller::new(Verified::new(req.header("X-Acme-User")?, "acme-sign-in").ok()?, TokenLevel::Propose)));
        let server = Server::start(&dir, &opts).unwrap();
        let addr = server.addr();
        let send = |msg: Json| {
            let r = http(addr, "POST", "/mcp", &[("X-Acme-User", "support-agent"), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
            assert_eq!(r.status, 200, "{}", r.body);
            r
        };
        send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }));
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["token_used"], "{:?}", told);
        assert!(matches!(&told[0].0, Event::TokenUsed { token, via, level, .. } if token == "acme-sign-in" && via == "host" && level == "propose"), "{:?}", told[0]);
        send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." } } }));
        let told = wait_for(&got, 1);
        assert_eq!(kinds(&told), ["proposal_created"], "no second token_used within 300 seconds: {:?}", told);
        match &told[0].0 {
            Event::ProposalCreated { actor, .. } => {
                assert_eq!((actor.name.as_str(), actor.via.as_str(), actor.token.as_deref(), actor.known_by.as_str()), ("support-agent", "host", Some("acme-sign-in"), "connection"), "{:?}", actor);
                assert_eq!(actor.label, "agent via MCP (host \"acme-sign-in\")");
            }
            other => panic!("{:?}", other),
        }
        server.stop().unwrap();
    }

    #[test]
    fn a_servers_callback_runs_after_the_answer_is_sent_and_its_panic_ends_nothing_else() {
        let (_s, dir) = shop("events-after");
        let slow: Callback = Arc::new(|e: &Event| {
            if e.kind() == "proposal_created" {
                std::thread::sleep(Duration::from_secs(3));
                panic!("the host's callback fails");
            }
        });
        let server = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).on_event(slow)).unwrap();
        let addr = server.addr();
        let t = Instant::now();
        call(addr, AGENT, None, "propose_patch", json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." }));
        assert!(t.elapsed() < Duration::from_secs(3), "the answer came before the callback finished: {:?}", t.elapsed());
        // the server answers on
        let r = call(addr, AGENT, None, "summary", json!({}));
        assert!(r["result"]["content"][0]["text"].as_str().is_some_and(|t| t.contains("Order")), "{}", r);
        server.stop().unwrap();
    }
}

// ---------------- the program: `lorefile serve --events-log` ----------------

#[cfg(feature = "cli")]
mod program {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const AGENT: &str = "events-program-agent-token-0123456789abcdefgh";
    const LOGIN: &str = "events-program-login-token-0123456789abcdefgh";

    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn serve(dir: &Path, port: u16, extra: &[&str]) -> Child {
        let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--token", LOGIN])
            .args(extra)
            .env("LOREFILE_AGENT_TOKEN", AGENT)
            .env_remove("LOREFILE_TOKEN")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while Instant::now() < until && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            std::thread::sleep(Duration::from_millis(100));
        }
        Child(child)
    }

    fn lines_of(path: &Path, n: usize) -> Vec<Json> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let text = fs::read_to_string(path).unwrap_or_default();
            let lines: Vec<Json> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{}: {}", e, l))).collect();
            if lines.len() >= n || Instant::now() > until {
                return lines;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn serve_appends_one_json_line_per_event_to_the_events_log() {
        let (s, dir) = shop("events-log");
        let log = s.0.join("events.jsonl");
        let _server = serve(&dir, 7991, &["--events-log", log.to_str().unwrap()]);
        let addr: std::net::SocketAddr = "127.0.0.1:7991".parse().unwrap();
        super::server_less::call(addr, AGENT, "propose_patch", json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." }));
        let lines = lines_of(&log, 1);
        assert_eq!(lines.len(), 1, "{:?}", lines);
        let first = &lines[0];
        assert_eq!(first["kind"], "proposal_created");
        assert_eq!(first["space"], "shop");
        assert_eq!(first["files"], json!(["glossary.yaml"]));
        // kind first, at last: the line a host greps
        let raw = fs::read_to_string(&log).unwrap();
        assert!(raw.starts_with("{\"kind\":\"proposal_created\",\"space\":\"shop\",\"id\":"), "{}", raw);
        assert!(raw.trim_end().ends_with("Z\"}"), "{}", raw);
        assert!(!raw.contains(AGENT) && !raw.contains(LOGIN), "no token in an event");
    }

    #[test]
    fn serve_refuses_an_events_log_among_the_spaces_files() {
        let (_s, dir) = shop("events-log-inside");
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--dir", dir.to_str().unwrap(), "--port", "7992", "--no-examples", "--token", LOGIN, "--events-log"]).arg(dir.join("events.jsonl")).env("LOREFILE_AGENT_TOKEN", AGENT).output().unwrap();
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("inside the served folder") && err.contains(".lorefile/"), "{}", err);
        assert!(!dir.join("events.jsonl").exists());
    }

    #[test]
    fn serve_refuses_an_events_log_it_cant_open_one_of_its_own_files_and_a_link() {
        // 0.4.5 review, engineer 1 and security 6
        let (s, dir) = shop("events-log-refused");
        let refused = |log: &Path| {
            let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--dir", dir.to_str().unwrap(), "--port", "7997", "--no-examples", "--token", LOGIN, "--events-log"]).arg(log).env("LOREFILE_AGENT_TOKEN", AGENT).output().unwrap();
            assert!(!out.status.success(), "{} started", log.display());
            String::from_utf8_lossy(&out.stderr).to_string()
        };
        assert!(refused(&s.0.join("no/such/folder/events.jsonl")).contains("--events-log"));
        fs::create_dir_all(dir.join(".lorefile")).unwrap();
        fs::write(dir.join(".lorefile/tokens.json"), "{}").unwrap();
        assert!(refused(&dir.join(".lorefile/tokens.json")).contains("Lorefile's own files"));
        assert_eq!(fs::read_to_string(dir.join(".lorefile/tokens.json")).unwrap(), "{}");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(s.0.join("marker.txt"), dir.join(".lorefile/events.jsonl")).unwrap();
            assert!(refused(&dir.join(".lorefile/events.jsonl")).contains("is a link"));
            assert!(!s.0.join("marker.txt").exists());
        }
    }

    #[test]
    fn the_events_log_holds_no_private_word_unless_events_private_is_given() {
        // 0.4.5 review, security 2: what `--events-log` writes, an owner may ship
        let (s, dir) = Scratch::copy("events-log-private", "tests/fixtures/private", "consultant");
        let log = s.0.join("events.jsonl");
        let ask = |port: u16, n: u32| {
            let addr: std::net::SocketAddr = format!("127.0.0.1:{}", port).parse().unwrap();
            super::server_less::call(addr, AGENT, "validate", json!({ "action": "bill_quietly", "inputs": { "engagement": "E-1" }, "include_private": true }));
            super::server_less::call(addr, AGENT, "propose_patch", json!({ "op": "set_type_description", "type": "Patron", "text": format!("Who pays, quietly ({}).", n), "include_private": true }));
        };
        {
            let _server = serve(&dir, 7998, &["--events-log", log.to_str().unwrap()]);
            ask(7998, 1);
            let lines = lines_of(&log, 2);
            assert_eq!(lines.len(), 2, "{:?}", lines);
            let raw = fs::read_to_string(&log).unwrap();
            for w in ["Patron", "patron", "bill_quietly"] {
                assert!(!raw.contains(w), "{} in {}", w, raw);
            }
            assert!(raw.contains("\"action\":\"(private)\"") && raw.contains("a change to a private definition"), "{}", raw);
        }
        fs::remove_file(&log).unwrap();
        let _server = serve(&dir, 7999, &["--events-log", log.to_str().unwrap(), "--events-private"]);
        ask(7999, 2);
        let lines = lines_of(&log, 2);
        let raw = fs::read_to_string(&log).unwrap();
        assert!(lines.len() == 2 && raw.contains("bill_quietly") && raw.contains("Patron"), "{}", raw);
    }

    #[cfg(not(feature = "webhook"))]
    #[test]
    fn a_build_without_the_webhook_feature_refuses_events_webhook_and_calls_nothing() {
        let (_s, dir) = shop("events-no-webhook");
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["serve", "--dir", dir.to_str().unwrap(), "--port", "7993", "--no-examples", "--token", LOGIN, "--events-webhook", "https://hooks.example.invalid/secret-path"]).env("LOREFILE_AGENT_TOKEN", AGENT).output().unwrap();
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("`webhook` Cargo feature") && err.contains("calls nothing on the network"), "{}", err);
        assert!(!err.contains("secret-path"), "the URL is never repeated: {}", err);
    }
}

/// A raw `/mcp` call, for the program's tests (which may run without the `serve` feature's helpers).
#[cfg(feature = "cli")]
mod server_less {
    use serde_json::{json, Value as Json};
    use std::io::{Read, Write};

    pub fn call(addr: std::net::SocketAddr, bearer: &str, name: &str, args: Json) -> Json {
        let body = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        let req = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", addr.port(), bearer, body.len(), body);
        s.write_all(req.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = s.read_to_end(&mut bytes);
        let text = String::from_utf8_lossy(&bytes).to_string();
        let at = text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(0);
        assert!(text.starts_with("HTTP/1.1 200"), "{}", text);
        serde_json::from_str(&text[at..]).unwrap_or(Json::Null)
    }
}
