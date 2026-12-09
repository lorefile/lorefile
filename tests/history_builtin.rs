//! History with no git program (#54): a space's history started, a proposal accepted on its own
//! branch, and pushed to a folder, through the library and the command line, with the
//! built-in (`git-builtin`). CI runs this file with git gone from the machine. Under the git program
//! (`LOREFILE_HISTORY=shell`) the same steps run, and the hooks a commit runs are the git program's.
#![cfg(all(feature = "cli", feature = "git-builtin"))]

use lorefile::{Decider, PullOptions, PushOptions, Space};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("lorefile-history-builtin-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn builtin() -> bool {
    history_backend() == "builtin"
}

/// Which history backend the library runs in this test build (#54): the built-in with the
/// `git-builtin` feature, unless the test-only `test-history` build was told `LOREFILE_HISTORY=shell`.
fn history_backend() -> &'static str {
    let shell = cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell");
    if cfg!(feature = "git-builtin") && !shell { "builtin" } else { "shell" }
}


/// `lorefile init <dir>`: a starter space with its history started, by the command line.
fn started(s: &Scratch, name: &str) -> PathBuf {
    let dir = s.0.join(name);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("init").arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(dir.join(".git").is_dir(), "init starts the space's history: {}", String::from_utf8_lossy(&out.stdout));
    dir
}

/// An agent named `assistant` proposes `op` over `lorefile mcp` (stdio); the tool's answer.
fn agent_proposes(dir: &Path, op: serde_json::Value) -> String {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--no-examples", "--dir"]).arg(dir).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"assistant","version":"1"}}})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":op}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let last = String::from_utf8_lossy(&out.stdout).lines().last().unwrap_or("").to_string();
    serde_json::from_str::<serde_json::Value>(&last).ok().and_then(|j| j["result"]["content"][0]["text"].as_str().map(String::from)).unwrap_or(last)
}

/// A marker every hook of the folder would write, were it run.
fn plant_hooks(dir: &Path, mark: &Path) {
    let hooks = dir.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    for name in ["pre-commit", "post-commit", "commit-msg", "reference-transaction", "post-index-change", "pre-push", "post-merge", "post-checkout"] {
        let p = hooks.join(name);
        fs::write(&p, format!("#!/bin/sh\necho {} >> '{}'\n", name, mark.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

fn head_subject(dir: &Path) -> String {
    let r = git2::Repository::open(dir).unwrap();
    let c = r.head().unwrap().peel_to_commit().unwrap();
    c.summary().ok().flatten().unwrap_or("").to_string()
}

#[test]
fn history_proposals_accept_undo_and_push_work_with_no_git_program() {
    let s = Scratch::new("whole");
    let dir = started(&s, "lore");
    let mark = s.0.join("hooks-ran");
    plant_hooks(&dir, &mark);
    // an agent's proposal over MCP waits on its own branch, beside main
    let said = agent_proposes(&dir, json!({ "op": "add_term", "term": "patron", "means": "Customer", "description": "What Sam calls a customer.", "reason": "Sam says patron." }));
    assert!(said.contains("on its own branch proposals/"), "{}", said);
    let r = git2::Repository::open(&dir).unwrap();
    let branches: Vec<String> = r.references().unwrap().flatten().filter_map(|x| x.name().ok().map(String::from)).filter(|n| n.starts_with("refs/heads/proposals/")).collect();
    assert_eq!(branches.len(), 1, "{:?}", branches);
    let space = Space::load(&dir).unwrap();
    let waiting = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&waiting, &Decider::person("Sam")).unwrap();
    assert!(accepted.commit.is_some(), "{:?}", accepted);
    assert!(head_subject(&dir).starts_with("Accept"), "{}", head_subject(&dir));
    let merge = r.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(merge.parent_count(), 2, "Accept merges the proposal's branch");
    assert!(merge.author().name().unwrap_or("").contains("Sam"), "the merge is the person's who accepted: {:?}", merge.author().name());
    let proposed = r.find_commit(merge.parent_id(1).unwrap()).unwrap();
    assert!(proposed.author().name().unwrap_or("").contains("assistant"), "the branch is the agent's: {:?}", proposed.author().name());

    // Share to a bare repository in a folder: in this process, no git-receive-pack
    let shared = s.0.join("shared.git");
    git2::Repository::init_bare(&shared).unwrap();
    let space = Space::load(&dir).unwrap();
    space.set_share_address(&shared.to_string_lossy()).unwrap();
    assert_eq!(space.share_address().as_deref(), Some(shared.to_string_lossy().as_ref()));
    if builtin() {
        assert!(!mark.exists(), "the built-in ran a hook: {}", fs::read_to_string(&mark).unwrap_or_default());
    }
    let pushed = space.push(&PushOptions::new()).unwrap();
    assert!(pushed.starts_with("Pushed to"), "{}", pushed);
    // the space's activity line, as the page's Push writes one (the second review's item 5)
    assert_eq!(last_activity(&dir), (String::from("person via library"), pushed.clone()));
    let far = git2::Repository::open_bare(&shared).unwrap();
    assert_eq!(far.find_reference("refs/heads/main").unwrap().target(), Some(merge.id()), "the far copy has main");
    // with no git program here the built-in pushed too, and ran no hook
    if builtin() && !git_here() {
        assert!(!mark.exists(), "the built-in ran a hook: {}", fs::read_to_string(&mark).unwrap_or_default());
    }
}

/// 0.4.6 lane F: an Accept's merge commit is made of the texts themselves, so a file
/// `.gitattributes` sends through a git filter (git-crypt, Git LFS) would go into history in plain
/// text. It is refused before anything is written, whichever history answers, in the library as its
/// other refusals are: the file, main and the proposal stay as they were.
#[test]
fn accepting_a_filtered_file_is_refused_with_nothing_written() {
    let s = Scratch::new("filtered");
    let dir = started(&s, "lore");
    let said = agent_proposes(&dir, json!({ "op": "add_term", "term": "patron", "means": "Customer", "description": "What Sam calls a customer.", "reason": "Sam says patron." }));
    assert!(said.contains("on its own branch proposals/"), "{}", said);
    // then the glossary is sealed, as git-crypt seals a file
    fs::write(dir.join(".gitattributes"), "glossary.yaml filter=sealed diff=sealed\n").unwrap();
    commit_all(&dir, "Seal the glossary");
    let glossary = fs::read_to_string(dir.join("glossary.yaml")).unwrap();
    let space = Space::load(&dir).unwrap();
    let waiting = space.proposals().unwrap().remove(0);
    let why = if builtin() { "can't run" } else { "doesn't run on a draft, an Accept or a Publish" };
    match space.accept(&waiting, &Decider::person("Sam")) {
        Err(lorefile::Error::Refused { message }) => assert_eq!(message, format!("glossary.yaml is set to go through a git filter (`filter=sealed` in .gitattributes), which Lorefile {}, so it was not saved. Edit it outside Lorefile and commit it with git, or remove the filter for this file.", why)),
        other => panic!("{:?}", other),
    }
    assert_eq!(fs::read_to_string(dir.join("glossary.yaml")).unwrap(), glossary, "the file as it was");
    assert_eq!(head_subject(&dir), "Seal the glossary", "main as it was");
    assert_eq!(Space::load(&dir).unwrap().proposals().unwrap().len(), 1, "the proposal still waits");
}

/// A git program here (CI takes it away for this file).
fn git_here() -> bool {
    Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// A token is offered once to an https (here plain http on this computer) address, refused in
/// words when the far side says no, and written nowhere.
#[test]
fn a_wrong_token_is_refused_in_words_and_kept_nowhere() {
    use std::io::{Read, Write};
    let s = Scratch::new("token");
    let dir = started(&s, "lore");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // the far side: every request is told to sign in, and what it was sent is kept
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            if let Some(a) = req.lines().find(|l| l.to_ascii_lowercase().starts_with("authorization:")) {
                kept.lock().unwrap().push(a.to_string());
            }
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"lore\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let space = Space::load(&dir).unwrap();
    space.set_share_address(&format!("http://127.0.0.1:{}/sam/lore.git", port)).unwrap();
    let token = "not-the-right-token-1234";
    let err = space.push(&PushOptions::new().token(token)).unwrap_err().to_string();
    assert!(err.contains("did not accept the token"), "{}", err);
    assert!(!err.contains(token), "the refusal never prints the token: {}", err);
    let sent = seen.lock().unwrap().clone();
    assert!(sent.iter().any(|a| a.contains("Basic ")), "the token was offered as a sign-in: {:?}", sent);
    // nothing Lorefile keeps holds it
    for e in walk(&dir) {
        let text = fs::read(&e).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&text).contains(token), "{} holds the token", e.display());
    }
    // and the debug print of the options never shows it
    assert!(!format!("{:?}", PushOptions::new().token(token)).contains(token));
}

/// Every file under `dir`, `.git` and `.lorefile` included.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

/// `lorefile push --token-stdin` reads the token from stdin and never prints it.
#[test]
fn the_command_line_reads_a_token_from_stdin_and_never_prints_it() {
    use std::io::Write;
    let s = Scratch::new("cli");
    let dir = started(&s, "lore");
    let space = Space::load(&dir).unwrap();
    // an address nothing answers on: the push fails, and says so without the token
    space.set_share_address("http://127.0.0.1:9/sam/lore.git").unwrap();
    let token = "stdin-token-5678";
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["push", "--token-stdin", "--dir"]).arg(&dir).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(format!("{}\n", token).as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("could not reach 127.0.0.1"), "{}", said);
    assert!(!said.contains(token), "{}", said);
    // an empty stdin is refused before anything is sent
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["push", "--token-stdin", "--dir"]).arg(&dir).stdin(std::process::Stdio::null()).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("stdin was empty"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Engineer review 5, finding 3: a space kept among an app's files (`myapp/lore`, as the README's
/// example has it). The library's Share, Push and Pull leave the app's own repository alone, as
/// `Space::accept` does: it commits in the space's own history only.
#[test]
fn a_space_inside_an_apps_repository_is_not_shared_from_the_library() {
    let s = Scratch::new("app");
    // a starter space, moved without its history into an app's repository
    let made = started(&s, "made");
    fs::remove_dir_all(made.join(".git")).unwrap();
    let app = s.0.join("myapp");
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(app.join("src/main.txt"), "the app's code\n").unwrap();
    fs::rename(&made, app.join("lore")).unwrap();
    let r = git2::Repository::init(&app).unwrap();
    let mut index = r.index().unwrap();
    index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = r.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("App", "app@example.invalid").unwrap();
    r.commit(Some("HEAD"), &who, &who, "The app", &tree, &[]).unwrap();
    let origin = s.0.join("app-origin.git");
    git2::Repository::init_bare(&origin).unwrap();
    r.remote("origin", &origin.to_string_lossy()).unwrap();

    let space = Space::load(app.join("lore")).unwrap();
    assert_eq!(space.share_address(), None, "the app's address is not the space's");
    let err = space.set_share_address("https://example.invalid/elsewhere.git").unwrap_err().to_string();
    assert!(err.contains("lives inside the repository at"), "{}", err);
    assert_eq!(r.find_remote("origin").unwrap().url().unwrap(), origin.to_string_lossy(), "the app's origin is unchanged");
    let err = space.pull(&PullOptions::new()).unwrap_err().to_string();
    assert!(err.contains("lives inside the repository at"), "{}", err);
    let err = space.push(&PushOptions::new()).unwrap_err().to_string();
    assert!(err.contains("lives inside the repository at"), "{}", err);
    // and `lorefile push`, as `lorefile pull` already was (the second review's item 5)
    for cmd in ["push", "pull"] {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args([cmd, "--dir"]).arg(app.join("lore")).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("lives inside the repository at"), "{}: {}", cmd, String::from_utf8_lossy(&out.stderr));
    }
    assert!(git2::Repository::open_bare(&origin).unwrap().references().unwrap().next().is_none(), "nothing was pushed to the app's origin");
}

/// A private entity in a file Share pushes (#60's example).
const THERAPIST: &str = "entities:\n  - entity: Therapist\n    description: Who Sam sees on Thursdays.\n    private: true\n    properties:\n      therapist_id: { type: string, key: true }\n";

/// Every change in the folder as one commit, through libgit2 (no git program).
fn commit_all(dir: &Path, message: &str) {
    let r = git2::Repository::open(dir).unwrap();
    let mut index = r.index().unwrap();
    index.add_all(["*"], git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = r.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Sam", "sam@example.invalid").unwrap();
    let head = r.head().unwrap().peel_to_commit().unwrap();
    r.commit(Some("HEAD"), &who, &who, message, &tree, &[&head]).unwrap();
}

/// Put `rel` in git's index (hidden by `.gitignore` or not), or take it out and leave the file, and commit.
fn commit_one(dir: &Path, rel: &str, hold: bool) {
    let r = git2::Repository::open(dir).unwrap();
    let mut index = r.index().unwrap();
    if hold { index.add_path(Path::new(rel)).unwrap() } else { index.remove_path(Path::new(rel)).unwrap() }
    index.write().unwrap();
    let tree = r.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Sam", "sam@example.invalid").unwrap();
    let head = r.head().unwrap().peel_to_commit().unwrap();
    r.commit(Some("HEAD"), &who, &who, "One file", &tree, &[&head]).unwrap();
}

/// 0.4.8: a space's policy may want two people's Accept (#76), and each is kept in the proposal's file. In
/// a file git holds, nobody here is known to have given them, so they don't count, whether git still
/// tracks it or a later commit took it out. The proposal waits, and once the file is out of git two
/// people here accept it as usual.
#[test]
fn approvals_in_a_proposal_git_holds_dont_count() {
    for taken_out in [false, true] {
        let s = Scratch::new(&format!("approvals-{}", taken_out));
        let dir = started(&s, "lore");
        fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Supplier, fields: [bank_account] }\n    approvers: 2\n").unwrap();
        fs::write(dir.join("types/supplier.yaml"), "entity: Supplier\ndescription: Someone Acme buys from.\nproperties:\n  supplier_id: { type: string, key: true }\n  bank_account: { type: string, description: Where Acme pays them. }\n").unwrap();
        commit_all(&dir, "Two people for a bank account");
        let space = Space::load(&dir).unwrap();
        let op = json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "The account on their bank page." });
        space.propose(&lorefile::Change::ops([op]), &lorefile::Note::new("Learned from the supplier's page").from_agent("restock")).unwrap();
        let rel = format!(".lorefile/proposals/{}.json", space.proposals().unwrap()[0].id);
        let words = || space.proposals().unwrap()[0].detail["policy"]["words"].as_str().unwrap().to_string();
        let (none, one) = ("Policy 1: a change to Supplier.bank_account needs 2 approvers. None of 2 yet.", "Policy 1: a change to Supplier.bank_account needs 2 approvers. 1 of 2: Priya.");
        let mut kept: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join(&rel)).unwrap()).unwrap();
        kept["approvals"] = json!([{ "by": "Priya", "at": "2026-12-01T09:00:00Z" }]);
        fs::write(dir.join(&rel), serde_json::to_string_pretty(&kept).unwrap()).unwrap();
        assert_eq!(words(), one, "a file git doesn't hold: the approval counts");
        commit_one(&dir, &rel, true);
        if taken_out {
            commit_one(&dir, &rel, false);
        }
        assert_eq!(words(), none, "taken out since: {}", taken_out);
        let accept = |who: &str| space.accept(&space.proposals().unwrap()[0], &Decider::person(who));
        if !taken_out {
            match accept("Sam") {
                Err(lorefile::Error::Refused { message }) => assert_eq!(message, format!("This proposal's file is in the folder's git history, so approvals kept in it don't count: they could have come with the repository. Set it aside and have it proposed again, or take the file out of git (git rm --cached {} in the space's folder, then commit) and approve it again.", rel)),
                other => panic!("{:?}", other),
            }
            assert!(!fs::read_to_string(dir.join(&rel)).unwrap().contains("Priya"), "and the file no longer says it");
            commit_one(&dir, &rel, false);
        }
        let first = accept("Sam").unwrap();
        assert!(!first.written && first.approvers.is_some_and(|a| (a.have, a.need) == (1, 2)), "Sam is the first");
        assert!(!fs::read_to_string(dir.join("types/supplier.yaml")).unwrap().contains("bank page"));
        assert!(accept("Kim").unwrap().written, "and Kim the second");
        assert!(space.proposals().unwrap().is_empty());
    }
}

/// #54 review item 3: the library's Push and `lorefile push` look first too (#60), whichever
/// history pushes: a `private: true` definition in a file Share sends refuses the push, in words
/// that name it, and nothing reaches the far copy.
#[test]
fn a_private_definition_stops_space_push_and_lorefile_push() {
    let s = Scratch::new("private");
    let dir = started(&s, "lore");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("types/people.yaml"), THERAPIST).unwrap();
    commit_all(&dir, "Add Therapist");
    let shared = s.0.join("shared.git");
    git2::Repository::init_bare(&shared).unwrap();
    let space = Space::load(&dir).unwrap();
    space.set_share_address(&shared.to_string_lossy()).unwrap();
    let err = space.push(&PushOptions::new()).unwrap_err().to_string();
    assert!(err.starts_with("Push refused: 1 private definition") && err.contains("Therapist"), "{}", err);
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["push", "--dir"]).arg(&dir).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("Push refused: 1 private definition") && said.contains("Therapist"), "{}", said);
    let far = git2::Repository::open_bare(&shared).unwrap();
    assert!(far.references().unwrap().next().is_none(), "nothing reached the far copy");
}

/// The newest activity line of a space: who, and what.
fn last_activity(dir: &Path) -> (String, String) {
    let text = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap_or_default();
    let line: serde_json::Value = serde_json::from_str(text.lines().last().unwrap_or("{}")).unwrap();
    (line["who"].as_str().unwrap_or("").to_string(), line["text"].as_str().unwrap_or("").to_string())
}

/// #54, the second security review, item 2: an exported `GIT_DIR` (a git hook running `lorefile
/// push`, `git rebase --exec`, a CI step) never sends a push to another repository than the space's.
/// The built-in reads none of git's location variables and the git program is started without them,
/// so Push's look and the push see the same history: pushing the clean space sends the clean
/// space's history and never the other's private definition, and pushing the space that holds one
/// is refused whatever `GIT_DIR` names.
#[test]
fn an_exported_git_dir_never_turns_a_push_to_another_repository() {
    let s = Scratch::new("git-dir");
    let clean = started(&s, "clean");
    let other = started(&s, "other");
    fs::create_dir_all(other.join("types")).unwrap();
    fs::write(other.join("types/people.yaml"), THERAPIST).unwrap();
    commit_all(&other, "Add Therapist");
    let far = s.0.join("far.git");
    git2::Repository::init_bare(&far).unwrap();
    Space::load(&clean).unwrap().set_share_address(&far.to_string_lossy()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["push", "--dir"]).arg(&clean).env("GIT_DIR", other.join(".git")).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let far_repo = git2::Repository::open_bare(&far).unwrap();
    let tip = far_repo.find_reference("refs/heads/main").unwrap().peel_to_commit().unwrap();
    assert_eq!(tip.id(), git2::Repository::open(&clean).unwrap().head().unwrap().target().unwrap(), "the far copy has the clean space's history");
    assert!(tip.tree().unwrap().get_path(Path::new("types/people.yaml")).is_err(), "and not the other's private file");
    // the command line's activity line (the second review's item 5)
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(last_activity(&clean), (String::from("person via CLI"), said));
    // the other way round: the space with the private definition, while GIT_DIR names the clean one
    let far2 = s.0.join("far2.git");
    git2::Repository::init_bare(&far2).unwrap();
    Space::load(&other).unwrap().set_share_address(&far2.to_string_lossy()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["push", "--dir"]).arg(&other).env("GIT_DIR", clean.join(".git")).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Push refused: 1 private definition"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(git2::Repository::open_bare(&far2).unwrap().references().unwrap().next().is_none(), "nothing reached the far copy");
}

/// The library's Pull that brings changes in tells the space's `on_event` once, a `space_changed`,
/// as the page's Pull does for its hooks; its Push tells nothing (a push changes no file); a Pull
/// with nothing new tells nothing either (lane E's events, #74, with #54's Push and Pull).
#[test]
fn space_pull_tells_on_event_once_and_space_push_never() {
    use std::sync::{Arc, Mutex};
    let s = Scratch::new("events");
    let a = started(&s, "a");
    let far = s.0.join("far.git");
    git2::Repository::init_bare(&far).unwrap().set_head("refs/heads/main").unwrap();
    let heard: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let h = heard.clone();
    let space = Space::load(&a).unwrap().on_event(Arc::new(move |e: &lorefile::Event| h.lock().unwrap().push(e.kind().to_string())));
    space.set_share_address(&far.to_string_lossy()).unwrap();
    assert!(space.push(&PushOptions::new()).unwrap().starts_with("Pushed to"));
    assert!(heard.lock().unwrap().is_empty(), "a push changes no file: {:?}", heard.lock().unwrap());
    // a teammate's copy changes the shared one
    let b = s.0.join("b");
    git2::Repository::clone(&far.to_string_lossy(), &b).unwrap();
    let glossary = fs::read_to_string(b.join("glossary.yaml")).unwrap();
    fs::write(b.join("glossary.yaml"), format!("{}# a teammate's note\n", glossary)).unwrap();
    commit_all(&b, "A teammate's note");
    assert!(Space::load(&b).unwrap().push(&PushOptions::new()).unwrap().starts_with("Pushed to"));
    let said = space.pull(&PullOptions::new()).unwrap();
    assert!(said.starts_with("Pulled 1 change"), "{}", said);
    assert_eq!(*heard.lock().unwrap(), ["space_changed"], "one space_changed for the Pull that brought a change");
    assert!(space.pull(&PullOptions::new()).unwrap().starts_with("Already"));
    assert_eq!(heard.lock().unwrap().len(), 1, "a Pull with nothing new tells nothing");
}
