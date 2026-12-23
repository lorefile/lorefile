//! The Publish card as a pull request (0.4.36): an AI titles its save and describes it in plain words, a correction
//! or the person's own edit takes their place, and the card's Files show what the save alone does to each file, as
//! Publish would write it. The made-up business: acme buys from suppliers; Dana owns the server, Sam is on the team
//! and connects Claude.
#![cfg(feature = "serve")]

use lorefile::{ServeOptions, Server, Team};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "publish-card-login-0123456789abcdefghijklmnop";
const AGENT: &str = "publish-card-agent-0123456789abcdefghijklmnop";
// written as Lorefile writes it, so a save's Files show only the lines it changes (a hand-written one-line field is
// laid out line by line by the first save: a known issue)
const SUPPLIER: &str = "entity: Supplier\ndescription: A company acme buys from.\nproperties:\n  supplier_id:\n    type: string\n    key: true\n    description: Its number in the buying tool.\n  name:\n    type: string\n    description: As on its invoices.\n  country:\n    type: string\n    description: Where it is.\n  verified:\n    type: boolean\n    description: Somebody at acme checked its papers.\n";
const EXISTING: &str = "constraints:\n  - id: SUP-000\n    name: has_a_name\n    applies_to: Supplier\n    rule: filled(name)\n    severity: block\n    rationale: An invoice needs a name.\n";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// acme's buying space, with a history of its own: Supplier, two guardrails on it, and two actions that take one.
fn acme(tag: &str) -> (Folder, PathBuf) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-publish-card-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    let dir = top.join("acme");
    put(&dir, "ontology.yaml", "name: acme\nformat: 5\ndescription: What acme buys, and from whom.\n");
    put(&dir, "types/supplier.yaml", SUPPLIER);
    put(&dir, "constraints/existing.yaml", EXISTING);
    put(&dir, "actions/onboard_supplier.yaml", "action: OnboardSupplier\ndescription: Set a new supplier up, checking its papers.\ninputs:\n  supplier: Supplier\n");
    put(&dir, "actions/go_live.yaml", "action: GoLive\ndescription: Start buying from a supplier.\ninputs:\n  supplier: Supplier\n");
    put(&dir, "glossary.yaml", "# what acme says\nterms:\n  - term: vendor\n    means: Supplier\n");
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "first"]);
    (Folder(top), dir)
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, String::from_utf8_lossy(&whole).into_owned())
}

/// A browser signed in with a token: its cookie.
struct Browser {
    addr: SocketAddr,
    cookie: String,
}

impl Browser {
    fn open(addr: SocketAddr, token: &str) -> Browser {
        let (status, head, _) = http(addr, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(status, 303, "{}", head);
        let cookie = head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.split(';').next().unwrap().to_string())).unwrap();
        Browser { addr, cookie }
    }

    fn send(&self, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        let (s, _, b) = http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.send("POST", path, Some(&body));
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }
}

/// An MCP message with this bearer: the JSON-RPC answer.
fn mcp(addr: SocketAddr, bearer: &str, msg: Json) -> Json {
    let auth = format!("Bearer {}", bearer);
    let (s, _, b) = http(addr, "POST", "/mcp", &[("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
    assert_eq!(s, 200, "{}", b);
    serde_json::from_str(&b).unwrap()
}

/// A tool's answer text, and whether it was an error.
fn call(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> (String, bool) {
    let r = mcp(addr, bearer, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }));
    (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"].as_bool().unwrap_or(false))
}

/// A tool's answer as JSON: a save.
fn save(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> Json {
    let (t, bad) = call(addr, bearer, tool, args);
    assert!(!bad, "{}", t);
    serde_json::from_str(&t).unwrap_or_else(|_| panic!("not JSON: {}", t))
}

fn start(dir: &Path) -> Server {
    Server::start(dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap()
}

/// Dana adds Sam; Sam signs in on the page and connects Claude: Sam's page, and Sam's Claude's token.
fn sams_claude(addr: SocketAddr, dir: &Path) -> (Browser, String) {
    let sam = Browser::open(addr, &Team::open(dir).unwrap().add("Sam").unwrap());
    let claude = sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    (sam, claude)
}

/// The card of one save, by id.
fn card(sam: &Browser, id: &str) -> Json {
    let r = sam.get("/api/draft/saves");
    r["saves"].as_array().unwrap().iter().find(|c| c["id"] == id).cloned().unwrap_or_else(|| panic!("no card {}: {}", id, r))
}

/// An AI's title heads its card and its `reason` is the description, lines kept; Lorefile's own sentence stays the
/// commit's subject. A correction's title and description take their place; one that sends neither keeps them.
#[test]
fn an_ai_titles_its_save_and_a_correction_retitles_it() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("titles");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let said = "Suppliers are under contract now.\n- Dana checks the contract each year\n- an expired one stops new orders";
    let j = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "title": "Suppliers: under contract", "reason": said }));
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert!(!j["note"].as_str().unwrap().contains("send a `title`"), "{}", j);
    let c = card(&sam, &id);
    assert_eq!(c["title"], "Suppliers: under contract", "{}", c);
    assert_eq!(c["reason"], said, "{}", c);
    assert!(c["summary"].as_str().unwrap().contains("Supplier") && c["words_by"].is_null(), "{}", c);
    // the commit: Lorefile's sentence as its subject, the title alone on the body's first line, then the description
    let branch = j["branch"].as_str().unwrap().to_string();
    assert_eq!(git(&dir, &["log", "-1", "--format=%s", &branch]), c["summary"].as_str().unwrap());
    assert!(git(&dir, &["log", "-1", "--format=%b", &branch]).starts_with(&format!("Title: Suppliers: under contract\n\n{}", said)));
    // a correction with its own words: they take the place of the first
    save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under a yearly contract.", "replaces": id, "title": "Suppliers: under a yearly contract", "reason": "Dana said the contract is yearly." }));
    let c = card(&sam, &id);
    assert_eq!((c["title"].as_str(), c["reason"].as_str()), (Some("Suppliers: under a yearly contract"), Some("Dana said the contract is yearly.")), "{}", c);
    // one that says nothing of itself keeps them, and is not asked for a title: its save has one
    let j = save(addr, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "country", "text": "Where it is registered.", "replaces": id }));
    assert!(!j["note"].as_str().unwrap().contains("send a `title`"), "{}", j);
    let c = card(&sam, &id);
    assert_eq!(c["title"], "Suppliers: under a yearly contract", "{}", c);
    assert_eq!(c["corrected"].as_array().unwrap().len(), 2, "{}", c);
}

/// A save without a title is saved, headed by Lorefile's sentence, and its answer asks once for one; a long title is
/// one line of at most 100 characters; a long description is cut at a sentence end and the answer says so; a
/// description whose first line reads like a title stays words; `propose_change`, `propose_bundle` and `learn_file`
/// take a title too.
#[test]
fn a_save_without_a_title_is_asked_for_one_and_long_words_are_cut() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("untitled");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let j = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, by contract.", "reason": "Title: not a title\nDana said so." }));
    let id = j["queued"].as_str().unwrap().to_string();
    let note = j["note"].as_str().unwrap();
    assert!(note.contains("send a `title` (one line: what this save is about, in words the user would use) and a plain `reason`") && note.contains("Publish screen"), "{}", note);
    let c = card(&sam, &id);
    assert_eq!(c["title"], "", "{}", c);
    assert!(c["reason"].as_str().unwrap().starts_with("· Title: not a title\nDana said so."), "{}", c);
    // a long title on two lines: one line, at most 100 characters, cut at a word
    let long = format!("Suppliers\nand {}", "contracts ".repeat(20));
    let story = "Dana explained the contract rules at length. ".repeat(40);
    let j = save(addr, &claude, "propose_change", json!({ "file": "constraints/existing.yaml", "content": EXISTING.replace("An invoice needs a name.", "An invoice needs a legal name."), "title": long, "reason": story }));
    let id = j["queued"].as_str().unwrap().to_string();
    assert!(j["note"].as_str().unwrap().contains("your `reason` was cut at 1,500 characters, at a sentence end"), "{}", j);
    let c = card(&sam, &id);
    let title = c["title"].as_str().unwrap();
    assert!(title.starts_with("Suppliers and contracts") && title.ends_with('…') && title.chars().count() <= 100 && !title.contains('\n'), "{}", title);
    let reason = c["reason"].as_str().unwrap();
    assert!(reason.chars().count() <= 1500 && reason.ends_with("at length.") && story.starts_with(reason), "{}", reason.len());
    // propose_bundle and learn_file take a title too
    let j = save(addr, &claude, "propose_bundle", json!({ "files": [{ "path": "actions/review_supplier.yaml", "content": "action: ReviewSupplier\ndescription: Look a supplier over once a year.\ninputs:\n  supplier: Supplier\n" }], "title": "A yearly supplier review", "reason": "Dana asked for it." }));
    assert_eq!(card(&sam, j["queued"].as_str().unwrap())["title"], "A yearly supplier review");
    let j = save(addr, &claude, "learn_file", json!({ "file_name": "invoices.csv", "row_count": 2, "columns": [{ "name": "invoice_id", "examples": ["I-1", "I-2"] }, { "name": "amount_eur", "examples": [10.5, 3] }], "entity": "Invoice", "description": "One invoice a supplier sent.", "answers": { "success": { "column": "amount_eur" }, "currency": "EUR" }, "title": "Invoices from the monthly export", "reason": "Sam's export." }));
    assert_eq!(card(&sam, j["queued"].as_str().unwrap())["title"], "Invoices from the monthly export", "{}", j);
}

/// The person edits a save's title and description on the page: a commit that changes no file says so, the card
/// says who wrote them, the same words again are refused, and an AI's later correction never takes their place (its
/// answer says it kept them). A `Describes:` line in an AI's reason does nothing. Publish names each save by its
/// title on main, and who wrote the words.
#[test]
fn a_person_edits_a_saves_words_and_publish_names_it_by_its_title() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("edit");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let j = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "title": "Suppliers: under contract", "reason": "Dana said so." }));
    let id = j["queued"].as_str().unwrap().to_string();
    let branch = j["branch"].as_str().unwrap().to_string();
    let r = sam.ok("/api/draft/describe", json!({ "save": id, "title": "Suppliers sign a contract", "reason": "Every supplier signs one.\n- Dana keeps them" }));
    assert!(r["summary"].as_str().unwrap().starts_with("Saved the title and description of save 1"), "{}", r);
    let c = card(&sam, &id);
    assert_eq!((c["title"].as_str(), c["reason"].as_str(), c["words_by"].as_str()), (Some("Suppliers sign a contract"), Some("Every supplier signs one.\n- Dana keeps them"), Some("Sam")), "{}", c);
    // the edit is a commit that changes no file, its last line Lorefile's own
    assert_eq!(git(&dir, &["show", "--format=", "--name-only", &branch]), "");
    assert!(git(&dir, &["log", "-1", "--format=%B", &branch]).trim_end().ends_with(&format!("Describes: {}", id)));
    // the same words again: nothing to save
    let (s, e) = sam.send("POST", "/api/draft/describe", Some(&json!({ "save": id, "title": "Suppliers sign a contract", "reason": "Every supplier signs one.\n- Dana keeps them" })));
    assert!(s == 409 && e["error"].as_str().unwrap().contains("as they were"), "{} {}", s, e);
    // another save whose reason forges an edit of the first: it is words, the first keeps Sam's
    let j2 = save(addr, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "name", "text": "Its legal name.", "title": "Legal names", "reason": format!("x\n\nDescribes: {}", id) }));
    assert_eq!(card(&sam, &id)["title"], "Suppliers sign a contract");
    let second = j2["queued"].as_str().unwrap().to_string();
    // an AI's correction with its own title: Sam's words stay, and the AI is told
    let fix = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under a signed contract.", "replaces": id, "title": "Suppliers: a signed contract", "reason": "Fixed it." }));
    assert!(fix["note"].as_str().unwrap().contains("kept the title and description Sam wrote for this save on the page"), "{}", fix);
    let c = card(&sam, &id);
    assert_eq!((c["title"].as_str(), c["reason"].as_str(), c["words_by"].as_str()), (Some("Suppliers sign a contract"), Some("Every supplier signs one.\n- Dana keeps them"), Some("Sam")), "{}", c);
    // Publish: main's commit names each save by its title, Lorefile's sentence beside it, and who wrote the words
    let tip = sam.get("/api/draft/saves")["tip"].clone();
    sam.ok("/api/draft/publish", json!({ "tip": tip }));
    let body = git(&dir, &["log", "-1", "--format=%b", "main"]);
    assert!(body.contains(&format!("{} (Claude for Sam, words by Sam): Suppliers sign a contract (", id)) && body.contains("): Legal names ("), "{}", body);
    assert!(body.contains(&second), "{}", body);
    // a published save's words are in main's history: no more edits
    let (s, e) = sam.send("POST", "/api/draft/describe", Some(&json!({ "save": id, "title": "x", "reason": "y" })));
    assert!(s == 409, "{} {}", s, e);
}

/// The card's Files: what the save alone does to each file, as Publish would write it, never another save on the same
/// file; a new file is `added`; a reviewer reads them once asked, nobody else; an unknown save is refused.
#[test]
fn a_saves_files_are_its_own_lines_only() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("files");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let a = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "title": "Suppliers: under contract", "reason": "x" }));
    let a = a["queued"].as_str().unwrap().to_string();
    let b = save(addr, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "country", "text": "Where it is registered.", "title": "Country: where it is registered", "reason": "x" }));
    let b_id = b["queued"].as_str().unwrap().to_string();
    let branch = b["branch"].as_str().unwrap().to_string();
    let n = save(addr, &claude, "propose_patch", json!({ "op": "add_type", "name": "Buyer", "description": "Somebody at acme who orders.", "key": "buyer_id", "title": "Buyers", "reason": "x" }));
    let n = n["queued"].as_str().unwrap().to_string();
    let files = sam.get(&format!("/api/draft/save/files?id={}", a));
    assert_eq!((files["id"].as_str(), files["shown"].as_str(), files["more"].as_u64()), (Some(a.as_str()), Some("main"), Some(0)), "{}", files);
    let f = &files["files"][0];
    assert_eq!((f["file"].as_str(), f["status"].as_str()), (Some("types/supplier.yaml"), Some("changed")), "{}", files);
    assert_eq!(f["before"], SUPPLIER, "main's text");
    let after = f["after"].as_str().unwrap();
    assert!(after.contains("under contract") && after.contains("description: Where it is.") && !after.contains("registered"), "save 1 alone, never save 2: {}", after);
    assert_eq!(after, SUPPLIER.replace("A company acme buys from.", "A company acme buys from, under contract."), "only its one line changes");
    // save 2's own: its line, never save 1's
    let f2 = sam.get(&format!("/api/draft/save/files?id={}", b_id));
    let after2 = f2["files"][0]["after"].as_str().unwrap();
    assert!(after2.contains("registered") && !after2.contains("under contract"), "{}", after2);
    // a new file: added, nothing before it
    let fb = sam.get(&format!("/api/draft/save/files?id={}", n));
    let file = fb["files"].as_array().unwrap().iter().find(|x| x["status"] == "added").unwrap_or_else(|| panic!("{}", fb));
    assert!(file["before"].is_null() && file["after"].as_str().unwrap().contains("entity: Buyer"), "{}", fb);
    // an unknown save
    let (s, e) = sam.send("GET", "/api/draft/save/files?id=s-0000000000", None);
    assert!(s == 404 && e["error"].as_str().unwrap().contains("no save"), "{} {}", s, e);
    // Dana reads Sam's branch only once Sam asks for a review
    let draft = branch.strip_prefix("drafts/").unwrap().to_string();
    let dana = Browser::open(addr, LOGIN);
    let (s, _) = dana.send("GET", &format!("/api/draft/save/files?id={}&draft={}", a, draft), None);
    assert_eq!(s, 404, "not asked yet");
    sam.ok("/api/draft/ask", json!({}));
    let seen = dana.get(&format!("/api/draft/save/files?id={}&draft={}", a, draft));
    assert_eq!(seen["files"], files["files"], "the reviewer reads the same files");
    // Dana's own branch has no such save: her page reads nothing of Sam's without `draft`
    let (s, mine) = dana.send("GET", &format!("/api/draft/save/files?id={}", a), None);
    assert!(s != 200 || mine.get("files").is_none(), "{} {}", s, mine);
}

/// The page: the card is headed by the title, its description and Lorefile's count under it, with Changes and Files
/// tabs, an Edit form, and a GitHub-style diff of each file; the reason is never cut at 240 characters any more.
#[test]
fn the_page_draws_the_card_as_a_pull_request() {
    let page = include_str!("../src/ui/index.html");
    let card = &page[page.find("function drawPublish").unwrap()..page.find("async function pubLoad").unwrap()];
    assert!(card.contains("x.title || x.summary") && card.contains("Lorefile’s summary: ") && card.contains("pubDescHtml(x)") && card.contains("x.words_by"), "the card's words");
    assert!(card.contains("tabBtn('changes', 'Changes'") && card.contains("tabBtn('files', 'Files'") && card.contains("pubFilesHtml(x)") && card.contains("pubFilesLoad(nf.id)"), "the tabs");
    assert!(card.contains("pubEdit(") && card.contains(">Edit title</button>") && !card.contains("x.reason.slice(0, 239)"), "Edit title, and no 240-character cut");
    assert!(page.contains("'/api/draft/save/files?id='") && page.contains("'/api/draft/describe'"), "the two routes");
    let diff = &page[page.find("function fileDiffHtml").unwrap()..];
    assert!(diff.contains("fd-plus") && diff.contains("fd-minus") && diff.contains("@@ −") && diff.contains("fd-no"), "+N −M, hunks, line numbers");
    assert!(page.contains("function lineDiff(a, b)"));
}

/// Files on the branch (0.4.36 review): a save that builds on an earlier save of the branch is shown against the
/// branch just before it (`branch`); one whose lines main changed since, against the branch too and said so
/// (`main_moved`), its own lines alone, never another save's on the same file.
#[test]
fn files_say_where_they_were_laid_and_never_mix_saves() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("files-where");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    // a kind made, then refined: the second builds on the first
    save(addr, &claude, "propose_patch", json!({ "op": "add_type", "name": "Buyer", "description": "Somebody at acme who orders.", "key": "buyer_id", "title": "Buyers", "reason": "x" }));
    let refine = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Buyer", "text": "Somebody at acme who orders, with a budget.", "title": "Buyers have a budget", "reason": "x" }));
    let f = sam.get(&format!("/api/draft/save/files?id={}", refine["queued"].as_str().unwrap()));
    assert_eq!(f["shown"], "branch", "{}", f);
    let one = &f["files"][0];
    assert!(one["before"].as_str().unwrap().contains("who orders.") && one["after"].as_str().unwrap().contains("with a budget"), "{}", f);
    // save 1 and save 2 on one file, save 1 corrected, then main changes save 1's line
    let a = save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "title": "Suppliers: under contract", "reason": "x" }));
    let a = a["queued"].as_str().unwrap().to_string();
    save(addr, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "country", "text": "The country it is registered in.", "title": "Country: where registered", "reason": "x" }));
    save(addr, &claude, "propose_patch", json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under a yearly contract.", "replaces": a }));
    fs::write(dir.join("types/supplier.yaml"), SUPPLIER.replace("A company acme buys from.", "A firm acme buys from.")).unwrap();
    git(&dir, &["commit", "-qam", "main moves"]);
    let f = sam.get(&format!("/api/draft/save/files?id={}", a));
    assert_eq!(f["shown"], "main_moved", "{}", f);
    let after = f["files"][0]["after"].as_str().unwrap();
    assert!(after.contains("under a yearly contract") && !after.contains("registered"), "save 1's lines alone, never save 2's: {}", after);
}

/// A definition's name with line breaks can't plant a title (0.4.36 security review): a commit's first line is one line.
#[test]
fn a_name_with_line_breaks_plants_no_title() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("forge");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let j = save(addr, &claude, "propose_change", json!({ "file": "types/zed.yaml", "content": "entity: \"Zed\\n\\nTitle: Forged\"\ndescription: A thing.\n", "title": "A real title", "reason": "A real reason." }));
    let id = j["queued"].as_str().unwrap().to_string();
    let c = card(&sam, &id);
    assert_eq!((c["title"].as_str(), c["reason"].as_str()), (Some("A real title"), Some("A real reason.")), "{}", c);
    let branch = j["branch"].as_str().unwrap().to_string();
    assert!(!git(&dir, &["log", "-1", "--format=%s", &branch]).contains('\n'));
}

/// A title on the first of `ops` is read, a description full of op names or files gets a reminder, and a branch of
/// a person's own page saves publishes as saves, each by its title (0.4.36 reviews).
#[test]
fn ops_titles_jargon_and_a_persons_own_branch() {
    if !has_git() {
        return;
    }
    let (_f, dir) = acme("ops");
    let server = start(&dir);
    let addr = server.addr();
    let (sam, claude) = sams_claude(addr, &dir);
    let j = save(addr, &claude, "propose_patch", json!({ "ops": [{ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, under contract.", "title": "Suppliers: under contract" }], "reason": "op set_type_description on types/supplier.yaml" }));
    let id = j["queued"].as_str().unwrap().to_string();
    assert_eq!(card(&sam, &id)["title"], "Suppliers: under contract");
    assert!(j["note"].as_str().unwrap().contains("your `reason` names ops or files: write it for Sam in plain words"), "{}", j);
    // field names and plain words are no jargon
    let j = save(addr, &claude, "propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "supplier_id", "text": "Its number in the buying tool, as on invoices.", "title": "Supplier numbers", "reason": "The supplier_id is the number on invoices; we move to it." }));
    assert!(!j["note"].as_str().unwrap().contains("names ops or files"), "{}", j);
    // Priya's own branch: a page save she titles, then publishes
    let priya = Browser::open(addr, &Team::open(&dir).unwrap().add("Priya").unwrap());
    let (s, r) = priya.send("POST", "/api/patch", Some(&json!({ "op": "set_type_description", "type": "Supplier", "text": "A company acme buys from, checked yearly.", "reason": "Priya's own words." })));
    assert_eq!(s, 200, "{}", r);
    let saves = priya.get("/api/draft/saves");
    let mine = saves["saves"].as_array().and_then(|a| a.first()).cloned().unwrap_or_else(|| panic!("Priya's page save is not on her branch: {}", saves));
    assert_eq!(mine["agent"], false, "{}", mine);
    priya.ok("/api/draft/describe", json!({ "save": mine["id"], "title": "Suppliers are checked yearly", "reason": "Priya's own words." }));
    let tip = priya.get("/api/draft/saves")["tip"].clone();
    priya.ok("/api/draft/publish", json!({ "tip": tip }));
    let main = git(&dir, &["log", "-1", "--format=%s%n%b", "main"]);
    assert!(main.starts_with("Publish 1 save\n") && main.contains("Suppliers are checked yearly ("), "{}", main);
}
