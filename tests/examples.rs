//! Examples on request, through the real binary: the list, `examples add` by name from a server on
//! this machine and from a file with no network, the checksum refusing a changed file, archives
//! that reach outside their folder or hold links, never overwriting, bare `lorefile` off a
//! terminal, and the page's `/api/examples` with its New space list.
//!
//! The list compiled into the binary offers nothing until the examples repository has a release,
//! so the tests that fetch give a debug build its own list (`LOREFILE_TEST_EXAMPLES_LOCK`, a door a
//! release build does not have) and a mirror on 127.0.0.1 (`LOREFILE_DOWNLOAD_URL`). Ports 7760–7769.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-ex-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn said(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

const ONTOLOGY: &str = "name: tiny\nformat: 5\nversion: 0.1.0\ndescription: A tiny example for the tests.\nareas:\n  - name: Core\n    description: Everything.\n    entities: [Thing]\n";
const THING: &str = "entities:\n  - entity: Thing\n    description: One thing.\n    properties:\n      id: { type: string, key: true, description: \"The thing's id\" }\n";

type Item<'a> = (&'a str, tar::EntryType, &'a str, &'a [u8]);

/// A .tar.gz with raw headers, so it can hold what a hostile file would: `..`, absolute names, links.
fn archive(path: &Path, entries: &[Item]) -> (Vec<u8>, String) {
    let mut b = tar::Builder::new(Vec::new());
    for (name, kind, link, body) in entries {
        let mut h = tar::Header::new_old();
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        h.set_entry_type(*kind);
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append(&h, *body).unwrap();
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&b.into_inner().unwrap()).unwrap();
    let bytes = gz.finish().unwrap();
    std::fs::write(path, &bytes).unwrap();
    let sha = Sha256::digest(&bytes).iter().map(|b| format!("{:02x}", b)).collect();
    (bytes, sha)
}

fn tiny(path: &Path) -> (Vec<u8>, String) {
    use tar::EntryType::{Directory as D, Regular as F};
    archive(path, &[("tiny/", D, "", b""), ("tiny/ontology.yaml", F, "", ONTOLOGY.as_bytes()), ("tiny/types/thing.yaml", F, "", THING.as_bytes())])
}

/// A list for a debug build: `tiny`, plus `dotdot` and `links`, whose checksums match archives that
/// try to escape, so the unpacker (not the checksum) is what stops them.
struct Fixture {
    dir: PathBuf,
    lock: PathBuf,
    tiny: PathBuf,
    tiny_bytes: Vec<u8>,
    dotdot: PathBuf,
    links: PathBuf,
}

const TINY_FILE: &str = "lorefile-example-tiny-0.0.1.tar.gz";

fn fixture(tag: &str) -> Fixture {
    use tar::EntryType::{Regular as F, Symlink};
    let dir = scratch(tag);
    let tiny_path = dir.join(TINY_FILE);
    let (tiny_bytes, tiny_sha) = tiny(&tiny_path);
    let dotdot = dir.join("lorefile-example-dotdot-0.0.1.tar.gz");
    let (_, dotdot_sha) = archive(&dotdot, &[("dotdot/ontology.yaml", F, "", ONTOLOGY.as_bytes()), ("dotdot/../../escaped.yaml", F, "", b"name: escaped\n")]);
    let links = dir.join("lorefile-example-links-0.0.1.tar.gz");
    let (_, links_sha) = archive(&links, &[("links/ontology.yaml", F, "", ONTOLOGY.as_bytes()), ("links/types", Symlink, "/tmp", b""), ("links/types/escaped.yaml", F, "", b"x")]);
    let entry = |id: &str, file: &str, sha: &str, bytes: usize| {
        format!("  - id: {id}\n    title: {id} (a test example)\n    description: For the tests.\n    entities: 1\n    areas: 1\n    bytes: {bytes}\n    url: https://example.invalid/releases/{file}\n    sha256: {sha}\n")
    };
    let text = format!(
        "repository: https://example.invalid/examples\ncommit: ~\nexamples:\n{}{}{}  - id: later\n    title: Not published\n    entities: 9\n    bytes: 10\n    url: https://example.invalid/releases/later.tar.gz\n",
        entry("tiny", TINY_FILE, &tiny_sha, tiny_bytes.len()),
        entry("dotdot", "lorefile-example-dotdot-0.0.1.tar.gz", &dotdot_sha, 1000),
        entry("links", "lorefile-example-links-0.0.1.tar.gz", &links_sha, 1000),
    );
    let lock = dir.join("examples.lock");
    std::fs::write(&lock, text).unwrap();
    Fixture { dir, lock, tiny: tiny_path, tiny_bytes, dotdot, links }
}

impl Fixture {
    /// The binary with this list, a cache of its own and a mirror (nothing listens on 7769).
    fn run(&self, cache: &str, mirror_port: u16, args: &[&str], dir: &Path) -> Output {
        bin()
            .args(args)
            .arg("--dir")
            .arg(dir)
            .env("LOREFILE_TEST_EXAMPLES_LOCK", &self.lock)
            .env("LOREFILE_DOWNLOAD_URL", format!("http://127.0.0.1:{}", mirror_port))
            .env("XDG_CACHE_HOME", self.dir.join(cache))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

/// A file server on 127.0.0.1 that answers every request with `body` and remembers the request
/// lines. Stopped when dropped.
struct Files {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn files(port: u16, body: Vec<u8>) -> Files {
    let l = TcpListener::bind(("127.0.0.1", port)).expect("test port free");
    l.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (s2, seen2) = (stop.clone(), seen.clone());
    let thread = std::thread::spawn(move || {
        while !s2.load(Ordering::Relaxed) {
            match l.accept() {
                Ok((mut s, _)) => {
                    s.set_nonblocking(false).unwrap();
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).unwrap_or(0);
                    seen2.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string());
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = s.write_all(&body);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
    Files { stop, seen, thread: Some(thread) }
}

impl Drop for Files {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Server {
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(f: &Fixture, dir: &Path, port: u16, mirror_port: u16, cache: &str, extra: &[&str]) -> Server {
    let child = bin()
        .args(["serve", "--port", &port.to_string(), "--no-auth"])
        .args(extra)
        .arg("--dir")
        .arg(dir)
        .env("LOREFILE_TEST_EXAMPLES_LOCK", &f.lock)
        .env("LOREFILE_DOWNLOAD_URL", format!("http://127.0.0.1:{}", mirror_port))
        .env("XDG_CACHE_HOME", f.dir.join(cache))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server { child }
}

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, serde_json::Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = out.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    (status, serde_json::from_str(body).unwrap_or(serde_json::Value::Null))
}

/// Every file under `dir`, relative, sorted.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                out.push(p.strip_prefix(base).unwrap().display().to_string());
                if p.is_dir() && !p.is_symlink() {
                    walk(base, &p, out);
                }
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn the_built_in_list_offers_nothing_to_download_yet_and_listing_writes_nothing() {
    let d = scratch("list");
    let cache = scratch("list-cache");
    let o = bin().arg("examples").current_dir(&d).env("XDG_CACHE_HOME", &cache).stdin(Stdio::null()).output().unwrap();
    let text = said(&o);
    assert!(o.status.success(), "{}", text);
    assert!(text.contains("@ecommerce") && text.contains("12 entities"), "the built-in examples with their counts: {}", text);
    assert!(text.contains("No large examples to download"), "{}", text);
    assert!(tree(&d).is_empty(), "listing writes nothing here: {:?}", tree(&d));
    // the counts come from the examples compiled in this user's cache, never a shared temporary folder
    assert!(cache.join("lorefile").join(env!("CARGO_PKG_VERSION")).join("built-in/ecommerce/ontology.yaml").is_file());
}

#[test]
fn a_file_that_is_not_in_the_list_is_refused_and_nothing_is_written() {
    let d = scratch("unknown");
    let spaces = d.join("spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    let (_, _) = tiny(&d.join("lorefile-example-airport-0.3.0.tar.gz"));
    let o = bin().args(["examples", "add"]).arg(d.join("lorefile-example-airport-0.3.0.tar.gz")).arg("--dir").arg(&spaces).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(said(&o).contains("is not one of the examples this Lorefile knows") && said(&o).contains("Nothing was written"), "{}", said(&o));
    assert!(tree(&spaces).is_empty(), "{:?}", tree(&spaces));
}

#[test]
fn bare_lorefile_off_a_terminal_prints_the_help_and_makes_nothing() {
    let d = scratch("bare");
    let o = bin().current_dir(&d).stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "as before: help and exit 2");
    assert!(String::from_utf8_lossy(&o.stderr).contains("Usage: lorefile [OPTIONS] <COMMAND>"), "{}", said(&o));
    assert!(!said(&o).contains("No space here yet"), "no question for a script or an agent");
    assert!(tree(&d).is_empty(), "{:?}", tree(&d));
}

#[test]
fn add_by_name_fetches_from_the_mirror_checks_it_and_adds_a_read_only_space() {
    if !cfg!(debug_assertions) {
        return; // the test list is a debug build's door only
    }
    let f = fixture("byname");
    let spaces = f.dir.join("spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    let mirror = files(7760, f.tiny_bytes.clone());
    let o = f.run("cache", 7760, &["examples", "add", "tiny"], &spaces);
    assert!(o.status.success(), "{}", said(&o));
    let text = said(&o);
    assert!(text.contains(&format!("Downloading {}", TINY_FILE)) && text.contains("checked") && text.contains("unpacked"), "{}", text);
    assert_eq!(mirror.seen.lock().unwrap().clone(), vec![format!("GET /{} HTTP/1.1", TINY_FILE)], "the file name from the list, at the mirror");
    let added = spaces.join(".lorefile/examples/tiny");
    assert!(added.join("types/thing.yaml").is_file() && added.join(".lorefile-example").is_file());
    assert!(f.dir.join("cache/lorefile").read_dir().is_ok(), "the download is kept in the cache");
    drop(mirror);

    // listed, and the read commands see it as @tiny
    let o = f.run("cache", 7769, &["examples"], &spaces);
    assert!(said(&o).contains("@tiny") && said(&o).contains("Added to"), "{}", said(&o));
    assert!(!said(&o).contains("later"), "an unpublished entry is never offered: {}", said(&o));
    let o = f.run("cache", 7769, &["describe", "Thing", "--space", "@tiny"], &spaces);
    assert!(o.status.success() && said(&o).contains("# Thing"), "{}", said(&o));

    // again: the same file is already there; nothing is fetched (nobody listens on 7769)
    let o = f.run("cache", 7769, &["examples", "add", "tiny"], &spaces);
    assert!(o.status.success() && said(&o).contains("already"), "{}", said(&o));

    // a space of one's own, renamed, with no marker; never onto a folder that exists
    let o = f.run("cache", 7769, &["examples", "add", "tiny", "--copy-to"], &spaces);
    assert!(!o.status.success(), "--copy-to needs a folder");
    let mine = spaces.join("my-tiny");
    let o = bin().args(["examples", "add", "tiny", "--copy-to"]).arg(&mine).arg("--dir").arg(&spaces).env("LOREFILE_TEST_EXAMPLES_LOCK", &f.lock).env("LOREFILE_DOWNLOAD_URL", "http://127.0.0.1:7769").env("XDG_CACHE_HOME", f.dir.join("cache")).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success(), "{}", said(&o));
    assert!(std::fs::read_to_string(mine.join("ontology.yaml")).unwrap().starts_with("name: my-tiny\n"));
    assert!(!mine.join(".lorefile-example").exists());
    let before = tree(&mine);
    let o = bin().args(["examples", "add", "tiny", "--copy-to"]).arg(&mine).arg("--dir").arg(&spaces).env("LOREFILE_TEST_EXAMPLES_LOCK", &f.lock).env("XDG_CACHE_HOME", f.dir.join("cache")).stdin(Stdio::null()).output().unwrap();
    assert!(!o.status.success() && said(&o).contains("already exists"), "{}", said(&o));
    assert_eq!(tree(&mine), before, "nothing was changed");

    // remove takes the added example out; the download stays in the cache
    let o = f.run("cache", 7769, &["examples", "remove", "tiny"], &spaces);
    assert!(o.status.success(), "{}", said(&o));
    assert!(!added.exists() && mine.is_dir());
    let o = f.run("cache", 7769, &["examples", "remove", "my-tiny"], &spaces);
    assert!(!o.status.success() && mine.is_dir(), "a space of yours is never removed by `examples remove`");
}

#[test]
fn with_no_network_a_file_still_adds_and_a_changed_file_is_refused() {
    if !cfg!(debug_assertions) {
        return;
    }
    let f = fixture("offline");
    let spaces = f.dir.join("spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    // no network: nothing listens on 7769
    let o = f.run("cache", 7769, &["examples", "add", "tiny"], &spaces);
    assert!(!o.status.success());
    assert!(said(&o).contains("could not reach") && said(&o).contains(&format!("lorefile examples add ./{}", TINY_FILE)), "{}", said(&o));
    assert!(!spaces.join(".lorefile/examples/tiny").exists());

    // one byte changed: refused, whatever the file is called, and nothing is written
    let mut changed = f.tiny_bytes.clone();
    let at = changed.len() / 2;
    changed[at] ^= 0x01;
    let bad = f.dir.join("bad").join(TINY_FILE);
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(&bad, &changed).unwrap();
    let o = f.run("cache", 7769, &["examples", "add", bad.to_str().unwrap()], &spaces);
    assert!(!o.status.success() && said(&o).contains("not one of the examples"), "{}", said(&o));
    assert!(!spaces.join(".lorefile/examples/tiny").exists());

    // the file someone handed over: added with no network
    let o = f.run("cache", 7769, &["examples", "add", f.tiny.to_str().unwrap()], &spaces);
    assert!(o.status.success(), "{}", said(&o));
    assert!(spaces.join(".lorefile/examples/tiny/types/thing.yaml").is_file());
}

#[test]
fn a_mirror_that_sends_other_bytes_is_refused_and_nothing_is_kept() {
    if !cfg!(debug_assertions) {
        return;
    }
    let f = fixture("tampered");
    let spaces = f.dir.join("spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    let mut evil = f.tiny_bytes.clone();
    evil[20] ^= 0xff;
    let mirror = files(7761, evil);
    let o = f.run("cache", 7761, &["examples", "add", "tiny"], &spaces);
    drop(mirror);
    assert!(!o.status.success());
    assert!(said(&o).contains("is not the one this Lorefile expects") && said(&o).contains("Nothing was written"), "{}", said(&o));
    assert!(!spaces.join(".lorefile/examples/tiny").exists());
    let cache = f.dir.join("cache/lorefile").join(env!("CARGO_PKG_VERSION")).join("examples");
    assert!(tree(&cache).is_empty(), "no file is kept in the cache: {:?}", tree(&cache));
}

#[test]
fn archives_that_reach_outside_their_folder_or_hold_links_are_refused_even_with_a_matching_checksum() {
    if !cfg!(debug_assertions) {
        return;
    }
    let f = fixture("escape");
    let spaces = f.dir.join("deep/er/spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    for (file, why) in [(&f.dotdot, ".."), (&f.links, "symlink")] {
        let o = f.run("cache", 7769, &["examples", "add", file.to_str().unwrap()], &spaces);
        assert!(!o.status.success(), "{}", said(&o));
        assert!(said(&o).contains("is refused") && said(&o).contains(why), "{}", said(&o));
    }
    assert!(!f.dir.join("deep/escaped.yaml").exists() && !f.dir.join("deep/er/escaped.yaml").exists() && !Path::new("/tmp/escaped.yaml").exists());
    let ex = spaces.join(".lorefile/examples");
    assert!(tree(&ex).is_empty(), "no folder is left behind: {:?}", tree(&ex));

    // a folder someone made where the example would go is never overwritten
    std::fs::create_dir_all(ex.join("tiny")).unwrap();
    std::fs::write(ex.join("tiny/notes.txt"), "mine").unwrap();
    let o = f.run("cache", 7769, &["examples", "add", f.tiny.to_str().unwrap()], &spaces);
    assert!(!o.status.success() && said(&o).contains("in the way"), "{}", said(&o));
    assert_eq!(tree(&ex.join("tiny")), vec!["notes.txt".to_string()]);
}

#[test]
fn the_page_lists_what_can_be_downloaded_and_adds_one_by_id_only() {
    if !cfg!(debug_assertions) {
        return;
    }
    let f = fixture("page");
    let spaces = f.dir.join("spaces");
    std::fs::create_dir_all(&spaces).unwrap();
    let mirror = files(7763, f.tiny_bytes.clone());
    let srv = serve(&f, &spaces, 7762, 7763, "cache", &["--allow-edit"]);
    let origin = "http://127.0.0.1:7762".to_string();
    let w = [("Content-Type", "application/json"), ("X-Lorefile", "write"), ("Origin", origin.as_str())];

    let (status, sp) = http(7762, "GET", "/api/spaces", &[], "");
    assert_eq!(status, 200);
    let ex = sp["examples"].as_array().unwrap();
    let ids: Vec<&str> = ex.iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["tiny", "dotdot", "links"], "published entries only: {}", sp["examples"]);
    assert_eq!(ex[0]["state"], "available");
    assert!(sp["spaces"].as_array().unwrap().iter().all(|s| s["id"] != "@tiny"));
    let (_, list) = http(7762, "GET", "/api/examples", &[], "");
    assert_eq!(list["examples"], sp["examples"]);

    // a write needs the page's header; an id the list does not have is refused
    let (status, _) = http(7762, "POST", "/api/examples/add", &[("Content-Type", "application/json")], r#"{"id":"tiny"}"#);
    assert_eq!(status, 403);
    let (status, _) = http(7762, "POST", "/api/examples/add", &w, r#"{"id":"later"}"#);
    assert_eq!(status, 400, "an unpublished entry is not fetched");
    let (status, _) = http(7762, "POST", "/api/examples/add", &w, r#"{"id":"nope"}"#);
    assert_eq!(status, 404);
    assert!(mirror.seen.lock().unwrap().is_empty(), "nothing was fetched so far");

    // the address comes from the list: a url in the body is never read
    let (status, r) = http(7762, "POST", "/api/examples/add", &w, r#"{"id":"tiny","url":"http://127.0.0.1:7769/evil.tar.gz","sha256":"00"}"#);
    assert_eq!(status, 200, "{}", r);
    assert_eq!(mirror.seen.lock().unwrap().clone(), vec![format!("GET /{} HTTP/1.1", TINY_FILE)]);
    assert_eq!(r["space"]["id"], "@tiny");
    let tiny_line = r["spaces"]["spaces"].as_array().unwrap().iter().find(|s| s["id"] == "@tiny").cloned().unwrap();
    assert_eq!((tiny_line["downloaded"].as_bool(), tiny_line["builtin"].as_bool(), tiny_line["types"].as_u64()), (Some(true), Some(true), Some(1)), "{}", tiny_line);
    assert_eq!(r["spaces"]["examples"][0]["state"], "downloaded");

    // read-only, like every example
    let (status, s) = http(7762, "GET", "/s/%40tiny/api/summary", &[], "");
    assert_eq!(status, 200);
    assert!(s.to_string().contains("Thing"));
    let edit = serde_json::json!({ "file": "glossary.yaml", "content": "terms: []\n" }).to_string();
    let (status, r) = http(7762, "POST", "/s/%40tiny/api/edit", &w, &edit);
    assert_eq!(status, 403, "a downloaded example takes no writes: {}", r);
    assert!(!spaces.join(".lorefile/examples/tiny/glossary.yaml").exists());

    // today's create-from-example flow, for a shipped example and for the downloaded one
    for (name, from) in [("Shop", "@ecommerce"), ("My tiny", "@tiny")] {
        let body = serde_json::json!({ "name": name, "from": from }).to_string();
        let (status, r) = http(7762, "POST", "/api/spaces", &w, &body);
        assert_eq!(status, 200, "{}: {}", from, r);
    }
    assert!(spaces.join("shop/ontology.yaml").is_file() && spaces.join("my-tiny/types/thing.yaml").is_file());
    drop(srv);
    drop(mirror);

    // a read-only server does not download; one with no network says so and names the file
    let srv = serve(&f, &f.dir.join("other"), 7764, 7769, "cache2", &[]);
    let (status, r) = http(7764, "POST", "/api/examples/add", &[("Content-Type", "application/json"), ("X-Lorefile", "write"), ("Origin", "http://127.0.0.1:7764")], r#"{"id":"tiny"}"#);
    assert_eq!(status, 403);
    assert!(r["error"].as_str().unwrap().contains("lorefile examples add tiny"), "{}", r);
    drop(srv);
    let srv = serve(&f, &f.dir.join("offline"), 7765, 7769, "cache3", &["--allow-edit"]);
    let (status, r) = http(7765, "POST", "/api/examples/add", &[("Content-Type", "application/json"), ("X-Lorefile", "write"), ("Origin", "http://127.0.0.1:7765")], r#"{"id":"tiny"}"#);
    assert_eq!(status, 503, "{}", r);
    assert_eq!(r["offline"], true);
    assert_eq!(r["command"], format!("lorefile examples add ./{}", TINY_FILE));
    drop(srv);
}
