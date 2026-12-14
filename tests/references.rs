//! References (0.4.17): screenshots, emails, call notes and PDFs stay in the user's own storage, and
//! Lorefile keeps only the link and what each file is about, so any AI can find the original later.
//! End to end with the real binary on `tests/fixtures/references` (a made-up agency, Brightline
//! Studio, with a GitHub repo and a Google Drive folder as places for files, and one screenshot
//! linked to `Client`): `describe` lists the reference with its place, `where_is(file)` gives the
//! saving rule and how to save and link, the MCP instructions and `summary` say it, a `javascript:`
//! or `http:` link is refused, a review says "adds 1 reference", a place that is not shaped right
//! is W174, and the page draws the link with `rel="noopener noreferrer"` and never fetches it.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SCREENSHOT: &str = "https://github.com/brightline-demo/client-files/blob/main/clients/juniper-bakery/2026-12-10-kickoff-thread.png";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/references")
}

/// A copy of the fixture as `<tmp>/brightline`, so a test may change it.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-references-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        copy_dir(&fixture(), &dir.join("brightline"));
        Tmp(dir)
    }
    fn space(&self) -> PathBuf {
        self.0.join("brightline")
    }
    fn put(&self, rel: &str, text: &str) {
        let p = self.space().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

fn lorefile(args: &[&str]) -> (String, bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), out.status.success())
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text))
}

#[test]
fn describe_lists_a_reference_with_its_place_and_who_added_it() {
    let dir = fixture();
    let (out, ok) = lorefile(&["describe", "-d", dir.to_str().unwrap(), "Client", "--json", "--no-examples"]);
    assert!(ok, "{}", out);
    let j = json_of(&out);
    let refs = j["references"].as_array().expect("Client lists its references");
    assert_eq!(refs.len(), 1, "{}", j["references"]);
    let r = &refs[0];
    assert_eq!(r["name"], "2026-12-10-kickoff-thread.png");
    assert_eq!(r["kind"], "file");
    assert_eq!(r["link"], SCREENSHOT);
    assert_eq!(r["ref"], "clients/juniper-bakery/2026-12-10-kickoff-thread.png");
    assert_eq!(r["store"], "client_files");
    assert_eq!(r["store_words"], "client_files (a GitHub repo)");
    assert_eq!(r["by"], "Dana Reyes");
    assert_eq!(r["at"], "2026-12-10");
    assert!(j["references_note"].as_str().unwrap().starts_with("Kept in your storage, not in Lorefile"), "{}", j["references_note"]);
    // a definition with none says nothing of them
    let (out, _) = lorefile(&["describe", "-d", dir.to_str().unwrap(), "OnboardingStep", "--json", "--no-examples"]);
    assert!(json_of(&out).get("references").is_none(), "{}", out);
    // the text form says it too, with where it is kept
    let (out, _) = lorefile(&["describe", "-d", dir.to_str().unwrap(), "Client", "--no-examples"]);
    assert!(out.contains("References (kept in your storage, not in Lorefile") && out.contains(SCREENSHOT) && out.contains("added by Dana Reyes"), "{}", out);
    // and the space is clean: a place for files is no data source that nothing reads
    let (out, ok) = lorefile(&["validate", "-d", dir.to_str().unwrap(), "--no-examples"]);
    assert!(ok && out.contains("0 warnings"), "{}", out);
}

#[test]
fn where_is_with_a_file_gives_the_place_its_rule_and_how_to_save_and_link() {
    let mut a = Agent::start(&fixture());
    let init = a.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }));
    let ins = init["result"]["instructions"].as_str().unwrap();
    // the instructions: a reference file is not data, save it with your own connector, link it, never invent a link
    for words in ["reference file", "`where_is` with `file`", "with your own connector", "kind: \"file\"", "Never invent a link", "link nothing"] {
        assert!(ins.contains(words), "the instructions say {:?}: {}", words, ins);
    }
    let text = a.tool("where_is", json!({ "file": "screenshot of the Juniper kickoff thread" }));
    let j = json_of(&text);
    assert_eq!(j["kept_in_lorefile"], false);
    assert_eq!(j["default"], "client_files");
    assert_eq!(j["stores"][0]["connection"], "client_files", "the default first");
    assert_eq!(j["stores"][0]["save_to"], "clients/<client>/<yyyy-mm-dd>-<what>.<ext>");
    assert_eq!(j["stores"][1]["connection"], "call_notes");
    let save = j["save"].as_str().unwrap();
    assert!(save.contains("your own GitHub connector") && save.contains("clients/<client>/") && save.contains("never stores"), "{}", save);
    let then = j["then"].as_str().unwrap();
    assert!(then.contains("add_decision") && then.contains("\"file\"") && then.contains("Never invent a link"), "{}", then);
    assert!(j["if_you_cant"].as_str().unwrap().contains("tell the user"), "{}", j);
    // the file already linked, found by its words
    assert_eq!(j["found"][0]["link"], SCREENSHOT, "{}", j);
    // describe over MCP lists it too
    let d = json_of(&a.tool("describe", json!({ "name": "Client" })));
    assert_eq!(d["references"][0]["store"], "client_files", "{}", d);
    // summary: where the files live, and the places are not counted as data sources
    let s = a.summary(json!({}));
    assert!(s.contains("## Where your files live") && s.contains("**client_files** (a GitHub repo, default)") && s.contains("save to clients/<client>/"), "{}", s);
    assert!(s.contains("0 data sources · 2 places for files") && !s.contains("## Data sources"), "{}", s);
}

#[test]
fn a_space_with_no_place_for_files_says_to_ask_and_save_nothing() {
    let t = Tmp::new("none");
    fs::remove_dir_all(t.space().join("sources")).unwrap();
    let mut a = Agent::start(&t.space());
    let j = json_of(&a.tool("where_is", json!({ "file": "call notes" })));
    assert_eq!(j["stores"], json!([]));
    let w = j["words"].as_str().unwrap();
    assert!(w.contains("names no place for files") && w.contains("don't save or link") && w.contains("holds: \"references\""), "{}", w);
}

#[test]
fn only_a_plain_https_link_to_a_file_is_kept() {
    let t = Tmp::new("links");
    let mut a = Agent::start(&t.space());
    let op = |link: &str| json!({ "op": "add_decision", "kind": "entity", "name": "OnboardingStep", "reason": "Dana sent the signed scope.", "decided": { "by": "Dana Reyes", "at": "2026-12-12", "statement": "The scope step comes before any account access.", "source": { "kind": "file", "ref": "clients/juniper-bakery/2026-12-12-signed-scope.pdf", "link": link } } });
    for (bad, says) in [
        ("javascript:alert(document.cookie)", "is not a web address"),
        ("data:image/png;base64,iVBORw0KGgo=", "is not a web address"),
        ("http://github.com/brightline-demo/client-files/x.pdf", "https://"),
        ("https://dana:hunter2@github.com/x.pdf", "login"),
        ("https://raw.githubusercontent.com/brightline-demo/client-files/main/x.pdf?token=GHSAT0AAAAAABQ", "token"),
    ] {
        let (text, error) = a.call("propose_patch", op(bad));
        assert!(error, "{} was taken: {}", bad, text);
        assert!(text.contains(says) && text.contains("nothing was written"), "{}: {}", bad, text);
        // a link that may carry a secret is never said back
        assert!(!text.contains("hunter2") && !text.contains("GHSAT"), "{}", text);
    }
    let (text, error) = a.call("propose_patch", op("https://github.com/brightline-demo/client-files/blob/main/clients/juniper-bakery/2026-12-12-signed-scope.pdf"));
    assert!(!error && text.contains("queued"), "{}", text);
}

#[test]
fn an_agent_suggests_a_place_for_files_with_add_source() {
    let t = Tmp::new("add-source");
    let mut a = Agent::start_with(&t.space(), &["--allow-edit"]);
    let (text, error) = a.call("propose_patch", json!({ "op": "add_source", "connection": "scans", "kind": "gcs", "description": "Scanned contracts.", "holds": "references", "url": "https://console.cloud.google.com/storage/browser/brightline-scans", "save_to": "contracts/<client>/", "reason": "Dana keeps scans there." }));
    assert!(!error, "{}", text);
    let y = fs::read_to_string(t.space().join("sources/scans.yaml")).unwrap();
    assert!(y.contains("holds: references") && y.contains("save_to: contracts/<client>/") && !y.contains("default"), "{}", y);
    // holds is one word, and the address an https one with nothing in it that signs you in
    for (bad, says) in [(json!({ "holds": "rows" }), "one word"), (json!({ "holds": "references", "url": "http://files.example/x" }), "https://"), (json!({ "holds": "references", "url": "https://files.example/x?sig=abc" }), "signature"), (json!({ "save_to": "x/" }), "holds"), (json!({ "holds": "references", "default": "yes" }), "true or false")] {
        let mut op = json!({ "op": "add_source", "connection": "more", "kind": "s3", "reason": "x" });
        for (k, v) in bad.as_object().unwrap() {
            op[k] = v.clone();
        }
        let (text, error) = a.call("propose_patch", op);
        assert!(error && text.contains(says), "{}: {}", bad, text);
    }
}

#[test]
fn a_place_for_files_not_shaped_right_is_w174() {
    let t = Tmp::new("w174");
    t.put("sources/call_notes.yaml", "connection: call_notes\nkind: google_drive\nholds: references\nurl: http://drive.example/folder\ndefault: true\n");
    t.put("sources/old.yaml", "connection: old\nkind: s3\nholds: rows\n");
    t.put("types/brand.yaml", "entity: Brand\narea: Clients\ndescription: A brand a client brings.\nproperties:\n  brand_id: { type: string, key: true, description: The brand's short name. }\nsource:\n  connection: client_files\n  table: brands\n");
    let (out, ok) = lorefile(&["validate", "-d", t.space().to_str().unwrap(), "--no-examples", "--json"]);
    assert!(ok, "{}", out);
    let j = json_of(&out);
    let w174: Vec<String> = j["diagnostics"].as_array().or(j.as_array()).into_iter().flatten().filter(|d| d["code"] == "W174").map(|d| d["message"].as_str().unwrap_or("").to_string()).collect();
    for words in ["its `url` is not an https://", "`holds: rows`", "2 places for files say `default: true`", "Brand is bound to `client_files`, a place for files"] {
        assert!(w174.iter().any(|m| m.contains(words)), "W174 says {:?}: {:#?}", words, w174);
    }
    // a place for files is never read for rows, even with a file there named as the binding's table
    t.put("brands.csv", "brand_id\nnorth-loaf\n");
    let (out, _) = lorefile(&["instances", "-d", t.space().to_str().unwrap(), "Brand", "--no-examples"]);
    assert!(!out.contains("north-loaf"), "{}", out);
}

/// The review of a waiting suggestion that links a file: "adds 1 reference", the link and its place.
#[test]
#[cfg(unix)]
fn a_review_says_it_adds_a_reference() {
    let t = Tmp::new("review");
    let mut a = Agent::start(&t.space());
    let text = a.tool("propose_patch", json!({ "op": "add_decision", "kind": "entity", "name": "OnboardingStep", "reason": "Dana sent the signed scope; I saved it in client_files with my GitHub connector.", "decided": { "by": "Dana Reyes", "at": "2026-12-12", "statement": "The scope step comes before any account access.", "source": { "kind": "file", "ref": "clients/juniper-bakery/2026-12-12-signed-scope.pdf", "link": "https://github.com/brightline-demo/client-files/blob/main/clients/juniper-bakery/2026-12-12-signed-scope.pdf" } } }));
    let id = json_of(&text)["queued"].as_str().expect("queued").to_string();
    drop(a);
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let mut child: Child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", t.space().to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--no-auth", "--no-history"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let get = |path: &str| -> Json {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        write!(s, "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", path, port).unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).unwrap();
        let text = String::from_utf8_lossy(&buf).to_string();
        let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        // a chunked answer: the JSON is between the first chunk size and the last
        let body = if text.to_ascii_lowercase().contains("transfer-encoding: chunked") { body.split_once("\r\n").map(|(_, b)| b).unwrap_or("").rsplit_once("\r\n0\r\n").map(|(b, _)| b).unwrap_or("") } else { body };
        serde_json::from_str(body.trim()).unwrap_or_else(|e| panic!("{}: {}", e, text))
    };
    let r = get(&format!("/s/brightline/api/proposals/{}/review", id));
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(r["references"]["count"], 1, "{}", r);
    assert_eq!(r["references"]["words"], "adds 1 reference");
    let item = &r["references"]["items"][0];
    assert_eq!(item["name"], "2026-12-12-signed-scope.pdf");
    assert_eq!(item["store"], "client_files");
    assert!(r["references"]["note"].as_str().unwrap().contains("never opens it"), "{}", r["references"]);
    assert_eq!(r["headline"], "An agent wants to link a file to Onboarding step", "{}", r["headline"]);
}

/// The page's References lines, run in node: an https link opens in a new tab with no opener and no
/// referrer, a `javascript:` link (from a file written by hand) is never a link, and the line says
/// where the file is kept. Nothing is fetched or previewed: no image, frame or object.
#[test]
fn the_page_draws_a_reference_as_a_link_it_never_opens() {
    const PAGE: &str = include_str!("../src/ui/index.html");
    let a = PAGE.find("// references (0.4.17)").expect("the References code");
    let b = a + PAGE[a..].find("// who decided a definition").expect("Decided follows");
    let code = &PAGE[a..b];
    for never in ["<img", "<iframe", "<object", "fetch(", "src="] {
        assert!(!code.contains(never), "the References code never loads a file: {}", never);
    }
    let has_node = Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed for the page's References check, and CI has it");
        return;
    }
    let stubs = r#"
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const shortDate = (at) => at;
const O = { file_stores: [{ connection: 'client_files' }] };
"#;
    let body = format!(
        r#"
const good = refsSection({{ name: 'Client', references: [{{ name: 'kickoff.png', kind: 'file', link: '{}', store: 'client_files', store_words: 'client_files (a GitHub repo)', by: 'Dana Reyes', at: '2026-12-10', on: 'entity', about: 'Client', statement: 'Onboarding starts with a kickoff call.' }}] }});
const bad = refLine({{ name: 'x.png', kind: 'file', link: 'javascript:alert(1)', store_words: 'file (no link)', by: 'Dana Reyes' }});
const none = refsSection({{ name: 'Client', references: [] }});
console.log(JSON.stringify({{ good, bad, none }}));
"#,
        SCREENSHOT
    );
    let out = Command::new("node").arg("-e").arg(format!("{}\n{}\n{}", stubs, code, body)).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j: Json = serde_json::from_slice(&out.stdout).unwrap();
    let good = j["good"].as_str().unwrap();
    assert!(good.contains(&format!("href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"", SCREENSHOT)), "{}", good);
    assert!(good.contains("References") && good.contains("in client_files (a GitHub repo) · added by Dana Reyes") && good.contains("Kept in your storage, not in Lorefile"), "{}", good);
    let bad = j["bad"].as_str().unwrap();
    assert!(!bad.contains("href") && !bad.contains("javascript:"), "{}", bad);
    assert!(j["none"].as_str().unwrap().contains("None yet") && j["none"].as_str().unwrap().contains("client_files"), "{}", j["none"]);
}
