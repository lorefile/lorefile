//! Nothing freezes the server (readiness build spec, work package 3). A request takes its space
//! out of the registry and works on it with no lock held, git included, and every read-only git
//! question has a time limit (the git-freeze notes, option B). A fake `git` on the server's PATH
//! hangs or dawdles on purpose; the real git answers everything else.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Which history backend the library runs in this test build (#54). These tests make the git
/// program hang on purpose; the built-in (`git-builtin`) starts no program, so they are the git
/// program's, and CI's `history` job runs them with `LOREFILE_HISTORY=shell`.
fn shell_history() -> bool {
    let shell = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell");
    !cfg!(feature = "git-builtin") || shell
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&name)); } else { fs::copy(e.path(), dst.join(&name)).unwrap(); }
    }
}

/// The git on this machine, by its full path, so the fake can hand everything else to it. `None`
/// when the program of that name doesn't answer `--version`: CI's history job puts one there that
/// answers nothing, and checks it was asked nothing else.
fn real_git() -> Option<String> {
    let out = Command::new("sh").args(["-c", "command -v git"]).output().ok()?;
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let answers = || Command::new(&p).arg("--version").output().is_ok_and(|o| o.status.success());
    (out.status.success() && p.starts_with('/') && answers()).then_some(p)
}

fn git(real: &str, dir: &Path, args: &[&str]) {
    let out = Command::new(real).arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-freeze-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// supply-chain, copied to `dir` and made its own repository with one commit.
fn repo_space(real: &str, dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain"), dir);
    git(real, dir, &["init", "-q"]);
    git(real, dir, &["add", "-A"]);
    git(real, dir, &["-c", "user.name=Dev", "-c", "user.email=dev@example.com", "commit", "-qm", "start"]);
}

/// A `git` that runs `rule` (a line of shell) first, then the real git; it goes first on the server's PATH.
fn fake_git(dir: &Path, real: &str, rule: &str) -> PathBuf {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let p = bin.join("git");
    fs::write(&p, format!("#!/bin/sh\n{}\nexec '{}' \"$@\"\n", rule, real)).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

struct Server {
    child: Child,
    port: u16,
    scratch: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // a fake git still sleeping holds nothing we need
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

fn serve(scratch: &Path, root: &Path, port: u16, fake: &Path, extra: &[&str], env: &[(&str, &str)]) -> Server {
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap_or_default());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    cmd.args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--allow-edit", "--no-auth", "--no-examples"])
        .args(extra)
        .env("PATH", path)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().unwrap();
    let srv = Server { child, port, scratch: scratch.to_path_buf() };
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    srv
}

/// One request: (status, body as JSON, seconds until the whole answer was in).
fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> (u16, Json, f64) {
    let t = Instant::now();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str(&format!("Content-Type: application/json\r\nX-Lorefile: write\r\nOrigin: http://127.0.0.1:{}\r\n", port));
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let secs = t.elapsed().as_secs_f64();
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)), secs)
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

/// An MCP tool call over HTTP: (the reply's text, whether it is an error, seconds).
fn tool(port: u16, at: &str, name: &str, args: Json) -> (String, bool, f64) {
    let (status, r, secs) = http(port, "POST", at, Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })));
    assert_eq!(status, 200, "{}", r);
    let text = r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    (text, r["result"]["isError"].as_bool().unwrap_or(false), secs)
}

fn add_term(term: &str) -> Json {
    json!({ "op": "add_term", "term": term, "means": "Supplier", "description": "What finance calls it." })
}

/// The freeze notes' test. git stops answering `rev-parse --show-toplevel`: the first summary
/// waits at most the 5 s limit and says history is unknown, a request sent meanwhile answers at
/// once, the next ones skip git for the back-off, a save that would commit is refused in words
/// with nothing written, and no second repository is started. Then git answers again and,
/// after the back-off (4 s here, 30 s in use), everything is back by itself.
#[test]
fn a_git_that_does_not_answer_freezes_nothing_and_history_reads_unknown() {
    if !shell_history() {
        return;
    }
    let Some(real) = real_git() else { return };
    let dir = scratch("silent");
    // a project repository holding the folder of spaces: `brand` has its own repository,
    // `nested` lives in the project's (where "no answer" read as "no repository" would start a second one)
    let outer = dir.join("project");
    fs::create_dir_all(&outer).unwrap();
    git(&real, &outer, &["init", "-q"]);
    fs::write(outer.join("README.md"), "a project\n").unwrap();
    git(&real, &outer, &["add", "-A"]);
    git(&real, &outer, &["-c", "user.name=Dev", "-c", "user.email=dev@example.com", "commit", "-qm", "project"]);
    let root = outer.join("spaces");
    let brand = root.join("brand");
    repo_space(&real, &brand);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain"), &root.join("nested"));
    let flag = dir.join("hang");
    fs::write(&flag, "").unwrap();
    let fake = fake_git(&dir, &real, &format!("case \" $* \" in *\" --show-toplevel \"*) [ -e '{}' ] && exec sleep 60;; esac", flag.display()));
    let srv = serve(&dir, &root, 7601, &fake, &[], &[("LOREFILE_GIT_RETRY", "4")]);
    let port = srv.port;

    // the page opens brand: its summary asks git, which does not answer
    let first = std::thread::spawn(move || http(port, "GET", "/s/brand/api/summary", None));
    std::thread::sleep(Duration::from_millis(400));
    let (status, hits, secs) = http(port, "GET", "/s/brand/api/search?q=supplier", None);
    assert_eq!(status, 200, "{}", hits);
    assert!(secs < 0.5, "a search sent meanwhile answers at once, not after git: {:.3} s", secs);
    let (status, _, secs) = http(port, "GET", "/api/spaces", None);
    assert!(status == 200 && secs < 1.0, "the picker answers meanwhile too: {} after {:.3} s", status, secs);
    let (status, summary, secs) = first.join().unwrap();
    assert_eq!(status, 200, "{}", summary);
    assert!((4.5..7.0).contains(&secs), "the first summary waits the 5 s limit, no more: {:.3} s", secs);
    assert_eq!(summary["history"], "unknown (git did not answer)");
    assert!(summary["git"].is_null() && summary["commit_edits"] == false, "nothing said about a repository git did not describe: {}", summary["git"]);

    // within the back-off, git is not asked: no wait, the same answer
    let (_, again, secs) = http(port, "GET", "/s/brand/api/summary", None);
    assert!(secs < 2.0, "the next summary skips git: {:.3} s", secs);
    assert_eq!(again["history"], "unknown (git did not answer)");
    let (_, info, _) = http(port, "GET", "/s/brand/api/git", None);
    assert!(info["history"] == "unknown (git did not answer)" && info["unknown"] == true && info["commits"] == 0, "{}", info);

    // a save that would be committed is refused up front, in words, and nothing is written
    let glossary = fs::read_to_string(brand.join("glossary.yaml")).unwrap();
    let (status, refused, secs) = http(port, "POST", "/s/brand/api/patch", Some(&add_term("seller")));
    assert_eq!(status, 400, "{}", refused);
    assert!(secs < 2.0, "refused at once: {:.3} s", secs);
    assert_eq!(refused["error"], "git did not answer within 5 seconds, so nothing was changed. Try again in a moment.");
    assert_eq!(fs::read_to_string(brand.join("glossary.yaml")).unwrap(), glossary, "nothing was written");
    // an agent hears the same, and its summary says history is unknown
    let (text, error, _) = tool(port, "/s/brand/mcp", "propose_patch", add_term("provider"));
    assert!(error && text.contains("git did not answer"), "{}", text);
    let (text, _, _) = tool(port, "/s/brand/mcp", "summary", json!({}));
    assert!(text.contains("History: unknown right now"), "{}", text.lines().last().unwrap_or(""));
    assert_eq!(fs::read_to_string(brand.join("glossary.yaml")).unwrap(), glossary);

    // never a second repository: Start history on `nested`, and a new space, while git is silent
    let init = std::thread::spawn(move || http(port, "POST", "/s/nested/api/git/init", Some(&json!({}))));
    let (status, created, _) = http(port, "POST", "/api/spaces", Some(&json!({ "name": "fresh", "from": "blank" })));
    assert_eq!(status, 200, "{}", created);
    assert_eq!(created["history"], "unknown (git did not answer)");
    assert!(!root.join("fresh/.git").exists(), "no repository started inside the project's");
    let (status, init, _) = init.join().unwrap();
    assert_eq!(status, 400, "{}", init);
    assert!(init["error"].as_str().unwrap_or("").starts_with("git did not answer"), "{}", init);
    assert!(!root.join("nested/.git").exists(), "no second repository inside the project's");

    // git answers again: after the back-off it is asked once more, and everything is back
    fs::remove_file(&flag).unwrap();
    std::thread::sleep(Duration::from_millis(4200));
    let (_, back, secs) = http(port, "GET", "/s/brand/api/summary", None);
    assert_eq!(back["history"], "on", "{}", back["history"]);
    assert!(secs < 2.0, "{:.3} s", secs);
    let (status, saved, _) = http(port, "POST", "/s/brand/api/patch", Some(&add_term("seller")));
    assert!(status == 200 && saved["written"] == true && saved["commit"].is_string(), "{}", saved);
    drop(srv);
}

/// With `--no-commit-edits` a save needs no git, so it goes through while git is silent.
#[test]
fn with_no_commit_edits_saves_go_through_while_git_does_not_answer() {
    if !shell_history() {
        return;
    }
    let Some(real) = real_git() else { return };
    let dir = scratch("nocommit");
    let space = dir.join("brand");
    repo_space(&real, &space);
    let fake = fake_git(&dir, &real, "case \" $* \" in *\" --show-toplevel \"*) exec sleep 60;; esac");
    let srv = serve(&dir, &space, 7602, &fake, &["--no-commit-edits"], &[]);
    let (status, saved, _) = http(srv.port, "POST", "/api/patch", Some(&add_term("seller")));
    assert_eq!(status, 200, "{}", saved);
    assert!(saved["written"] == true && saved.get("commit").is_none(), "{}", saved);
    assert!(fs::read_to_string(space.join("glossary.yaml")).unwrap().contains("seller"));
    drop(srv);
}

/// A request held for 5 s (a save whose commit takes that long) holds up nobody: another request
/// on the same space answers in under 100 ms, over HTTP and over MCP, while a second save waits
/// for the first, one writer per space, and lands after it. Every reader then sees both.
#[test]
fn a_request_held_for_five_seconds_holds_up_nobody_but_the_next_writer() {
    if !shell_history() {
        return;
    }
    let Some(real) = real_git() else { return };
    let dir = scratch("held");
    let space = dir.join("brand");
    repo_space(&real, &space);
    // the first commit takes 5 s (and takes the flag with it); later ones are quick
    let flag = dir.join("slow");
    fs::write(&flag, "").unwrap();
    let fake = fake_git(&dir, &real, &format!("case \" $* \" in *\" commit \"*) [ -e '{f}' ] && rm -f '{f}' && sleep 5;; esac", f = flag.display()));
    let srv = serve(&dir, &space, 7603, &fake, &[], &[]);
    let port = srv.port;
    let t0 = Instant::now();
    let held = std::thread::spawn(move || {
        let r = http(port, "POST", "/api/patch", Some(&add_term("seller")));
        (r, Instant::now())
    });
    // wait until that save is in its commit
    while flag.exists() && t0.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!flag.exists(), "the save reached its commit");
    let second = std::thread::spawn(move || {
        let r = http(port, "POST", "/api/patch", Some(&json!({ "op": "set_type_description", "type": "Supplier", "text": "A company we buy parts from." })));
        (r, Instant::now())
    });
    std::thread::sleep(Duration::from_millis(200));
    let (status, hits, secs) = http(port, "GET", "/api/search?q=supplier", None);
    assert_eq!(status, 200, "{}", hits);
    // The save holds the space for 5 s. A search that answers well inside that did not wait
    // for it: 1 s proves it on a busy machine too (debug build, high load gave 0.1-0.3 s).
    // How fast a search is stays guarded by the scale suite's 0.1 s budget, in release.
    assert!(secs < 1.0, "a search on the same space while a save is held: {:.3} s", secs);
    let (text, error, secs) = tool(port, "/mcp", "search", json!({ "query": "supplier" }));
    assert!(!error && text.contains("Supplier"), "{}", text);
    assert!(secs < 1.0, "an agent's search meanwhile: {:.3} s", secs);
    let (status, summary, secs) = http(port, "GET", "/api/summary", None);
    assert!(status == 200 && secs < 1.0, "the page's summary meanwhile: {} after {:.3} s", status, secs);
    assert_eq!(summary["history"], "on");

    let ((status, first, secs), first_at) = held.join().unwrap();
    assert!(status == 200 && first["written"] == true && first["commit"].is_string(), "{}", first);
    assert!(secs >= 4.5, "the first save really was held: {:.3} s", secs);
    let ((status, next, _), next_at) = second.join().unwrap();
    assert!(status == 200 && next["written"] == true && next["commit"].is_string(), "{}", next);
    assert!(next_at >= first_at, "one writer per space: the second save landed after the first");
    let (_, seller, _) = http(port, "GET", "/api/describe?name=seller", None);
    assert!(seller.to_string().contains("Supplier"), "both saves are seen: {}", seller);
    let (_, supplier, _) = http(port, "GET", "/api/describe?name=Supplier", None);
    assert!(supplier.to_string().contains("buy parts from"), "{}", supplier);
    drop(srv);
}

/// Creating a space copies a folder, compiles it and starts its history (`git commit`): all of it
/// with no lock held. A commit held for 5 s holds up no other space: a search on another space,
/// over HTTP and over MCP, and the list of spaces answer meanwhile. The registry's lock was held
/// for the whole of it, so every space waited for the new one's first commit.
#[test]
fn creating_a_space_holds_up_no_other_space() {
    if !shell_history() {
        return;
    }
    let Some(real) = real_git() else { return };
    let dir = scratch("create");
    let root = dir.join("spaces");
    repo_space(&real, &root.join("brand"));
    // the first commit after the flag is written takes 5 s (and takes the flag with it)
    let flag = dir.join("slow");
    let fake = fake_git(&dir, &real, &format!("case \" $* \" in *\" commit \"*) [ -e '{f}' ] && rm -f '{f}' && sleep 5;; esac", f = flag.display()));
    let srv = serve(&dir, &root, 7604, &fake, &[], &[]);
    let port = srv.port;
    let (status, _, _) = http(port, "GET", "/s/brand/api/search?q=supplier", None);
    assert_eq!(status, 200, "brand is loaded before the space is created");
    fs::write(&flag, "").unwrap();
    let t0 = Instant::now();
    let create = std::thread::spawn(move || http(port, "POST", "/api/spaces", Some(&json!({ "name": "fresh", "from": "brand" }))));
    // wait until the new space is in its first commit
    while flag.exists() && t0.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!flag.exists(), "the new space reached its first commit");
    std::thread::sleep(Duration::from_millis(200));
    let (status, hits, secs) = http(port, "GET", "/s/brand/api/search?q=supplier", None);
    assert_eq!(status, 200, "{}", hits);
    assert!(secs < 1.0, "a search on another space while a space is created: {:.3} s", secs);
    let (text, error, secs) = tool(port, "/s/brand/mcp", "search", json!({ "query": "supplier" }));
    assert!(!error && text.contains("Supplier"), "{}", text);
    assert!(secs < 1.0, "an agent's search on another space meanwhile: {:.3} s", secs);
    let (status, _, secs) = http(port, "GET", "/api/spaces", None);
    assert!(status == 200 && secs < 1.0, "the list of spaces meanwhile: {} after {:.3} s", status, secs);
    let (status, created, secs) = create.join().unwrap();
    assert_eq!(status, 200, "{}", created);
    assert!(secs >= 4.5, "the creation really was held in its commit: {:.3} s", secs);
    assert_eq!(created["history"], "on", "{}", created);
    assert!(root.join("fresh/.git").exists() && root.join("fresh/ontology.yaml").exists());
    let (status, list, _) = http(port, "GET", "/api/spaces", None);
    assert!(status == 200 && list.to_string().contains("\"fresh\""), "{}", list);
    drop(srv);
}

/// Fix list 3, item 2 (#54): the Share card asks the git program where a Push really goes (`git
/// remote get-url --push`), and asks it with the read limit, as its other questions: a git that
/// stops answering that one question holds `GET /api/git` 5 seconds at most. On the built-in, whose
/// other questions start no program, the card shows the address as written, with no "sends to"
/// line. On the git program's history every question is that program's, and one it stopped
/// answering half way makes the card "unknown", as for any other (the test above).
#[test]
fn the_share_card_waits_the_read_limit_at_most_for_where_push_goes() {
    let Some(real) = real_git() else { return };
    let dir = scratch("pushurl");
    let space = dir.join("brand");
    repo_space(&real, &space);
    git(&real, &space, &["remote", "add", "origin", "https://example.invalid/sam/alpha.git"]);
    let asked = dir.join("asked");
    let fake = fake_git(&dir, &real, &format!("case \" $* \" in *\" get-url --push \"*) : > '{}'; exec sleep 60;; esac", asked.display()));
    let srv = serve(&dir, &space, 7607, &fake, &[], &[]);
    let (status, info, secs) = http(srv.port, "GET", "/api/git", None);
    assert_eq!(status, 200, "{}", info);
    assert!(info["sends_to"].is_null() && info["push_label"].is_null(), "nothing said about where git did not say: {}", info);
    if shell_history() {
        assert_eq!(info["history"], "unknown (git did not answer)", "{}", info);
    } else {
        assert_eq!(info["remote"], "https://example.invalid/sam/alpha.git", "the address as written: {}", info);
        assert_eq!(info["history"], "on", "{}", info);
    }
    // the built-in pushes when the test picks it (`LOREFILE_HISTORY=builtin`): then git is not asked
    let built_in_pushes = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "builtin");
    if built_in_pushes {
        assert!(!asked.exists() && secs < 2.0, "{:.3} s", secs);
    } else {
        assert!(asked.exists(), "the card asked the git program where Push goes");
        assert!((4.5..9.0).contains(&secs), "the card waited the 5 s limit, no more: {:.3} s", secs);
    }
    drop(srv);
}
