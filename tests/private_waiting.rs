//! A proposal that waits and would add a private definition is private already: its text, its names
//! and what it would do are shown only to a caller who asks for private definitions and may, in the
//! library, over MCP, in an event and on the command line. The space here has nothing private yet,
//! which is when a filter made from today's private definitions sees nothing to hide.

use lorefile::{Decider, Error, Event, McpOptions, McpSession, Space};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Shop(PathBuf);
impl Shop {
    fn new(tag: &str) -> Shop {
        let d = std::env::temp_dir().join(format!("lorefile-private-waiting-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (f, t) in [
            ("ontology.yaml", "name: shop\nformat: 5\n"),
            ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n"),
        ] {
            std::fs::create_dir_all(d.join("shop").join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join("shop").join(f), t).unwrap();
        }
        Shop(d)
    }
    fn dir(&self) -> PathBuf {
        self.0.join("shop")
    }
}
impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn session(dir: &Path, private: bool, events: Option<Arc<Mutex<Vec<Event>>>>) -> McpSession {
    let mut o = McpOptions::new();
    if private {
        o = o.allow_private();
    }
    if let Some(seen) = events {
        o = o.on_event(Arc::new(move |e: &Event| seen.lock().unwrap().push(e.clone())));
    }
    let mut s = McpSession::open(dir, &o).unwrap();
    s.handle(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "till", "version": "1" } } }).to_string());
    s
}

fn call(s: &mut McpSession, tool: &str, args: Json) -> String {
    let said = s.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string()).unwrap();
    serde_json::from_str::<Json>(&said).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string()
}

/// Three that would add a private definition (an action and a word marked so in shared files, an
/// entity under `private/`), and one that adds a shared word.
const SECRET: [(&str, &str); 3] = [
    ("actions/quokka.yaml", "action: bill_quokka\ndescription: No line on the invoice.\nprivate: true\ninputs:\n  order: Order\n"),
    ("glossary.yaml", "terms:\n  - term: wombat money\n    means: Order\n    description: Paid in cash.\n    private: true\n"),
    ("private/types/numbat.yaml", "entity: Numbat\ndescription: Who really pays.\nproperties:\n  numbat_id: { type: string, key: true, description: The id. }\n"),
];
const NAMES: [&str; 7] = ["quokka", "wombat", "umbat", "invoice", "in cash", "really pays", "private/types"];

fn leaks(t: &str) -> Vec<&'static str> {
    NAMES.iter().filter(|n| t.contains(**n)).copied().collect()
}

fn queue(dir: &Path) -> Vec<String> {
    let mut s = session(dir, true, None);
    let mut ids = Vec::new();
    for (file, content) in SECRET.iter().chain([&("words/shared.yaml", "terms:\n  - term: basket\n    means: Order\n    description: An unpaid order.\n")]) {
        let said = call(&mut s, "propose_change", json!({ "file": file, "content": content, "reason": "r" }));
        ids.push(serde_json::from_str::<Json>(&said).unwrap()["queued"].as_str().unwrap_or_else(|| panic!("{}", said)).to_string());
    }
    ids
}

#[test]
fn the_library_holds_back_a_proposal_that_would_add_a_private_definition() {
    let shop = Shop::new("library");
    let ids = queue(&shop.dir());
    let space = Space::load(shop.dir()).unwrap();
    let listed = space.proposals().unwrap();
    assert_eq!(listed.len(), 4, "each is listed, so a person knows it waits");
    for w in &listed {
        let secret = ids[..3].contains(&w.id);
        let said = serde_json::to_string(w).unwrap();
        assert!(!secret || leaks(&said).is_empty(), "{}: {:?}", w.id, leaks(&said));
        assert_eq!(w.acceptable, !secret, "{:?}", w.blocked);
    }
    let w = listed.iter().find(|w| w.id == ids[0]).unwrap();
    for s in [space.clone(), space.include_private()] {
        match s.accept(w, &Decider::person("Sam")) {
            Err(Error::Refused { message }) => assert!(message.contains("private") && leaks(&message).is_empty(), "{}", message),
            other => panic!("a person accepted what they were not shown: {:?}", other),
        }
    }
    // asked for: shown, and accepted from that listing
    let all = space.include_private();
    let w = all.proposals().unwrap().into_iter().find(|w| w.id == ids[0]).unwrap();
    assert!(w.acceptable && w.files[0].after.contains("bill_quokka"), "{:?}", w);
    assert!(all.accept(&w, &Decider::person("Sam")).unwrap().written);
}

#[test]
fn mcp_says_nothing_of_a_waiting_private_definition_unless_asked() {
    let shop = Shop::new("mcp");
    let ids = queue(&shop.dir());
    // whoever may not, and whoever may and did not ask
    for may in [false, true] {
        let mut s = session(&shop.dir(), may, None);
        let d = call(&mut s, "describe", json!({ "name": "Order" }));
        assert!(leaks(&d).is_empty() && !ids[..3].iter().any(|i| d.contains(i.as_str())), "{:?}: {}", leaks(&d), d);
        assert!(d.contains(&ids[3]), "a shared word that waits is still said: {}", d);
        for tool in ["summary", "search", "list"] {
            let t = call(&mut s, tool, json!({ "query": "Order", "kind": "entity" }));
            assert!(leaks(&t).is_empty(), "{}: {}", tool, t);
        }
        // a guess is not told from a made-up name
        let hint = |s: &mut McpSession, entity: &str| call(s, "propose_patch", json!({ "op": "add_term", "term": "x", "means": entity, "description": "d", "reason": "r" })).replace(entity, "NAME");
        assert_eq!(hint(&mut s, "Numbat"), hint(&mut s, "Nobody"));
    }
    let mut s = session(&shop.dir(), true, None);
    let d = call(&mut s, "describe", json!({ "name": "Order", "include_private": true }));
    assert!(d.contains("bill_quokka") && d.contains(&ids[1]), "{}", d);
    let h = call(&mut s, "propose_patch", json!({ "op": "add_term", "term": "x", "means": "Numbat", "description": "d", "reason": "r", "include_private": true }));
    assert!(h.contains(&ids[2]), "{}", h);
}

/// One that is private only because of what it hangs on says nothing about itself: an action that takes
/// a private entity, a kind of one. It is held back by the private name it has to use.
#[test]
fn what_hangs_on_a_private_definition_is_private_while_it_waits() {
    let shop = Shop::new("hangs");
    std::fs::write(shop.dir().join("types/patron.yaml"), "entity: Patron\ndescription: Who pays.\nprivate: true\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n").unwrap();
    let mut s = session(&shop.dir(), true, None);
    let mut ids = Vec::new();
    for (file, content) in [
        ("actions/tip.yaml", "action: tip_quoll\ndescription: Say thanks.\ninputs:\n  order: Order\n  patron: Patron\n"),
        ("types/quoll.yaml", "entity: Quoll\ndescription: A rare one.\nextends: Patron\nwhere: { patron_id: q }\n"),
        ("words/shared.yaml", "terms:\n  - term: basket\n    means: Order\n    description: An unpaid order.\n"),
    ] {
        let said = call(&mut s, "propose_change", json!({ "file": file, "content": content, "reason": "r", "include_private": true }));
        ids.push(serde_json::from_str::<Json>(&said).unwrap()["queued"].as_str().unwrap_or_else(|| panic!("{}", said)).to_string());
    }
    for may in [false, true] {
        let mut s = session(&shop.dir(), may, None);
        let d = call(&mut s, "describe", json!({ "name": "Order" }));
        assert!(!d.contains("quoll") && !d.contains(&ids[0]), "{}", d);
        assert!(d.contains(&ids[2]), "a shared word that waits is still said: {}", d);
        let hint = |s: &mut McpSession, entity: &str| call(s, "propose_patch", json!({ "op": "add_term", "term": "x", "means": entity, "description": "d", "reason": "r" })).replace(entity, "NAME");
        assert_eq!(hint(&mut s, "Quoll"), hint(&mut s, "Nobody"));
    }
    let d = call(&mut session(&shop.dir(), true, None), "describe", json!({ "name": "Order", "include_private": true }));
    assert!(d.contains("tip_quoll"), "{}", d);
    #[cfg(feature = "cli")]
    {
        let run = |more: &[&str]| String::from_utf8(std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["describe", "Order", "--json", "--dir"]).arg(shop.dir()).args(more).output().unwrap().stdout).unwrap();
        assert!(!run(&[]).contains("quoll") && run(&["--include-private"]).contains("tip_quoll"), "{}", run(&[]));
    }
}

/// `private:` filled in from a param is private too: `describe` reads the texts as they were sent.
#[test]
fn a_param_that_says_private_is_read_as_private() {
    let shop = Shop::new("param");
    std::fs::write(shop.dir().join("ontology.yaml"), "name: shop\nformat: 5\nparams:\n  hide: true\n").unwrap();
    let mut s = session(&shop.dir(), true, None);
    let said = call(&mut s, "propose_change", json!({ "file": "actions/quokka.yaml", "content": "action: bill_quokka\ndescription: No line.\nprivate: {{hide}}\ninputs:\n  order: Order\n", "reason": "r" }));
    assert!(said.contains("queued"), "{}", said);
    let d = call(&mut s, "describe", json!({ "name": "Order" }));
    assert!(!d.contains("quokka"), "{}", d);
    let listed = serde_json::to_string(&Space::load(shop.dir()).unwrap().proposals().unwrap()).unwrap();
    assert!(!listed.contains("quokka"), "{}", listed);
}

#[test]
fn an_event_does_not_name_a_private_definition_that_only_waits() {
    let shop = Shop::new("event");
    let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
    let mut s = session(&shop.dir(), true, Some(seen.clone()));
    for (file, content) in SECRET {
        call(&mut s, "propose_change", json!({ "file": file, "content": content, "reason": "r" }));
    }
    let told = seen.lock().unwrap().clone();
    assert_eq!(told.iter().filter(|e| e.kind() == "proposal_created").count(), 3);
    let said = serde_json::to_string(&told).unwrap();
    assert!(leaks(&said).is_empty(), "{:?}: {}", leaks(&said), said);
}

#[cfg(feature = "cli")]
#[test]
fn the_command_line_says_nothing_of_it_unless_asked() {
    let shop = Shop::new("cli");
    let ids = queue(&shop.dir());
    let run = |more: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["describe", "Order", "--json", "--dir"]).arg(shop.dir()).args(more).output().unwrap();
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let bare = run(&[]);
    assert!(leaks(&bare).is_empty() && bare.contains(&ids[3]), "{:?}: {}", leaks(&bare), bare);
    assert!(run(&["--include-private"]).contains("bill_quokka"));
}
