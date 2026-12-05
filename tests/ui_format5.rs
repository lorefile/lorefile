//! The page's format 5 screens, on the real binary (format 5 spec E8; format freeze 2b, 3a, 3b).
//! `GET /api/migrate` is the dry run in words with its counts, and `POST /api/migrate` is the move a
//! person presses on Needs you: one write, refused without the page's write header, refused while
//! proposals wait unless the person says to set them aside, and the one write a space in an older
//! format still takes (every other save answers W157). Every space here is made up; each test
//! serves on a port of its own between 7743 and 7749 and stops the server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const RUNNING: &str = env!("CARGO_PKG_VERSION");
const PAGE: &str = include_str!("../src/ui/index.html");

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-ui5-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `lorefile serve` with edits on and no sign-in, stopped when dropped.
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--allow-edit", "--no-examples", "--no-auth", "--no-history"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

/// One request: its status and its JSON body.
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut got = String::new();
    let _ = s.read_to_string(&mut got);
    let status = got.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = got.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    (status, serde_json::from_str(body).unwrap_or(Json::Null))
}

/// A write as the page sends it: its header, an Origin that names the Host, and a name.
fn page_post(port: u16, path: &str, body: Json) -> (u16, Json) {
    let origin = format!("http://127.0.0.1:{}", port);
    http(port, "POST", path, &[("Content-Type", "application/json"), ("X-Lorefile", "page"), ("X-Lorefile-Me", "Priya"), ("Origin", &origin)], &body.to_string())
}

const MANIFEST4: &str = "name: shop\nformat: 4\ndomains:\n  - name: Sales\n    types: [Order]\n";
const ORDER4: &str = "type: Order\ndomain: Sales\ndescription: One order from the shop.\nproperties:\n  order_id: { type: string, key: true }\n";
const ORDER5: &str = "entity: Order\ndescription: One order from the shop.\nproperties:\n  order_id: { type: string, key: true }\n";

fn format4(tag: &str) -> Space {
    Space::new(tag, &[("ontology.yaml", MANIFEST4), ("types/order.yaml", ORDER4)])
}

#[test]
fn get_migrate_on_a_format_4_space_gives_the_dry_run_and_its_counts() {
    let sp = format4("dry");
    let port = 7743;
    let _srv = serve(&sp.0, port);
    let (status, j) = http(port, "GET", "/api/migrate", &[], "");
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["from"], 4, "{}", j);
    assert_eq!(j["to"], 5, "{}", j);
    assert_eq!(j["older"], true, "{}", j);
    assert_eq!(j["files"], 2, "the manifest and the entity's file: {}", j);
    assert_eq!(j["errors_after"], 0, "{}", j);
    assert_eq!(j["waiting"], 0, "{}", j);
    assert_eq!(j["editable"], true, "{}", j);
    let words = j["words"].as_str().unwrap();
    assert!(words.starts_with("Space shop: format 4 -> 5  (dry run, nothing written)"), "{}", words);
    assert!(words.contains("type: Order -> entity: Order") || words.contains("type: -> entity:"), "{}", words);
    assert!(words.contains("2 files would change. The result compiles: 0 errors"), "{}", words);
    // every file, as --all lists them
    let (status, all) = http(port, "GET", "/api/migrate?all=1", &[], "");
    assert_eq!(status, 200);
    assert_eq!(all["all"], true);
    assert!(!all["words"].as_str().unwrap().contains("(use --all)"), "{}", all);
    // nothing was written, and the summary tells the page the space is older
    assert_eq!(sp.read("ontology.yaml"), MANIFEST4);
    assert_eq!(sp.read("types/order.yaml"), ORDER4);
    let (_, summary) = http(port, "GET", "/api/summary", &[], "");
    assert_eq!(summary["older_format"], 4, "{}", summary["older_format"]);
    assert_eq!(summary["format"], 5);
}

#[test]
fn post_migrate_moves_the_space_and_every_other_save_was_refused_before() {
    let sp = format4("move");
    let port = 7744;
    let _srv = serve(&sp.0, port);
    // an older space takes no save but the move (W157)
    let (status, j) = page_post(port, "/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order." }));
    assert_eq!(status, 409, "{}", j);
    assert_eq!(j["code"], "W157", "{}", j);
    let (status, j) = page_post(port, "/api/migrate", json!({}));
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["written"], true, "{}", j);
    assert_eq!(j["by"], "Priya via page", "{}", j);
    assert!(j["summary"].as_str().unwrap().starts_with("Moved shop to format 5: 2 files written."), "{}", j);
    let manifest = sp.read("ontology.yaml");
    assert!(manifest.contains("format: 5\n"), "{}", manifest);
    assert!(manifest.contains(&format!("checked_with: {}\n", RUNNING)), "{}", manifest);
    assert!(manifest.contains("areas:") && !manifest.contains("domains:"), "{}", manifest);
    assert!(sp.read("types/order.yaml").starts_with("entity: Order\n"), "{}", sp.read("types/order.yaml"));
    // no history: the files as they were are kept
    let backup = fs::read_dir(sp.0.join(".lorefile/migrate-backup")).unwrap().flatten().next().unwrap().path();
    assert_eq!(fs::read_to_string(backup.join("ontology.yaml")).unwrap(), MANIFEST4);
    // the server reads it again: it is format 5 now, and saves go through
    let (_, summary) = http(port, "GET", "/api/summary", &[], "");
    assert_eq!(summary["older_format"], Json::Null, "{}", summary["older_format"]);
    let (status, j) = page_post(port, "/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "An order." }));
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["written"], true, "{}", j);
}

#[test]
fn post_migrate_is_refused_without_the_pages_write_header() {
    let sp = format4("header");
    let port = 7745;
    let _srv = serve(&sp.0, port);
    let body = json!({ "by": "Priya" }).to_string();
    let (status, j) = http(port, "POST", "/api/migrate", &[("Content-Type", "application/json")], &body);
    assert_eq!(status, 403, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("X-Lorefile: write"), "{}", j);
    // a cross-site page: the header, from another origin
    let (status, _) = http(port, "POST", "/api/migrate", &[("Content-Type", "application/json"), ("X-Lorefile", "write"), ("Origin", "http://elsewhere.example")], &body);
    assert_eq!(status, 403);
    // a bearer token never moves a space
    let (status, _) = http(port, "POST", "/api/migrate", &[("Content-Type", "application/json"), ("X-Lorefile", "write"), ("Authorization", "Bearer anything")], &body);
    assert_eq!(status, 403);
    // a page write with no name says who first
    let origin = format!("http://127.0.0.1:{}", port);
    let (status, j) = http(port, "POST", "/api/migrate", &[("Content-Type", "application/json"), ("X-Lorefile", "page"), ("Origin", &origin)], "{}");
    assert_eq!(status, 400, "{}", j);
    assert_eq!(j["name_needed"], true, "{}", j);
    assert_eq!(sp.read("ontology.yaml"), MANIFEST4, "nothing written");
}

#[test]
fn post_migrate_on_a_format_5_space_says_there_is_nothing_to_move() {
    let manifest = "name: shop\nformat: 5\nareas:\n  - name: Sales\n    entities: [Order]\n";
    let sp = Space::new("five", &[("ontology.yaml", manifest), ("types/order.yaml", ORDER5)]);
    let port = 7746;
    let _srv = serve(&sp.0, port);
    let (status, j) = http(port, "GET", "/api/migrate", &[], "");
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["older"], false, "{}", j);
    assert!(j["words"].as_str().unwrap().contains("already format 5. Nothing to do."), "{}", j);
    let (status, j) = page_post(port, "/api/migrate", json!({}));
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["written"], false, "{}", j);
    assert_eq!(j["nothing"], true, "{}", j);
    assert_eq!(j["summary"], "This space is already format 5: there is nothing to move.", "{}", j);
    assert_eq!(sp.read("ontology.yaml"), manifest, "nothing written");
}

#[test]
fn post_migrate_waits_for_the_waiting_proposals_unless_the_person_sets_them_aside() {
    let sp = format4("waiting");
    let proposal = json!({ "id": "p-ui5", "file": "types/note.yaml", "content": "type: Note\ndescription: A note.\n", "via": "agent via MCP", "created_at": "2026-12-01T09:00:00Z", "status": "pending", "ok": true });
    fs::create_dir_all(sp.0.join(".lorefile/proposals")).unwrap();
    fs::write(sp.0.join(".lorefile/proposals/p-ui5.json"), proposal.to_string()).unwrap();
    let port = 7747;
    let _srv = serve(&sp.0, port);
    let (_, plan) = http(port, "GET", "/api/migrate", &[], "");
    assert_eq!(plan["waiting"], 1, "{}", plan);
    let (status, j) = page_post(port, "/api/migrate", json!({}));
    assert_eq!(status, 409, "{}", j);
    assert_eq!(j["waiting"], 1, "{}", j);
    assert!(j["error"].as_str().unwrap().starts_with("1 proposal waits for a person, written in format 4's spelling."), "{}", j);
    assert_eq!(sp.read("ontology.yaml"), MANIFEST4, "nothing written");
    let (status, j) = page_post(port, "/api/migrate", json!({ "leave_waiting": true }));
    assert_eq!(status, 200, "{}", j);
    assert_eq!(j["set_aside"], 1, "{}", j);
    assert!(sp.read("ontology.yaml").contains("format: 5\n"));
    let p: Json = serde_json::from_str(&sp.read(".lorefile/proposals/p-ui5.json")).unwrap();
    assert_eq!(p["status"], "set_aside", "{}", p);
    assert_eq!(p["decided_by"], "Priya via page", "{}", p);
}

/// The page asks for each of these, and says what the spec's wireframes say.
#[test]
fn the_page_has_the_format_5_screens() {
    for (what, text) in [
        ("the move's dry run", "B + '/api/migrate'"),
        ("every change", "/api/migrate?all=1"),
        ("the move's buttons", "See every change"),
        ("the previews", "B + '/api/previews'"),
        ("the empty list of previews", "has no previews, so there is nothing to turn on"),
        ("a preview's switch", "op: 'set_preview'"),
        ("extra", "Extra · not read by any check"),
        ("retired", "class=\"banner retired\""),
        ("W156's button", "Seen, stop asking"),
        ("the button's write", "B + '/api/seen'"),
    ] {
        assert!(PAGE.contains(text), "the page has {} (`{}`)", what, text);
    }
}

#[test]
fn the_page_lists_approvers_that_read_as_no_one_and_never_rewrites_them() {
    // #35: the page's dry run shares the words; only `lorefile migrate --nobody-words` rewrites
    let sp = Space::new("no-one", &[("ontology.yaml", MANIFEST4), ("types/order.yaml", ORDER4), ("actions/tag.yaml", "action: tag_order\ndescription: Tag an order.\ninputs: { order: Order }\nrequires_approval_from: none\n")]);
    let port = 7961;
    let _srv = serve(&sp.0, port);
    let (status, j) = http(port, "GET", "/api/migrate", &[], "");
    assert_eq!(status, 200, "{}", j);
    let words = j["words"].as_str().unwrap();
    assert!(words.contains("Approvers written as none, n/a or no one") && words.contains("Run with --nobody-words"), "{}", words);
    let (status, j) = page_post(port, "/api/migrate", json!({}));
    assert_eq!(status, 200, "{}", j);
    assert!(sp.read("actions/tag.yaml").ends_with("approvals:\n  - by: none\n"), "{}", sp.read("actions/tag.yaml"));
}
