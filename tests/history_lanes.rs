//! 0.4.14, with the real binary: History as lanes, the Graph's Everything and one counting rule.
//!
//! * `GET /api/git/log?lanes=1` draws each agent's suggestion, import and person's draft as a lane beside main:
//!   one Accept later the agent's own step is still there (the Accept's second parent), with who suggested it and
//!   where it started; a suggestion set aside ends with who and why; one that waits stays open; a published draft
//!   joins main with its own changes. Nothing about format 5 changes: it all comes from history and the records.
//! * `GET /api/plane?every=1` is every entity and every link at once, small enough to draw.
//! * A suggestion's card counts the review's way: a change is one thing the review lists, and the rows written
//!   into an entity are named beside the counts (Needs you said 15 where the review said 13).
#![cfg(unix)]
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-lanes-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(root: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, who: Option<&str>, body: Option<&Json>) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\nX-Lorefile: page\r\n");
    }
    if let Some(w) = who {
        req.push_str(&format!("X-Lorefile-Me: {}\r\n", w));
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

fn dechunk(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}

fn get(port: u16, path: &str) -> Json {
    let (s, j) = http(port, "GET", path, Some("Vinay"), None);
    assert_eq!(s, 200, "{} {}", path, j);
    j
}

/// An agent over stdio, named by `clientInfo.name`: the tool results' texts.
fn agent(root: &Path, client: &str, calls: &[(&str, Json)]) -> Vec<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":client,"version":"1"}}})).unwrap();
        for (i, (name, args)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().skip(1).map(|l| serde_json::from_str::<Json>(l).unwrap()["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()).collect()
}

fn queued(text: &str) -> String {
    let j: Json = serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON: {}", text));
    j["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", text)).to_string()
}

fn record(dir: &Path, id: &str) -> Json {
    serde_json::from_str(&fs::read_to_string(dir.join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap()
}

fn lane(log: &Json, f: impl Fn(&Json) -> bool) -> &Json {
    log["lanes"].as_array().unwrap_or_else(|| panic!("no lanes: {}", log)).iter().find(|l| f(l)).unwrap_or_else(|| panic!("no such lane in {}", log["lanes"]))
}

#[test]
fn history_draws_each_suggestion_draft_and_set_aside_as_a_lane_beside_main() {
    if !has_git() {
        return;
    }
    let s = scratch("history");
    let root = s.join("spaces");
    let dir = root.join("shop");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), &dir);
    let _ = fs::remove_dir_all(dir.join("templates"));
    let srv = serve(&root, 7881);
    let port = 7881;
    assert!(dir.join(".git").exists(), "history started");
    let start = git(&dir, &["rev-parse", "HEAD"]);

    // Claude Code suggests a word; Vinay accepts it
    let a = queued(&agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_term", "term": "patron", "means": "Customer", "reason": "The shop says patron." }))])[0]);
    let step_a = record(&dir, &a)["branch_commit"].as_str().unwrap().to_string();
    let rv = get(port, &format!("/s/shop/api/proposals/{}/review", a));
    let (st, ok) = http(port, "POST", "/s/shop/api/proposals/accept", Some("Vinay"), Some(&json!({ "id": a, "seen": rv["fingerprint"] })));
    assert_eq!(st, 200, "{}", ok);
    let joined_a = git(&dir, &["rev-parse", "HEAD"]);
    assert!(git(&dir, &["branch", "--list"]).trim().lines().all(|b| !b.contains("proposals/")), "Accept leaves no branch behind");

    // ChatGPT suggests another; Vinay says not now, with why
    let b = queued(&agent(&root, "ChatGPT", &[("propose_patch", json!({ "op": "add_term", "term": "regular", "means": "Customer", "reason": "Staff say regular." }))])[0]);
    let (st, r) = http(port, "POST", "/s/shop/api/proposals/dismiss", Some("Vinay"), Some(&json!({ "id": b, "why": "we say patron" })));
    assert_eq!(st, 200, "{}", r);

    // Vinay's own draft from the page, published
    let (st, r) = http(port, "POST", "/s/shop/api/patch", Some("Vinay"), Some(&json!({ "op": "set_type_description", "type": "Customer", "text": "Someone who pays the shop." })));
    assert_eq!(st, 200, "{}", r);
    let (st, r) = http(port, "POST", "/s/shop/api/draft/publish", Some("Vinay"), Some(&json!({})));
    assert_eq!(st, 200, "{}", r);
    let published = git(&dir, &["rev-parse", "HEAD"]);

    // Claude Code suggests a third, which waits
    let c = queued(&agent(&root, "Claude Code", &[("propose_patch", json!({ "op": "add_term", "term": "guest", "means": "Customer", "reason": "Checkout says guest." }))])[0]);

    let log = get(port, "/s/shop/api/git/log?lanes=1&limit=100");
    let commits = log["commits"].as_array().unwrap();
    assert!(commits.iter().all(|c| c["parents"].is_array()), "every change says its parents: {}", log);
    // the accepted suggestion: its own step, by the agent, from where it started to where it joined
    let la = lane(&log, |l| l["proposal"] == a.as_str());
    assert_eq!((la["kind"].as_str(), la["state"].as_str(), la["who"].as_str()), (Some("suggestion"), Some("joined"), Some("Claude Code")), "{}", la);
    assert_eq!(la["joined"], joined_a.as_str());
    assert_eq!(la["from"], start.as_str(), "it started where main was when the agent suggested it");
    assert_eq!(la["steps"][0]["hash"], step_a.as_str(), "the agent's own step is still there after Accept");
    assert_eq!(la["steps"][0]["who"], "Claude Code");
    assert!(!la["steps"][0]["message"].as_str().unwrap().starts_with("An agent learned"), "{}", la["steps"][0]);
    let accept = commits.iter().find(|c| c["hash"] == joined_a.as_str()).unwrap();
    assert_eq!(accept["author"], "Vinay via page", "who accepted it");
    // the one set aside: it ends, with who and why
    let lb = lane(&log, |l| l["proposal"] == b.as_str());
    assert_eq!((lb["state"].as_str(), lb["ended_by"].as_str(), lb["why"].as_str(), lb["who"].as_str()), (Some("set aside"), Some("Vinay"), Some("we say patron"), Some("ChatGPT")), "{}", lb);
    assert!(lb["joined"].is_null() && lb["ended"].as_str().is_some_and(|e| !e.is_empty()));
    // the draft that joined main: written and published by Vinay
    let ld = lane(&log, |l| l["kind"] == "draft");
    assert_eq!((ld["state"].as_str(), ld["who"].as_str(), ld["joined"].as_str()), (Some("joined"), Some("Vinay"), Some(published.as_str())), "{}", ld);
    // the one still waiting: open, from main's head
    let lc = lane(&log, |l| l["proposal"] == c.as_str());
    assert_eq!((lc["state"].as_str(), lc["from"].as_str()), (Some("waiting"), Some(published.as_str())), "{}", lc);
    assert!(lc["joined"].is_null() && lc["show"].as_str().is_some());
    // without lanes=1 the answer is as before
    assert!(get(port, "/s/shop/api/git/log?limit=100").get("lanes").is_none());
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn every_entity_and_link_at_once_and_one_counting_rule_for_a_suggestion() {
    if !has_git() {
        return;
    }
    let s = scratch("every");
    let root = s.join("spaces");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &root.join("shop"));
    let srv = serve(&root, 7882);
    let port = 7882;

    // every entity as [name, label, area, light] and every link between two of them as [from, to, name]
    let plane = get(port, "/s/shop/api/plane");
    let every = get(port, "/s/shop/api/plane?every=1");
    assert_eq!(every["every"], true);
    let ents = every["entities"].as_array().unwrap();
    assert_eq!(ents.len(), plane["entities"].as_array().unwrap().len(), "{}", every);
    assert!(ents.iter().all(|e| e.as_array().map(|a| a.len() == 4 && a[0].is_string() && a[2].is_string()).unwrap_or(false)), "{}", every);
    let links = every["links"].as_array().unwrap();
    assert!(!links.is_empty() && links.iter().all(|l| l[0].as_u64().is_some_and(|i| (i as usize) < ents.len()) && l[1].as_u64().is_some_and(|i| (i as usize) < ents.len()) && l[2].is_string()), "{}", every);
    assert!(every["areas"].as_array().is_some_and(|a| a.iter().any(|x| x == "Fulfilment")));

    // an agent adds an area, an entity and two of its rows: the review lists two changes, and the card says
    // so, with the two rows beside them, never as two more changes
    let r = agent(&root, "Claude", &[("propose_patch", json!({ "ops": [
        { "op": "add_area", "name": "Contracts", "description": "Data contracts." },
        { "op": "add_type", "name": "DataContract", "domain": "Contracts", "description": "One versioned data contract.", "properties": { "contract_id": { "type": "string", "key": true, "description": "Its id." }, "version": { "type": "string", "description": "Which version." } } },
        { "op": "set_row", "type": "DataContract", "key": "c-1", "set": { "version": "1" } },
        { "op": "set_row", "type": "DataContract", "key": "c-2", "set": { "version": "2" } }
    ], "reason": "Model the contracts." }))]);
    let id = queued(&r[0]);
    let rv = get(port, &format!("/s/shop/api/proposals/{}/review", id));
    let n = rv["changes"].as_array().unwrap().len();
    let pr = get(port, "/s/shop/api/proposals");
    let card = &pr["cards"][&id];
    assert_eq!(card["headline"], rv["headline"], "Needs you shows the review's own title");
    assert_eq!(card["tally"]["changes"].as_u64(), Some(n as u64), "{}", card);
    assert_eq!(card["tally"]["rows"], 2, "{}", card);
    let kinds: Vec<&str> = card["tally"]["kinds"].as_array().unwrap().iter().filter_map(|k| k["words"].as_str()).collect();
    assert!(kinds.contains(&"1 area") && kinds.contains(&"1 entity"), "{:?}", kinds);
    let counted: u64 = card["tally"]["kinds"].as_array().unwrap().iter().filter_map(|k| k["n"].as_u64()).sum();
    assert_eq!(counted, n as u64, "the chips add up to the review's count");
    assert!(rv["headline"].as_str().unwrap().contains(&format!("{} changes", n)) || n == 1, "{}", rv["headline"]);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

/// The 0.4.14 review: an agent's bundle (what `propose_bundle` and `replaces` send) shows its counts on Needs
/// you like any suggestion, is a suggestion in History (it rides on an import branch), and once taken back
/// says so where it joined main, with its review one click away.
#[test]
fn an_agents_bundle_is_counted_on_its_card_a_suggestion_in_history_and_taken_back_in_words() {
    if !has_git() {
        return;
    }
    let s = scratch("bundle");
    let root = s.join("spaces");
    let dir = root.join("shop");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), &dir);
    let _ = fs::remove_dir_all(dir.join("templates"));
    let srv = serve(&root, 7883);
    let port = 7883;
    let files = json!([
        { "path": "types/contract.yaml", "content": "entity: Contract\ndescription: One signed contract.\nproperties:\n  contract_id: { type: string, key: true, description: Its id. }\n" },
        { "path": "types/clause.yaml", "content": "entity: Clause\ndescription: One clause of a contract.\nproperties:\n  clause_id: { type: string, key: true, description: Its id. }\n  contract_id: { type: string, description: Its contract. }\nrelationships:\n  in_contract: { to: Contract, cardinality: many-to-one }\n" }
    ]);
    let id = queued(&agent(&root, "Claude", &[("propose_bundle", json!({ "files": files, "reason": "Contracts and their clauses." }))])[0]);
    let pr = get(port, "/s/shop/api/proposals");
    let card = &pr["cards"][&id];
    assert_eq!(card["large"], true, "a bundle has the large card: {}", card);
    let kinds: Vec<&str> = card["tally"]["kinds"].as_array().unwrap_or_else(|| panic!("no tally: {}", card)).iter().filter_map(|k| k["words"].as_str()).collect();
    assert!(kinds.contains(&"2 entities") && kinds.contains(&"1 link"), "{:?}", kinds);
    assert!(card["title"].as_str().is_some_and(|t| !t.contains("from Claude")), "the sender is said on its own line: {}", card);

    let rv = get(port, &format!("/s/shop/api/proposals/{}/review", id));
    let (st, ok) = http(port, "POST", "/s/shop/api/proposals/accept", Some("Vinay"), Some(&json!({ "id": id, "seen": rv["fingerprint"] })));
    assert_eq!(st, 200, "{}", ok);
    let log = get(port, "/s/shop/api/git/log?lanes=1&limit=100");
    let l = lane(&log, |l| l["proposal"] == id.as_str());
    assert_eq!((l["kind"].as_str(), l["state"].as_str(), l["who"].as_str()), (Some("suggestion"), Some("joined"), Some("Claude")), "{}", l);
    assert!(l.get("taken_back_by").is_none(), "{}", l);

    let (st, r) = http(port, "POST", "/s/shop/api/proposals/take_back", Some("Vinay"), Some(&json!({ "id": id })));
    assert_eq!(st, 200, "{}", r);
    let log = get(port, "/s/shop/api/git/log?lanes=1&limit=100");
    let l = lane(&log, |l| l["proposal"] == id.as_str() && l["state"] == "joined");
    assert_eq!(l["taken_back_by"], "Vinay", "{}", l);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}
