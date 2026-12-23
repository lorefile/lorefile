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
        Run::with(dir, &[], env)
    }
    /// The free port is let go before the server binds it, so another test can take it in
    /// between: a server that says it cannot bind is started again on another port.
    fn with(dir: &Path, flags: &[&str], env: &[(&str, &str)]) -> Run {
        for tries in 1.. {
            let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
            let mut c = lorefile(&["serve", "--port", &port.to_string(), "--no-examples", "--dir", dir.to_str().unwrap()]);
            let mut child = c.args(flags).envs(env.iter().copied()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
            let mut lines = std::io::BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok);
            let mut said = Vec::new();
            let mut started = false;
            for l in lines.by_ref() {
                started = l.starts_with("Edit  ");
                said.push(l);
                if started {
                    break;
                }
            }
            if !started && said.iter().any(|l| l.contains("cannot bind")) {
                let _ = child.wait();
                assert!(tries < 20, "no free port in 20 tries: {:#?}", said);
                continue;
            }
            // what it says later is read too, so it never writes to a closed pipe
            std::thread::spawn(move || lines.for_each(drop));
            return Run { child, said };
        }
        unreachable!()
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
    /// One request: the status, the head and the body.
    fn ask(&self, verb: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
        let addr = self.line("Open  ").split("http://").nth(1).unwrap().split('/').next().unwrap().to_string();
        let mut s = std::net::TcpStream::connect(&addr).unwrap();
        write!(s, "{} {} HTTP/1.1\r\nHost: {}\r\n{}Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", verb, path, addr, headers.replace("ORIGIN", &format!("http://{}", addr)), body.len(), body).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head.to_string(), body.to_string())
    }
    /// The status the server gives this bearer at `path`.
    fn status(&self, path: &str, bearer: &str) -> u16 {
        let (verb, body) = if path == "/mcp" { ("POST", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#) } else { ("GET", "") };
        self.ask(verb, path, &format!("Authorization: Bearer {}\r\n", bearer), body).0
    }
    /// As the page asks, signed in with the login in use.
    fn page(&self, verb: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
        let (_, head, _) = self.ask("GET", &format!("/?token={}", self.login()), "", "");
        let cookie = head.lines().find_map(|l| l.to_ascii_lowercase().starts_with("set-cookie:").then(|| l[11..].split(';').next().unwrap().trim().to_string())).expect("a cookie");
        let (code, head, text) = self.ask(verb, path, &format!("Cookie: {}\r\nOrigin: ORIGIN\r\nX-Lorefile: write\r\nX-Lorefile-Me: Sam\r\n", cookie), body);
        let json = text.find('{').zip(text.rfind('}')).and_then(|(a, b)| serde_json::from_str(&text[a..=b]).ok());
        (code, json.unwrap_or_else(|| panic!("{} {}\n{}\n{}", verb, path, head, text)))
    }
    fn get(&self, path: &str) -> (u16, serde_json::Value) {
        self.page("GET", path, "")
    }
    fn post(&self, path: &str, body: serde_json::Value) -> (u16, serde_json::Value) {
        self.page("POST", path, &body.to_string())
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
    let all_four = "auth.toml, tokens.json, oauth.json and oauth.key";

    // both tokens given: nobody looks for a login, and none is made
    {
        let given = Run::new(&dir, &[("LOREFILE_TOKEN", "sams-own-login-token-0123456789abcdef"), ("LOREFILE_AGENT_TOKEN", "sams-own-agent-token-0123456789")]);
        assert!(!given.line("Login ").contains("auth.toml"), "{:#?}", given.said);
        assert_eq!((given.status("/api/summary", "sams-own-login-token-0123456789abcdef"), given.status("/api/summary", &login)), (200, 401));
        assert!(!kept.join("auth.toml").exists());
    }
    let _ = fs::remove_dir_all(&kept);

    let run = Run::new(&dir, &[]);
    assert_eq!(
        run.line("Login "),
        format!(
            "Login   This folder's git history holds {} in {}, so other people may have them: they are not used. This server's own are kept in {}. For tokens that stay the same, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN. Make each named token again with lorefile token add. ChatGPT and Claude connect again.",
            all_four,
            own.display(),
            kept.display()
        )
    );
    let all = run.said.join("\n");
    assert_eq!(all.matches("not used").count(), 1, "one line for all four: {}", all);
    assert!(![&login, &agent, &named].iter().any(|t| all.contains(t.as_str())), "no old token is printed");
    let new = run.login();
    assert_eq!((key(&kept.join("auth.toml"), "token"), run.line("Open  ").contains(&kept.join("auth.toml").display().to_string())), (new.clone(), true));
    assert_eq!((run.status("/api/summary", &login), run.status("/api/summary", &new)), (401, 200));
    assert_eq!((run.status("/mcp", &agent), run.status("/mcp", &named), run.status("/mcp", &key(&kept.join("auth.toml"), "agent_token"))), (401, 401, 200));

    // `lorefile token` reads and writes where the running server does
    let token = |args: &[&str]| lorefile(&[&["--json", "token"], args, &["--dir", dir.to_str().unwrap()]].concat()).output().unwrap();
    let listed = token(&["list"]);
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&listed.stdout).unwrap()["tokens"], serde_json::json!([]));
    let why = format!("note  This folder's git history holds tokens.json in {}, so other people may have it: it is not used. Make each named token again with lorefile token add: they are kept in {}.\n", own.display(), kept.join("tokens.json").display());
    assert_eq!(String::from_utf8_lossy(&listed.stderr), why);
    let again = serde_json::from_slice::<serde_json::Value>(&token(&["add", "nightly", "--level", "read"]).stdout).unwrap()["token"].as_str().unwrap().to_string();
    assert_eq!((run.status("/mcp", &again), run.status("/mcp", &named)), (200, 401));
    let listed = token(&["list"]);
    assert_eq!((serde_json::from_slice::<serde_json::Value>(&listed.stdout).unwrap()["tokens"][0]["name"].as_str(), listed.stderr.len()), (Some("nightly"), 0), "and nothing more is said");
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
    assert_eq!(second.line("Login "), format!("Login   Not used from {}: {}. This server's own are kept in {}.", own.display(), all_four, kept.display()));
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
            let line = run.line("Login ");
            assert!(line.contains("they are not used. This server's own last until it stops, as ") && line.contains(&format!("{} can't be written (", at.display())) && line.contains("set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN"), "{:#?}", run.said);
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

/// What git and Lorefile make of a repository, for the table below.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Repo {
    Opens,
    /// The folder belongs to somebody else: git's own switch says so to the git program, which then refuses
    /// it. (libgit2 refuses one too and has no such switch: on the built-in this row is the one above.)
    Others,
    /// A partial clone, which libgit2 can't open and the git program can.
    Partial,
    /// A SHA-256 repository: the same.
    Sha256,
    /// The list of what git tracks is damaged: it opens, and nobody can say.
    Damaged,
}

impl Repo {
    /// Whether the history in use gets an answer from it.
    fn answers(self) -> bool {
        match self {
            Repo::Opens => true,
            Repo::Others => !by_the_git_program(),
            Repo::Partial | Repo::Sha256 => by_the_git_program(),
            Repo::Damaged => false,
        }
    }
}

/// The history is the git program's (`LOREFILE_HISTORY=shell` in a `test-history` build).
fn by_the_git_program() -> bool {
    cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell")
}

/// The logins of three starts, next to the one that was there before.
#[derive(Debug, PartialEq)]
enum Logins {
    /// The one that was there, every time.
    Same,
    /// A new one at the first start, and that one from then on.
    NewOnce,
    /// A new one at every start, and each says that it lasts until the server stops.
    NewEach,
}

/// Every way a served folder lies in a repository, against whether git can be asked, whether the git folder
/// takes a file, and whether git holds the sign-in's files: the login over three starts. Git can be asked
/// and holds none: the one that was there. Else a new one, once, or at each start where it can't be kept,
/// which each then says. Each start says one line at most.
#[test]
fn the_login_over_three_starts_however_the_folder_lies_in_git() {
    let s = Scratch::new("table");
    let template = s.0.join("template");
    let [login, _, named] = served_before(&template);
    let fill = |dir: &Path| {
        space(dir);
        fs::create_dir_all(dir.join(".lorefile")).unwrap();
        for f in FILES.iter().copied().chain([".gitignore"]) {
            fs::copy(template.join(".lorefile").join(f), dir.join(".lorefile").join(f)).unwrap();
        }
    };
    let mut rows = 0;
    for way in ["top", "inside", "worktree", "submodule"] {
        for git in [Repo::Opens, Repo::Others, Repo::Partial, Repo::Sha256, Repo::Damaged] {
            for (takes, held) in [(true, false), (true, true), (false, false), (false, true)] {
                let what = format!("{} {:?}, the git folder takes a file: {}, git holds the files: {}", way, git, takes, held);
                let top = s.0.join(format!("{}-{:?}-{}-{}", way, git, takes, held));
                let (app, at) = (git2::Repository::init(&top).unwrap(), if way == "top" { "" } else { "lore/" });
                let dir = match way {
                    "worktree" => s.0.join(format!("wt-{:?}-{}-{}/lore", git, takes, held)),
                    _ => top.join(at),
                };
                let mut tracked = vec![format!("{}ontology.yaml", at), format!("{}customer.yaml", at)];
                if held {
                    tracked.extend(own_files(at));
                }
                // the git folder the served folder has, and the one with the settings and the objects
                let (own, common) = match way {
                    "submodule" => {
                        fill(&dir);
                        let mut o = git2::RepositoryInitOptions::new();
                        o.no_dotgit_dir(true).mkpath(true).workdir_path(&dir);
                        let sub = git2::Repository::init_opts(top.join(".git/modules/lore"), &o).unwrap();
                        tracked = tracked.iter().map(|p| p[at.len()..].to_string()).collect();
                        commit(&sub, &tracked, true);
                        (top.join(".git/modules/lore"), top.join(".git/modules/lore"))
                    }
                    _ => {
                        fill(&top.join(at));
                        commit(&app, &tracked, true);
                        match way {
                            "worktree" => {
                                app.worktree("wt", dir.parent().unwrap(), None).unwrap();
                                fill(&dir);
                                (top.join(".git/worktrees/wt"), top.join(".git"))
                            }
                            _ => (top.join(".git"), top.join(".git")),
                        }
                    }
                };
                let set = |more: &str| {
                    let c = fs::read_to_string(common.join("config")).unwrap().replace("repositoryformatversion = 0", "repositoryformatversion = 1");
                    fs::write(common.join("config"), c + "[extensions]\n\t" + more + "\n").unwrap();
                };
                match git {
                    Repo::Opens | Repo::Others => {}
                    Repo::Partial => set("partialclone = origin"),
                    Repo::Sha256 => set("objectformat = sha256"),
                    Repo::Damaged => fs::write(own.join("index"), "DIRC, and then nothing git wrote").unwrap(),
                }
                if !takes {
                    fs::write(own.join("lorefile"), "in the way").unwrap();
                }
                // the git program reads a SHA-256 repository: a real one for it
                if git == Repo::Sha256 && by_the_git_program() {
                    if way == "worktree" || way == "submodule" {
                        continue;
                    }
                    fs::remove_dir_all(top.join(".git")).unwrap();
                    let run = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&top).args(["-c", "user.name=t", "-c", "user.email=t@localhost"]).args(args).status().unwrap().success(), "{:?}", args);
                    run(&["init", "-q", "--object-format=sha256"]);
                    run(&[&["add", "-f", "--"], tracked.iter().map(|p| p.as_str()).collect::<Vec<_>>().as_slice()].concat());
                    run(&["commit", "-q", "-m", "Files"]);
                    if !takes {
                        fs::write(top.join(".git/lorefile"), "in the way").unwrap();
                    }
                }
                let env: &[(&str, &str)] = if git == Repo::Others { &[("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")] } else { &[] };
                let before = FILES.map(|f| fs::read(dir.join(".lorefile").join(f)).unwrap());
                let runs = [0, 1, 2].map(|_| Run::new(&dir, env));
                let l = runs.each_ref().map(|r| r.login());
                let got = match () {
                    _ if l.iter().all(|x| *x == login) => Logins::Same,
                    _ if l[0] != login && l[1] == l[0] && l[2] == l[0] => Logins::NewOnce,
                    _ if !l.contains(&login) && l[0] != l[1] && l[1] != l[2] && l[0] != l[2] => Logins::NewEach,
                    _ => panic!("{}: {:?} after {}", what, l, login),
                };
                let want = match (!git.answers() || held, takes) {
                    (false, _) => Logins::Same,
                    (true, true) => Logins::NewOnce,
                    (true, false) => Logins::NewEach,
                };
                assert_eq!(got, want, "{}\n{:#?}", what, runs[0].said);
                for (n, run) in runs.iter().enumerate() {
                    let said: Vec<&String> = run.said.iter().filter(|l| l.contains("not used") || l.contains("Not used") || l.contains("could not check")).collect();
                    match want {
                        Logins::Same => assert!(said.is_empty(), "{}: start {} says {:?}", what, n + 1, said),
                        Logins::NewOnce => assert!(said.len() == 1 && said[0].contains("they are not used") == (n == 0) && said[0].contains("set LOREFILE_TOKEN") == (n == 0), "{}: start {} says {:?}", what, n + 1, said),
                        Logins::NewEach => assert!(said.len() == 1 && said[0].contains("last until it stops") && said[0].contains("set LOREFILE_TOKEN"), "{}: start {} says {:?}", what, n + 1, said),
                    }
                    let (old, named) = (run.status("/api/summary", &login), run.status("/mcp", &named));
                    assert_eq!((old, named), if want == Logins::Same { (200, 200) } else { (401, 401) }, "{}: start {}", what, n + 1);
                }
                if want != Logins::Same {
                    assert!(FILES.iter().zip(&before).all(|(f, b)| fs::read(dir.join(".lorefile").join(f)).unwrap() == *b), "{}: what is not used is not written to", what);
                }
                rows += 1;
            }
        }
    }
    assert_eq!(rows, if by_the_git_program() { 72 } else { 80 });
}

/// A `.git` this user may not look into can't be asked, and takes no file: a login for each run, in words.
#[cfg(unix)]
#[test]
fn a_git_folder_nobody_may_look_into_gives_a_login_for_this_run_only() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("unseen");
    let dir = s.0.join("lore");
    let [login, ..] = served_before(&dir);
    let repo = git2::Repository::init(&dir).unwrap();
    commit(&repo, &["ontology.yaml".into()], true);
    let mode = |m: u32| fs::set_permissions(dir.join(".git"), fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // (a person who may look into everything skips this)
    if fs::symlink_metadata(dir.join(".git/HEAD")).is_err() {
        let runs = [Run::new(&dir, &[]), Run::new(&dir, &[])];
        assert!(runs[0].login() != login && runs[1].login() != login && runs[0].login() != runs[1].login());
        for run in &runs {
            let line = run.line("Login ");
            assert!(line.starts_with("Login   Lorefile could not check whether auth.toml, tokens.json, oauth.json and oauth.key in ") && line.contains(&format!("This server's own last until it stops, as {} can't be written (", dir.join(".git/lorefile").display())) && line.ends_with("For tokens that stay the same, set LOREFILE_TOKEN and LOREFILE_AGENT_TOKEN."), "{}", line);
        }
    }
    mode(0o755);
}

/// A git program that is only slow costs nobody their login: it is asked again and given longer. Here each
/// question takes three times what it is first given.
#[cfg(unix)]
#[test]
fn a_slow_git_program_costs_nobody_their_login() {
    use std::os::unix::fs::PermissionsExt;
    if !by_the_git_program() {
        return; // the built-in waits for no program
    }
    let s = Scratch::new("slow");
    let dir = s.0.join("lore");
    let [login, _, named] = served_before(&dir);
    commit(&git2::Repository::init(&dir).unwrap(), &["ontology.yaml".into()], true);
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|d| d.join("git")).find(|p| p.is_file()).unwrap();
    let slow = s.0.join("bin/git");
    fs::create_dir_all(slow.parent().unwrap()).unwrap();
    fs::write(&slow, format!("#!/bin/sh\nsleep 0.6\nexec '{}' \"$@\"\n", real.display())).unwrap();
    fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", slow.parent().unwrap().display(), std::env::var("PATH").unwrap());
    for n in 1..=2 {
        let run = Run::new(&dir, &[("PATH", &path), ("LOREFILE_GIT_WAIT", "0.2")]);
        assert_eq!((run.login(), run.status("/mcp", &named)), (login.clone(), 200), "start {}: {:#?}", n, run.said);
        assert!(run.said.iter().any(|l| l.contains("git did not answer")), "it was slow: {:#?}", run.said);
        assert!(!run.said.iter().any(|l| l.starts_with("Login ")), "{:#?}", run.said);
    }
}

/// A link that git tracks leads to the served folder, which is in no repository itself: its files did not
/// come through git, so the login stays, start after start, and `lorefile token` works on it.
#[cfg(unix)]
#[test]
fn a_served_folder_behind_a_link_git_tracks_keeps_its_login() {
    let s = Scratch::new("linked");
    let (app, real) = (s.0.join("app"), s.0.join("srv/shop"));
    let [login, _, named] = served_before(&real);
    fs::create_dir_all(app.join("spaces")).unwrap();
    std::os::unix::fs::symlink(&real, app.join("spaces/shop")).unwrap();
    commit(&git2::Repository::init(&app).unwrap(), &["spaces/shop".into()], true);
    for own in [false, true] {
        // the same when the folder has a repository of its own, which holds none of the files
        if own {
            commit(&git2::Repository::init(&real).unwrap(), &["ontology.yaml".into()], true);
        }
        for n in 1..=3 {
            let run = Run::new(&app.join("spaces/shop"), &[]);
            assert_eq!((run.login(), run.status("/mcp", &named)), (login.clone(), 200), "its own repository: {}, start {}", own, n);
            assert!(!run.said.iter().any(|l| l.starts_with("Login ")), "{:#?}", run.said);
        }
    }
    // a link where Lorefile's own files are is another thing: a clone may have brought it
    let dir = app.join("ontology");
    space(&dir);
    std::os::unix::fs::symlink(real.join(".lorefile"), dir.join(".lorefile")).unwrap();
    commit(&git2::Repository::open(&app).unwrap(), &["ontology/.lorefile".into()], true);
    let first = Run::new(&dir, &[]).login();
    assert_ne!(first, login);
    assert_eq!((Run::new(&dir, &[]).login(), Run::new(&dir, &[]).login()), (first.clone(), first));
    assert_eq!(key(&real.join(".lorefile/auth.toml"), "token"), login, "what the link leads to is as it was");
}

/// Make the folder `at` of the repository a submodule: a repository of its own with these files, whose git
/// folder is in the outer one's, and one entry in the outer one's index and history.
fn submodule(outer: &git2::Repository, at: &str, files: &[String]) {
    let dir = outer.workdir().unwrap().join(at);
    let mut o = git2::RepositoryInitOptions::new();
    o.no_dotgit_dir(true).mkpath(true).workdir_path(&dir);
    let sub = git2::Repository::init_opts(outer.path().join("modules").join(at), &o).unwrap();
    commit(&sub, files, true);
    let zero = git2::IndexTime::new(0, 0);
    let id = sub.head().unwrap().target().unwrap();
    let mut index = outer.index().unwrap();
    index.add(&git2::IndexEntry { ctime: zero, mtime: zero, dev: 0, ino: 0, mode: 0o160000, uid: 0, gid: 0, file_size: 0, id, flags: 0, flags_extended: 0, path: at.as_bytes().to_vec() }).unwrap();
    index.write().unwrap();
    commit(outer, &[], true);
}

/// `.lorefile` as a submodule: the repository around the space has it as one entry and knows none of its
/// files. They came with it all the same: none is used, and the new ones are in the outer repository's git
/// folder. So it is with the entry alone, and with a repository there that nobody tracks. A submodule
/// elsewhere in the space, or one that is the space, changes nothing.
#[test]
fn a_login_that_came_with_a_submodule_is_not_used() {
    let s = Scratch::new("submodule");
    for what in ["whole", "the entry alone", "its own repository alone", "elsewhere", "the space is one", "no repository around it"] {
        let top = s.0.join(what.replace(' ', "-"));
        let dir = if what == "the space is one" { top.join("lore") } else { top.clone() };
        let [login, agent, named] = served_before(&dir);
        let mut kept = top.join(".git/lorefile");
        let of_lorefile: Vec<String> = FILES.map(String::from).to_vec();
        if what == "no repository around it" {
            commit(&git2::Repository::init(dir.join(".lorefile")).unwrap(), &of_lorefile, true);
            kept = dir.join(".lorefile/.git/lorefile");
        } else {
            let outer = git2::Repository::init(&top).unwrap();
            match what {
                "elsewhere" => {
                    commit(&outer, &["ontology.yaml".into(), "customer.yaml".into()], true);
                    fs::create_dir_all(top.join("vendor")).unwrap();
                    fs::write(top.join("vendor/auth.toml"), "token = \"theirs\"\n").unwrap();
                    submodule(&outer, "vendor", &["auth.toml".into()]);
                }
                "the space is one" => submodule(&outer, "lore", &["ontology.yaml".into(), "customer.yaml".into()]),
                _ => {
                    commit(&outer, &["ontology.yaml".into(), "customer.yaml".into()], true);
                    submodule(&outer, ".lorefile", &of_lorefile);
                }
            }
            match what {
                "the entry alone" => fs::remove_file(dir.join(".lorefile/.git")).unwrap(),
                "its own repository alone" => commit(&outer, &[".lorefile".into()], false),
                _ => {}
            }
        }
        let before = FILES.map(|f| fs::read(dir.join(".lorefile").join(f)).unwrap());
        let runs = [0, 1, 2].map(|_| Run::new(&dir, &[]));
        let same = what == "elsewhere" || what == "the space is one";
        for (n, run) in runs.iter().enumerate() {
            let said = format!("{}, start {}: {:#?}", what, n + 1, run.said);
            assert_eq!((run.login() == login, run.login() == runs[0].login()), (same, true), "{}", said);
            assert_eq!((run.status("/api/summary", &login), run.status("/mcp", &agent), run.status("/mcp", &named)), if same { (200, 200, 200) } else { (401, 401, 401) }, "{}", said);
            assert_eq!(run.said.iter().filter(|l| l.starts_with("Login ")).count(), if same { 0 } else { 1 }, "{}", said);
        }
        if same {
            assert!(!kept.exists(), "{}", what);
        } else {
            assert_eq!(key(&kept.join("auth.toml"), "token"), runs[0].login(), "{}", what);
            assert!(FILES.iter().zip(&before).all(|(f, b)| fs::read(dir.join(".lorefile").join(f)).unwrap() == *b), "{}: what came with it is as it was", what);
        }
    }
}

/// The same for a waiting proposal's approvals: those in a submodule at `.lorefile` don't count, and Accept
/// says what to do.
#[test]
fn approvals_that_came_with_a_submodule_dont_count() {
    let s = Scratch::new("submodule-approvals");
    let dir = s.0.join("lore");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Supplier, fields: [bank_account] }\n    approvers: 2\n").unwrap();
    fs::write(dir.join("types/supplier.yaml"), "entity: Supplier\ndescription: Someone Acme buys from.\nproperties:\n  supplier_id: { type: string, key: true }\n  bank_account: { type: string, description: Where Acme pays them. }\n").unwrap();
    let outer = git2::Repository::init(&dir).unwrap();
    commit(&outer, &["ontology.yaml".into(), "types/supplier.yaml".into()], true);
    let space = lorefile::Space::load(&dir).unwrap();
    let op = serde_json::json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "The account on their bank page." });
    space.propose(&lorefile::Change::ops([op]), &lorefile::Note::new("Learned from the supplier's page").from_agent("restock")).unwrap();
    let rel = format!("proposals/{}.json", space.proposals().unwrap()[0].id);
    let file = dir.join(".lorefile").join(&rel);
    let mut p: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    p["approvals"] = serde_json::json!([{ "by": "Priya", "at": "2026-12-01T09:00:00Z" }]);
    fs::write(&file, serde_json::to_string_pretty(&p).unwrap()).unwrap();
    let words = || space.proposals().unwrap()[0].detail["policy"]["words"].as_str().unwrap().to_string();
    assert!(words().ends_with("1 of 2: Priya."), "{}", words());
    submodule(&outer, ".lorefile", &[rel]);
    assert!(words().ends_with("None of 2 yet."), "{}", words());
    match space.accept(&space.proposals().unwrap()[0], &lorefile::Decider::person("Sam")) {
        Err(lorefile::Error::Refused { message }) => assert_eq!(message, "This space's .lorefile is a git repository of its own, so approvals kept in it don't count: they could have come with it. Make .lorefile a plain folder that git doesn't track, then approve this again."),
        other => panic!("{:?}", other),
    }
    assert!(!fs::read_to_string(dir.join("types/supplier.yaml")).unwrap().contains("bank page"));
}

/// A clone may bring its own `.gitignore` for `.lorefile/`, which hides nothing. Then a new login is kept in
/// the git folder, as is the successor of one that was there, and Lorefile's own commits take nothing from
/// `.lorefile/` whatever it says: Settings › Commit, Start history and what Sync calls uncommitted.
#[test]
fn a_gitignore_that_hides_nothing_never_shows_a_login_to_git() {
    let s = Scratch::new("shown");
    for (tag, text, before) in [("comment", "# nothing here\n", false), ("comment-before", "# nothing here\n", true), ("tracked", "*\n", false), ("but", "*\n!auth.toml\n", true)] {
        let dir = s.0.join(tag);
        let old = if before { served_before(&dir)[0].clone() } else { String::new() };
        space(&dir);
        fs::create_dir_all(dir.join(".lorefile")).unwrap();
        fs::write(dir.join(".lorefile/.gitignore"), text).unwrap();
        let repo = git2::Repository::init(&dir).unwrap();
        commit(&repo, &["ontology.yaml".into(), "customer.yaml".into(), ".lorefile/.gitignore".into()], true);
        let logins: Vec<String> = (0..3).map(|_| Run::new(&dir, &[]).login()).collect();
        assert!(logins[0] != old && logins.iter().all(|l| *l == logins[0]), "{}: one new login, then the same", tag);
        assert_eq!(key(&dir.join(".git/lorefile/auth.toml"), "token"), logins[0], "{}", tag);
        for f in FILES {
            assert_eq!(dir.join(".lorefile").join(f).exists(), before, "{}: {}", tag, f);
        }
        // the proposals and the activity are still there for git to see: Lorefile commits none of it
        fs::create_dir_all(dir.join(".lorefile/proposals")).unwrap();
        fs::write(dir.join(".lorefile/proposals/p-1.json"), "{}").unwrap();
        fs::write(dir.join("customer.yaml"), fs::read_to_string(dir.join("customer.yaml")).unwrap() + "# a note\n").unwrap();
        let run = Run::with(&dir, &["--allow-edit"], &[]);
        let (_, st) = run.get("/api/git");
        assert_eq!(st["uncommitted"], serde_json::json!(["customer.yaml"]), "{}: {}", tag, st);
        let (code, said) = run.post("/api/git/commit", serde_json::json!({ "message": "All of it" }));
        assert_eq!(code, 200, "{}: {}", tag, said);
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        assert!(tree.get_path(Path::new("customer.yaml")).is_ok());
        assert_eq!(tree.get_path(Path::new(".lorefile")).unwrap().to_object(&repo).unwrap().as_tree().unwrap().len(), 1, "{}: the clone's .gitignore alone", tag);
        assert_eq!(run.get("/api/git").1["uncommitted"], serde_json::json!([]), "{}", tag);
    }
    // a comment, a blank line and `!.gitignore` hide as much as the line alone: the login stays
    let dir = s.0.join("a-comment");
    let [login, ..] = served_before(&dir);
    fs::write(dir.join(".lorefile/.gitignore"), "# Lorefile's own state, not ours\n\n*\n!.gitignore\n").unwrap();
    commit(&git2::Repository::init(&dir).unwrap(), &["ontology.yaml".into()], true);
    for n in 1..=3 {
        let run = Run::new(&dir, &[]);
        assert!(run.login() == login && !run.said.iter().any(|l| l.starts_with("Login ")), "start {}: {:#?}", n, run.said);
    }
    // the reason, the first time
    let dir = s.0.join("why");
    served_before(&dir);
    fs::write(dir.join(".lorefile/.gitignore"), "").unwrap();
    git2::Repository::init(&dir).unwrap();
    let line = Run::new(&dir, &[]).line("Login ").to_string();
    assert!(line.starts_with(&format!("Login   The .gitignore in {} is not Lorefile's own, so git could commit auth.toml, tokens.json, oauth.json and oauth.key: they are not used. This server's own are kept in", dir.join(".lorefile").display())), "{}", line);
    // Start history in a folder that has such a .gitignore and no repository yet
    let dir = s.0.join("start");
    served_before(&dir);
    fs::write(dir.join(".lorefile/.gitignore"), "").unwrap();
    drop(Run::with(&dir, &["--allow-edit"], &[]));
    let repo = git2::Repository::open(&dir).unwrap();
    assert!(repo.head().unwrap().peel_to_tree().unwrap().get_name(".lorefile").is_none(), "history starts without it");
}
