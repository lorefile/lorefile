//! The sign-in's files and git (0.4.8): one of them that git holds is not used, and its successor is
//! kept in the repository's own git folder, where git never commits it. Each served folder has its own:
//! the top of a repository, a space inside an app's repository, a worktree, a submodule. A space whose
//! repository holds none starts as before. The repositories are made with libgit2, so no git program is
//! needed; under `LOREFILE_HISTORY=shell` (a `test-history` build) the git program is asked instead.
#![cfg(all(feature = "cli", feature = "git-builtin"))]

use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const FILES: [&str; 4] = ["auth.toml", "tokens.json", "oauth.json", "oauth.key"];

struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("lorefile-sign-in-git-{}-{}", tag, std::process::id()));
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

fn lorefile(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.args(args);
    for v in ["LOREFILE_TOKEN", "LOREFILE_AGENT_TOKEN", "LOREFILE_PUBLIC_URL"] {
        c.env_remove(v);
    }
    c
}

/// `lorefile serve` on a folder, with the lines it starts with.
struct Run {
    child: Child,
    said: Vec<String>,
}
impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Run {
    fn new(dir: &Path, env: &[(&str, &str)]) -> Run {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let mut c = lorefile(&["serve", "--port", &port.to_string(), "--no-examples", "--dir", dir.to_str().unwrap()]);
        let mut child = c.envs(env.iter().copied()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let mut lines = std::io::BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok);
        let mut said = Vec::new();
        for l in lines.by_ref() {
            let last = l.starts_with("Edit  ");
            said.push(l);
            if last {
                break;
            }
        }
        // what it says later is read too, so it never writes to a closed pipe
        std::thread::spawn(move || lines.for_each(drop));
        Run { child, said }
    }
    /// The one line that starts so.
    fn line(&self, start: &str) -> &str {
        let all: Vec<&String> = self.said.iter().filter(|l| l.starts_with(start)).collect();
        assert_eq!(all.len(), 1, "{}: {:#?}", start, self.said);
        all[0]
    }
    fn login(&self) -> String {
        self.line("Open  ").split("?token=").nth(1).unwrap_or_default().split_whitespace().next().unwrap_or_default().to_string()
    }
    /// The status the server gives this bearer at `path`.
    fn status(&self, path: &str, bearer: &str) -> u16 {
        let addr = self.line("Open  ").split("http://").nth(1).unwrap().split('/').next().unwrap().to_string();
        let mut s = std::net::TcpStream::connect(&addr).unwrap();
        let body = if path == "/mcp" { r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"# } else { "" };
        let verb = if path == "/mcp" { "POST" } else { "GET" };
        write!(s, "{} {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", verb, path, addr, bearer, body.len(), body).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
    }
}

fn space(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
    fs::write(dir.join("customer.yaml"), "entity: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true }\n").unwrap();
}

fn key(file: &Path, key: &str) -> String {
    fs::read_to_string(file).unwrap().lines().find(|l| l.starts_with(&format!("{} =", key))).unwrap().split('"').nth(1).unwrap().to_string()
}

/// A space that was served before, with a named token: its login, agent token and named token.
fn served_before(dir: &Path) -> [String; 3] {
    space(dir);
    let out = lorefile(&["--json", "token", "add", "nightly", "--level", "read", "--dir", dir.to_str().unwrap()]).output().unwrap();
    let named = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["token"].as_str().unwrap().to_string();
    drop(Run::new(dir, &[]));
    let auth = dir.join(".lorefile/auth.toml");
    [key(&auth, "token"), key(&auth, "agent_token"), named]
}

/// The files at these paths in git (hidden by a `.gitignore` or not), or out of it and left in the folder.
fn commit(repo: &git2::Repository, paths: &[String], hold: bool) {
    let mut index = repo.index().unwrap();
    for p in paths {
        if hold { index.add_path(Path::new(p)).unwrap() } else { index.remove_path(Path::new(p)).unwrap() }
    }
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Sam", "sam@example.invalid").unwrap();
    let head = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
    repo.commit(Some("HEAD"), &who, &who, "Files", &tree, &head.iter().collect::<Vec<_>>()).unwrap();
}

fn own_files(at: &str) -> Vec<String> {
    FILES.iter().map(|f| format!("{}.lorefile/{}", at, f)).collect()
}

/// What git would commit of the folder, the files `.gitignore` hides included.
fn uncommitted(repo: &git2::Repository) -> Vec<String> {
    let mut o = git2::StatusOptions::new();
    o.include_untracked(true).recurse_untracked_dirs(true);
    repo.statuses(Some(&mut o)).unwrap().iter().filter_map(|e| e.path().ok().map(String::from)).collect()
}

#[test]
fn sign_in_files_git_holds_are_not_used_and_their_successors_are_kept_in_the_git_folder() {
    let s = Scratch::new("held");
    let dir = s.0.join("lore");
    let [login, agent, named] = served_before(&dir);
    let repo = git2::Repository::init(&dir).unwrap();
    commit(&repo, &[own_files(""), vec!["ontology.yaml".into(), "customer.yaml".into()]].concat(), true);
    let as_committed = || FILES.map(|f| fs::read(dir.join(".lorefile").join(f)).unwrap());
    let before = as_committed();
    let (own, kept) = (dir.join(".lorefile"), dir.join(".git/lorefile"));
    let not_used = |f: &str| format!("{} is not used: this folder's git history holds it", own.join(f).display());

    // both tokens given: nobody is asked to change anything, and no login is made
    {
        let given = Run::new(&dir, &[("LOREFILE_TOKEN", "sams-own-login-token-0123456789abcdef"), ("LOREFILE_AGENT_TOKEN", "sams-own-agent-token-0123456789")]);
        assert!(!given.said.iter().any(|l| l.starts_with("Login ")), "{:#?}", given.said);
        assert_eq!((given.status("/api/summary", "sams-own-login-token-0123456789abcdef"), given.status("/api/summary", &login)), (200, 401));
        assert!(!kept.join("auth.toml").exists());
    }
    let _ = fs::remove_dir_all(&kept);

    let run = Run::new(&dir, &[]);
    assert_eq!(run.line("Login "), format!("Login   {}, so other people may have it. This server's own tokens are kept in {}. If your team keeps that file in git on purpose, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN instead.", not_used("auth.toml"), kept.join("auth.toml").display()));
    assert_eq!(run.line("Tokens  "), format!("Tokens  {}, so other people may have it. No named token in it works: make each again with lorefile token add, which keeps them in {}.", not_used("tokens.json"), kept.join("tokens.json").display()));
    let all = run.said.join("\n");
    assert!(all.contains(&format!("        {}, so other people may have it. Connect ChatGPT or Claude again: connections are kept in {}.", not_used("oauth.json"), kept.join("oauth.json").display())), "{}", all);
    assert!(all.contains(&not_used("oauth.key")), "{}", all);
    assert!(![&login, &agent, &named].iter().any(|t| all.contains(t.as_str())), "no old token is printed");
    let new = run.login();
    assert_eq!((key(&kept.join("auth.toml"), "token"), run.line("Open  ").contains(&kept.join("auth.toml").display().to_string())), (new.clone(), true));
    assert_eq!((run.status("/api/summary", &login), run.status("/api/summary", &new)), (401, 200));
    assert_eq!((run.status("/mcp", &agent), run.status("/mcp", &named), run.status("/mcp", &key(&kept.join("auth.toml"), "agent_token"))), (401, 401, 200));

    // `lorefile token` reads and writes where the running server does
    let token = |args: &[&str]| lorefile(&[&["--json", "token"], args, &["--dir", dir.to_str().unwrap()]].concat()).output().unwrap();
    let listed = token(&["list"]);
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&listed.stdout).unwrap()["tokens"], serde_json::json!([]));
    assert!(String::from_utf8_lossy(&listed.stderr).contains(&not_used("tokens.json")));
    let again = serde_json::from_slice::<serde_json::Value>(&token(&["add", "nightly", "--level", "read"]).stdout).unwrap()["token"].as_str().unwrap().to_string();
    assert_eq!((run.status("/mcp", &again), run.status("/mcp", &named)), (200, 401));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&token(&["list"]).stdout).unwrap()["tokens"][0]["name"], "nightly");
    assert!(kept.join("tokens.json").is_file());
    assert!(token(&["revoke", "nightly"]).status.success());
    assert_eq!(run.status("/mcp", &again), 401);
    drop(run);
    #[cfg(unix)]
    for f in FILES {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(kept.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{}", f);
    }

    // it lasts, git has nothing new to commit, and the files that came with the folder are as they were
    let second = Run::new(&dir, &[]);
    assert_eq!(second.login(), new);
    assert_eq!(second.line("Login "), format!("Login   {}. {} is used instead. If your team keeps that file in git on purpose, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN instead.", not_used("auth.toml"), kept.join("auth.toml").display()));
    drop(second);
    assert_eq!(as_committed(), before);
    assert!(!uncommitted(&repo).iter().any(|p| FILES.iter().any(|f| p.ends_with(f))), "{:?}", uncommitted(&repo));

    // taken out of git and left in the folder: still not used, with a successor there or not
    commit(&repo, &own_files(""), false);
    assert_eq!(Run::new(&dir, &[]).login(), new);
    fs::remove_dir_all(&kept).unwrap();
    let third = Run::new(&dir, &[]).login();
    assert!(third != login && third != new && key(&kept.join("auth.toml"), "token") == third);
}

/// Deleted from the folder while git still tracks it: a new login under that name would be git's to commit.
#[test]
fn a_new_login_is_never_written_to_a_name_git_tracks() {
    let s = Scratch::new("deleted");
    let dir = s.0.join("lore");
    let [login, ..] = served_before(&dir);
    let repo = git2::Repository::init(&dir).unwrap();
    commit(&repo, &own_files(""), true);
    fs::remove_dir_all(dir.join(".lorefile")).unwrap();
    let run = Run::new(&dir, &[]);
    assert!(run.login() != login && !run.said.iter().any(|l| l.starts_with("Login ")), "{:#?}", run.said);
    assert_eq!(key(&dir.join(".git/lorefile/auth.toml"), "token"), run.login());
    for f in FILES {
        assert!(!dir.join(".lorefile").join(f).exists(), "{}", f);
    }
}

/// Files laid out in `.lorefile/` as a repository of their own don't hide it from the one around it.
#[test]
fn a_state_folder_laid_out_as_a_repository_is_still_asked_about() {
    let s = Scratch::new("laid-out");
    let dir = s.0.join("lore");
    let [login, ..] = served_before(&dir);
    let repo = git2::Repository::init(&dir).unwrap();
    let mut held = own_files("");
    for (f, text) in [("HEAD", "ref: refs/heads/main\n"), ("config", "[core]\n\trepositoryformatversion = 0\n\tbare = true\n"), ("objects/info/x", ""), ("refs/heads/x", "")] {
        let p = dir.join(".lorefile").join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        held.push(format!(".lorefile/{}", f));
    }
    commit(&repo, &held, true);
    assert_ne!(Run::new(&dir, &[]).login(), login);
}

#[test]
fn each_served_folder_worktree_and_submodule_keeps_a_login_of_its_own() {
    let s = Scratch::new("apart");
    let app = s.0.join("app");
    let repo = git2::Repository::init(&app).unwrap();
    // an app's repository with three spaces in it, each with the same sign-in files
    let [login, ..] = served_before(&app.join("ontology"));
    let mut held = own_files("ontology/");
    for at in ["spaces/one", "spaces/two"] {
        space(&app.join(at));
        fs::create_dir_all(app.join(at).join(".lorefile")).unwrap();
        for f in FILES {
            fs::copy(app.join("ontology/.lorefile").join(f), app.join(at).join(".lorefile").join(f)).unwrap();
        }
        held.extend(own_files(&format!("{}/", at)));
    }
    for at in ["ontology", "spaces/one", "spaces/two"] {
        held.extend([format!("{}/ontology.yaml", at), format!("{}/customer.yaml", at)]);
    }
    commit(&repo, &held, true);
    // a worktree of it, and a submodule: `.git` is a file in both
    repo.worktree("wt", &s.0.join("wt"), None).unwrap();
    let lib = app.join("vendor/lib");
    served_before(&lib);
    let mut o = git2::RepositoryInitOptions::new();
    o.no_dotgit_dir(true).mkpath(true).workdir_path(&lib);
    let sub = git2::Repository::init_opts(app.join(".git/modules/lib"), &o).unwrap();
    commit(&sub, &own_files(""), true);
    assert!(s.0.join("wt/.git").is_file() && lib.join(".git").is_file());

    let places = [
        (app.join("ontology"), app.join(".git/lorefile/ontology")),
        (app.join("spaces/one"), app.join(".git/lorefile/spaces/one")),
        (app.join("spaces/two"), app.join(".git/lorefile/spaces/two")),
        (s.0.join("wt/ontology"), app.join(".git/worktrees/wt/lorefile/ontology")),
        (lib, app.join(".git/modules/lib/lorefile")),
    ];
    let logins: Vec<String> = places.iter().map(|(dir, _)| Run::new(dir, &[]).login()).collect();
    for (i, (dir, kept)) in places.iter().enumerate() {
        assert_eq!(key(&kept.join("auth.toml"), "token"), logins[i], "{}", dir.display());
        assert_eq!(Run::new(dir, &[]).login(), logins[i], "{} again", dir.display());
        assert!(logins[i] != login && !logins[..i].contains(&logins[i]), "{}", dir.display());
    }
    // the folder of spaces served as one has a login of its own too, where none is held
    let both = Run::new(&app.join("spaces"), &[]).login();
    assert!(!logins.contains(&both) && key(&app.join("spaces/.lorefile/auth.toml"), "token") == both);
}

/// The git folder can't take the file (something is in the way, or a link is): a login for this run only,
/// in words, and never the one that came with the folder.
#[test]
fn a_git_folder_that_takes_no_file_gives_a_login_for_this_run_only() {
    let s = Scratch::new("unwritable");
    let dir = s.0.join("lore");
    let [login, agent, named] = served_before(&dir);
    let repo = git2::Repository::init(&dir).unwrap();
    commit(&repo, &own_files(""), true);
    let at = dir.join(".git/lorefile");
    let check = |why: &str| {
        let runs = [Run::new(&dir, &[]), Run::new(&dir, &[])];
        for run in &runs {
            assert!(run.line("Login ").contains("auth.toml is not used") && run.line("Login ").contains("This server's own tokens last until it stops, since they could not be saved (below)."), "{:#?}", run.said);
            assert!(run.line("Open  ").contains("could not save the login token to") && run.line("Open  ").contains(why) && run.line("Open  ").contains("it lasts until the server stops"), "{:#?}", run.said);
            assert!(run.said.iter().any(|l| l.contains("oauth.json can't be written") && l.contains("a connection lasts until the server stops")), "{:#?}", run.said);
            assert_eq!((run.status("/api/summary", &login), run.status("/mcp", &agent), run.status("/mcp", &named)), (401, 401, 401));
            assert_eq!(run.status("/api/summary", &run.login()), 200);
        }
        assert_ne!(runs[0].login(), runs[1].login());
        let add = lorefile(&["token", "add", "weekly", "--level", "read", "--dir", dir.to_str().unwrap()]).output().unwrap();
        let said = String::from_utf8_lossy(&add.stderr).to_string();
        assert!(!add.status.success() && said.contains(&format!("could not save {}", at.join("tokens.json").display())) && said.contains(why), "{}", said);
    };
    fs::write(&at, "in the way").unwrap();
    check("");
    assert_eq!(fs::read_to_string(&at).unwrap(), "in the way");
    #[cfg(unix)]
    {
        let away = s.0.join("away");
        fs::create_dir_all(&away).unwrap();
        fs::remove_file(&at).unwrap();
        std::os::unix::fs::symlink(&away, &at).unwrap();
        check("is a link");
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    }
}

/// A space whose repository holds none of the files, and one in no repository: the same login as ever, in
/// the same place, with the same lines.
#[test]
fn a_space_whose_repository_holds_no_sign_in_file_starts_as_before() {
    let s = Scratch::new("as-before");
    for in_git in [false, true] {
        let dir = s.0.join(format!("lore-{}", in_git));
        let [login, _, named] = served_before(&dir);
        if in_git {
            let repo = git2::Repository::init(&dir).unwrap();
            commit(&repo, &["ontology.yaml".into(), "customer.yaml".into()], true);
            assert!(uncommitted(&repo).is_empty(), "the state folder hides itself: {:?}", uncommitted(&repo));
        }
        let run = Run::new(&dir, &[]);
        assert_eq!((run.login(), run.status("/mcp", &named)), (login.clone(), 200));
        assert!(run.line("Open  ").ends_with(&format!("(login token from {})", dir.join(".lorefile/auth.toml").display())), "{:#?}", run.said);
        assert!(!run.said.iter().any(|l| l.starts_with("Login ") || l.contains("not used") || l.contains("could not check")), "{:#?}", run.said);
        assert!(!dir.join(".git/lorefile").exists());
    }
}

/// A repository Lorefile can't open: it can't tell whether the file came with it, so it says so and goes
/// on with the file.
#[test]
fn a_repository_lorefile_cant_open_is_said_and_the_login_stays() {
    if cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell") {
        return; // the git program reads some of these
    }
    let s = Scratch::new("unreadable");
    let dir = s.0.join("lore");
    let [login, ..] = served_before(&dir);
    for sub in ["objects", "refs/heads"] {
        fs::create_dir_all(dir.join(".git").join(sub)).unwrap();
    }
    fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(dir.join(".git/config"), "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectformat = sha256\n").unwrap();
    let run = Run::new(&dir, &[]);
    assert_eq!(run.login(), login);
    assert_eq!(run.line("Login "), format!("Login   {} is used, but Lorefile could not check whether it came with this folder's git history (it can't open the repository). If you did not start this space yourself, delete that file and restart.", dir.join(".lorefile/auth.toml").display()));
}
