//! The git program on this machine as the history backend (`History` for `Shell`): today's code,
//! moved here from `edit.rs` and `branch.rs` unchanged (#54, build step 2). Every read-only question
//! runs `quiet_cmd` with the 5 s limit and the 30 s back-off; writes run `git_cmd`; Push and Pull run
//! under `net_guard`. `FAKE_GIT` swaps the program per thread in tests.

use super::{CommitAsk, DiffAsk, Entry, History, How, Ident, LogAsk, RefRow};
use crate::edit::{canon, Carried, LOREFILE_EMAIL, LOREFILE_NAME};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The git program. Tests swap it for one that is not there, per thread.
#[cfg(not(test))]
fn git_program() -> &'static str {
    "git"
}
#[cfg(test)]
thread_local! {
    pub(crate) static FAKE_GIT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}
/// Whether this test thread swapped the git program (then history runs on it, whatever backend
/// the build has).
#[cfg(test)]
pub(crate) fn faked() -> bool {
    FAKE_GIT.with(|g| g.borrow().is_some())
}
#[cfg(test)]
fn git_program() -> String {
    FAKE_GIT.with(|g| g.borrow().clone()).unwrap_or_else(|| "git".into())
}

fn git_cmd(repo: &Path) -> Command {
    let mut c = Command::new(git_program());
    c.arg("-C").arg(repo).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    forget_location(&mut c);
    c
}

/// git's own location variables. A git hook, `git rebase --exec`, an alias or a CI step can export
/// them, and the git program would then read or push another repository than the one Lorefile
/// named, while the built-in, which reads none of them, looks at the named one: Push's look (#60)
/// would clear one repository and the push send another (#54, the second security review, item
/// 2). Every git program Lorefile starts works on the repository it names, and only that one; a
/// temporary index a step sets for itself (`GIT_INDEX_FILE`) is set after this.
pub(crate) const LOCATION_VARS: [&str; 7] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE"];

fn forget_location(c: &mut Command) {
    for v in LOCATION_VARS {
        c.env_remove(v);
    }
}

/// The settings every read-only question and plumbing step turns off. `core.fsmonitor` names a
/// program git runs to learn what changed, and a folder someone sent can carry a `.git/config`
/// that names any program; `git ls-files` and `git status` honour it, so `lorefile validate` on
/// such a folder would run it. The untracked cache is turned off with it: a question never needs
/// it. `log.showSignature` makes `git log` and `git show` check a signed commit's signature with
/// the program `gpg.program` names, and a sent folder's commits can carry a signature, so the
/// page's History would run it. `protocol.allow=never`: a folder that says it is a partial clone
/// makes git fetch a missing old tree by itself during a plain read, through the program its
/// `remote.origin.uploadpack` names, an `ext::` address, `core.sshCommand` or a credential helper;
/// a question never needs a transport (`quiet_cmd` also forbids them through the environment, which
/// the folder's own `protocol.<name>.allow` can't undo). Pull's merge uses it too. Push and Pull's
/// own fetch and push need a transport, so they use `QUIET_NET`, the same less `protocol.allow`,
/// with `net_guard`. Writes (add, commit) keep the folder's own settings, as its hooks run on a
/// commit. The other ways a folder's settings start a program are turned off where they apply:
/// `PLAIN_DIFF` for a diff a person reads, `filters_off` for `git status`, `net_guard` for Push and Pull.
pub(crate) const QUIET: [&str; 8] = ["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false", "-c", "log.showSignature=false", "-c", "protocol.allow=never"];

/// `QUIET` less `protocol.allow=never`: what Push and Pull's fetch and push add first (`git_net`),
/// as they reach the shared copy. `net_guard` says which transports and programs they may use.
const QUIET_NET: [&str; 6] = ["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false", "-c", "log.showSignature=false"];

/// What every diff Lorefile shows a person adds to `git diff` and `git show`, so the folder's
/// settings start no program. `--no-ext-diff`: `diff.external`, or a driver's `command`, would run
/// a program for each file. `--no-textconv`: a `.gitattributes` line `*.yaml diff=x` and
/// `diff.x.textconv` in the folder's `.git/config` would run a program on both sides of every
/// YAML file. `--submodule=short`: `diff.submodule=diff` runs `git diff` inside a submodule, with
/// that submodule's own config (and its textconv), whatever this diff was told. A diff of ordinary
/// files reads as it did without them.
pub(crate) const PLAIN_DIFF: [&str; 4] = ["--no-color", "--no-ext-diff", "--no-textconv", "--submodule=short"];

/// `git_cmd` for a read-only question or a plumbing step: `QUIET` first, so the folder's git
/// config starts no program. No transport either: `GIT_ALLOW_PROTOCOL` set to no protocol wins
/// over any `protocol.<name>.allow` the folder's config says (git reads it before the config), and
/// `GIT_NO_LAZY_FETCH` stops a partial clone's fetch on a git that knows it (2.45 and later).
fn quiet_cmd(repo: &Path) -> Command {
    let mut c = git_cmd(repo);
    c.args(QUIET).env("GIT_ALLOW_PROTOCOL", "none").env("GIT_NO_LAZY_FETCH", "1");
    c
}

// --- Asking git with a time limit (the git-freeze fix, option B) ---
//
// Every read-only git question gets `git_wait()` (5 s); then the child is stopped, the answer is
// "git did not answer" (`GIT_SILENT`), and git is not asked about that folder again for
// `git_retry()` (30 s). After that it is asked once more and, if it answers, everything goes back
// to normal by itself. "git did not answer" is never taken for "no repository": no second
// repository is started and no save quietly stays uncommitted. Git steps that change things
// (add, commit, init, config, remote, undo's reads) keep no time limit: a commit stopped half way
// leaves `.git/index.lock` behind.

/// What a read-only git question says when git did not answer in time.
pub const GIT_SILENT: &str = "git did not answer";

/// True for the error a read-only question gives when git did not answer in time.
pub fn is_silent(e: &str) -> bool {
    e == GIT_SILENT
}

fn secs_env(name: &str, default: f64) -> std::time::Duration {
    let s = std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|s| *s > 0.0).unwrap_or(default);
    std::time::Duration::from_secs_f64(s)
}

/// How long a read-only git question may take: 5 s (`LOREFILE_GIT_WAIT`, in seconds, for tests), and
/// twelve times that while this thread asks `patiently`.
pub(crate) fn git_wait() -> std::time::Duration {
    static W: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *W.get_or_init(|| secs_env("LOREFILE_GIT_WAIT", 5.0)) * if PATIENT.get() { 12 } else { 1 }
}

thread_local! {
    static PATIENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Ask git about `dir` once more after it did not answer, without the back-off and with a minute for each
/// question: for what a start-up must not get wrong because a computer is busy (0.4.8). `None` when that
/// was tried here before and git did not answer then either, so a git that hangs holds a start up once.
#[cfg_attr(not(feature = "serve"), allow(dead_code))] // the sign-in's questions
pub(crate) fn patiently<T>(dir: &Path, ask: impl Fn() -> Result<T, super::Unasked>) -> Option<Result<T, super::Unasked>> {
    static GAVE_UP: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let dir = canon(dir);
    if GAVE_UP.lock().unwrap_or_else(|e| e.into_inner()).contains(&dir) {
        return None;
    }
    PATIENT.set(true);
    let said = ask();
    PATIENT.set(false);
    if matches!(&said, Err(super::Unasked::Failed(e)) if is_silent(e)) {
        GAVE_UP.lock().unwrap_or_else(|e| e.into_inner()).push(dir);
    }
    Some(said)
}

/// How long Lorefile stops asking about a folder git did not answer about: 30 s (`LOREFILE_GIT_RETRY`).
pub(crate) fn git_retry() -> std::time::Duration {
    static R: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *R.get_or_init(|| secs_env("LOREFILE_GIT_RETRY", 30.0))
}

/// "5 seconds", "1.5 seconds": a duration as the sentences say it.
pub(crate) fn secs_words(d: std::time::Duration) -> String {
    let s = d.as_secs_f64();
    if s.fract() == 0.0 { format!("{} second{}", s as u64, if s == 1.0 { "" } else { "s" }) } else { format!("{:.1} seconds", s) }
}

/// Why a save was refused while git does not answer: nothing was changed.
pub fn git_silent_save() -> String {
    format!("git did not answer within {}, so nothing was changed. Try again in a moment.", secs_words(git_wait()))
}

/// Folders git did not answer about, and when. A folder counts for the folders inside it and the
/// folder it lies in (the same repository); the empty path is "git itself" (`git --version`).
static SILENT: std::sync::Mutex<Vec<(PathBuf, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// git did not answer about this folder, one it lies in or one inside it, less than
/// `git_retry()` ago: Lorefile does not ask again yet.
pub fn git_silent_about(dir: &Path) -> bool {
    if PATIENT.get() {
        return false;
    }
    // the empty path asks about git itself: only git itself not answering counts for it
    let d = if dir.as_os_str().is_empty() { PathBuf::new() } else { canon(dir) };
    let mut list = SILENT.lock().unwrap_or_else(|e| e.into_inner());
    let retry = git_retry();
    list.retain(|(_, at)| at.elapsed() < retry);
    list.iter().any(|(p, _)| p.as_os_str().is_empty() || (!d.as_os_str().is_empty() && (d.starts_with(p) || p.starts_with(&d))))
}

pub(crate) fn mark_silent(dir: &Path) {
    let d = if dir.as_os_str().is_empty() { PathBuf::new() } else { canon(dir) };
    let mut list = SILENT.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(p, _)| *p != d);
    list.push((d, std::time::Instant::now()));
}

/// git answers about this folder again (tests).
#[cfg(test)]
#[cfg_attr(not(feature = "serve"), allow(dead_code))]
pub(crate) fn forget_silence(dir: &Path) {
    SILENT.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _)| *p != canon(dir));
}

/// How a command run with a time limit ended without an answer.
#[derive(Debug)]
pub(crate) enum Unanswered {
    /// Still running at the limit: stopped, and reaped in the background.
    TimedOut,
    /// It could not be started, or waiting for it failed.
    Failed(String),
}

/// Run a command for at most `wait`. Its output is read on two threads (a full pipe must not
/// stall it); a child still running at the limit is killed and reaped on a thread of its own, so
/// a child stuck in the kernel never blocks the request that asked.
pub(crate) fn run_limited(cmd: Command, wait: std::time::Duration) -> Result<std::process::Output, Unanswered> {
    run_limited_in(cmd, wait, None)
}

/// `run_limited` with `input` written to the child's stdin (on a thread of its own, so a child
/// that stops reading never blocks the request).
fn run_limited_in(mut cmd: Command, wait: std::time::Duration, input: Option<Vec<u8>>) -> Result<std::process::Output, Unanswered> {
    use std::io::Read as _;
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| Unanswered::Failed(e.to_string()))?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = std::io::Write::write_all(&mut stdin, &bytes);
        });
    }
    let read = |p: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut r) = p {
                let _ = r.read_to_end(&mut b);
            }
            b
        })
    };
    let out_t = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let err_t = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let deadline = std::time::Instant::now() + wait;
    // git usually answers in a few milliseconds: look often at first, then less
    let mut nap = std::time::Duration::from_micros(500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_t.join().unwrap_or_default();
                let stderr = err_t.join().unwrap_or_default();
                return Ok(std::process::Output { status, stdout, stderr });
            }
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                std::thread::spawn(move || {
                    let _ = child.wait();
                    let _ = out_t.join();
                    let _ = err_t.join();
                });
                return Err(Unanswered::TimedOut);
            }
            Ok(None) => {
                std::thread::sleep(nap);
                nap = (nap * 2).min(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(Unanswered::Failed(e.to_string())),
        }
    }
}

/// A read-only git question in `repo`, with the time limit and the back-off: `Err(GIT_SILENT)`
/// when git did not answer (now, or less than 30 s ago about this folder). It runs with
/// `GIT_OPTIONAL_LOCKS=0`, so `git status` never takes the index lock a commit needs.
fn ask_output(repo: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    if git_silent_about(repo) {
        return Err(GIT_SILENT.into());
    }
    let mut cmd = quiet_cmd(repo);
    cmd.args(args).env("GIT_OPTIONAL_LOCKS", "0");
    match run_limited(cmd, git_wait()) {
        Ok(o) => Ok(o),
        Err(Unanswered::TimedOut) => {
            crate::notice(&format!("warn  git did not answer `git {}` in {} within {}; not asking about that folder for {}", args.join(" "), repo.display(), secs_words(git_wait()), secs_words(git_retry())));
            mark_silent(repo);
            Err(GIT_SILENT.into())
        }
        Err(Unanswered::Failed(e)) => Err(format!("git: {}", e)),
    }
}

/// The `-c` settings that turn off every filter git's config names for `repo`, for a read-only
/// question that reads the folder's files (`git status`). A filter's `clean` (or `process`) is a
/// program git runs on a file whose size and times don't match what the index saved, which is
/// every file of a folder someone copied or unpacked; a sent folder's `.gitattributes` and
/// `.git/config` can name one for any file. No one setting turns all filters off, so each name
/// git's config knows (from any of its files) is blanked: `filter.<name>.clean=`, `.smudge=` and
/// `.process=`, and `.required=false` so git does not stop at a filter it was not let run. A name
/// with `=` in it can't be written as a `-c` setting, and one that is not UTF-8 can't be written
/// back exactly: for those this is an `Err`, and the question is not asked.
fn filters_off(repo: &Path) -> Result<Vec<String>, String> {
    let out = ask_output(repo, &["config", "-z", "--name-only", "--get-regexp", r"^filter\."])?;
    match out.status.code() {
        Some(0) => {}
        // exit code 1: no filter is set anywhere
        Some(1) => return Ok(Vec::new()),
        _ => return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
    let keys = String::from_utf8(out.stdout).map_err(|_| "a git filter's name is not UTF-8, so Lorefile can't turn it off".to_string())?;
    let mut names: Vec<&str> = Vec::new();
    for key in keys.split('\0') {
        // filter.<name>.<key>: the name is everything between the first dot and the last
        let Some((name, _)) = key.strip_prefix("filter.").and_then(|rest| rest.rsplit_once('.')) else { continue };
        if name.contains('=') {
            return Err(format!("the git filter `{}` has = in its name, so Lorefile can't turn it off", name));
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names.iter().flat_map(|n| ["clean=", "smudge=", "process=", "required=false"].map(|k| ["-c".to_string(), format!("filter.{}.{}", n, k)])).flatten().collect())
}

/// `ask_output` as text: stdout untrimmed, or git's error in words (`GIT_SILENT` when it did not answer).
pub(crate) fn ask_raw(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = ask_output(repo, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { err })
    }
}

pub(crate) fn ask(repo: &Path, args: &[&str]) -> Result<String, String> {
    ask_raw(repo, args).map(|s| s.trim().to_string())
}

/// A yes-or-no read-only question (exit code 0 is yes); `None` when git did not answer.
fn ask_ok(repo: &Path, args: &[&str]) -> Option<bool> {
    match ask_output(repo, args) {
        Ok(o) => Some(o.status.success()),
        Err(e) if is_silent(&e) => None,
        Err(_) => Some(false),
    }
}

/// The answer of a question whose exit code is 0 for yes and 1 for no. Any other code is a question git
/// could not answer, never a no.
fn yes_or_no(out: &std::process::Output, what: &str) -> Result<bool, String> {
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { format!("git {} failed", what) } else { err })
        }
    }
}

/// A git step of the branch machinery (`crate::branch`): plumbing that never touches the
/// folder's files or its index (a temporary index, `hash-object`, `commit-tree`, `update-ref`),
/// with the same time limit and back-off as a read-only question, `input` on stdin and `env` set.
/// Stopping one half way leaves nothing a person sees: objects nobody points at, and a ref that
/// moves only in the last step, so a branch is either made whole or not at all.
pub(crate) fn plumb(repo: &Path, args: &[&str], input: Option<Vec<u8>>, env: &[(&str, String)]) -> Result<String, String> {
    if git_silent_about(repo) {
        return Err(GIT_SILENT.into());
    }
    let mut cmd = quiet_cmd(repo);
    cmd.args(args).env("GIT_OPTIONAL_LOCKS", "0");
    for (k, v) in env {
        cmd.env(k, v);
    }
    match run_limited_in(cmd, git_wait(), input) {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).to_string()),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Err(if err.is_empty() { format!("git {} failed", subcommand(args)) } else { err })
        }
        Err(Unanswered::TimedOut) => {
            crate::notice(&format!("warn  git did not answer `git {}` in {} within {}; nothing was changed, and Lorefile does not ask about that folder for {}", subcommand(args), repo.display(), secs_words(git_wait()), secs_words(git_retry())));
            mark_silent(repo);
            Err(GIT_SILENT.into())
        }
        Err(Unanswered::Failed(e)) => Err(format!("git: {}", e)),
    }
}

/// `plumb` with stdout as raw bytes (a blob's text, read exactly).
pub(crate) fn plumb_bytes(repo: &Path, args: &[&str], input: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    if git_silent_about(repo) {
        return Err(GIT_SILENT.into());
    }
    let mut cmd = quiet_cmd(repo);
    cmd.args(args).env("GIT_OPTIONAL_LOCKS", "0");
    match run_limited_in(cmd, git_wait(), input) {
        Ok(o) if o.status.success() => Ok(o.stdout),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Err(if err.is_empty() { format!("git {} failed", subcommand(args)) } else { err })
        }
        Err(Unanswered::TimedOut) => {
            mark_silent(repo);
            Err(GIT_SILENT.into())
        }
        Err(Unanswered::Failed(e)) => Err(format!("git: {}", e)),
    }
}

/// Run git in `repo`; stdout untrimmed (porcelain lines start with a space).
fn git_raw(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_cmd(repo).args(args).output().map_err(|e| format!("git: {}", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("git {} failed", subcommand(args)) } else { err })
    }
}

/// The git command in `args`, past any `-c name=value` and `-C dir` before it: `commit` for
/// `-c user.name=… commit -m …`, as a person would name it.
fn subcommand<'a>(args: &[&'a str]) -> &'a str {
    let mut i = 0;
    while i < args.len() && matches!(args[i], "-c" | "-C") {
        i += 2;
    }
    args.get(i).copied().unwrap_or("")
}

pub(crate) fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    git_raw(repo, args).map(|s| s.trim().to_string())
}

/// True when git ran and said yes (exit code 0): `diff --quiet`, `check-ignore -q`.
fn git_ok(repo: &Path, args: &[&str]) -> bool {
    git_cmd(repo).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

/// Is there a git program here (#54, decision 6)? `Some(true)` it answered `--version`,
/// `Some(false)` there is none, `None` it did not answer.
///
/// On a Mac without the developer tools, `/usr/bin/git` is a stub, and running it opens a system
/// dialog asking the person to install them: an app built on the library would show that dialog to
/// someone who never asked for git. So on macOS `/usr/bin/git` is never run unless `xcode-select -p`
/// says the tools are there; any other git first on `PATH` (Homebrew's, say) is asked as everywhere.
fn probe_git() -> Option<bool> {
    if git_silent_about(Path::new("")) {
        return None;
    }
    probe_with(git_program(), cfg!(target_os = "macos"), developer_tools, version_of)
}

/// The probe's decision, with the two programs it may run passed in, so a test can watch which ran.
pub(crate) fn probe_with(program: impl AsRef<str>, mac: bool, tools: impl FnOnce() -> Option<bool>, version: impl FnOnce(&Path) -> Option<bool>) -> Option<bool> {
    let program = program.as_ref();
    if !mac {
        return version(Path::new(program));
    }
    let Some(git) = on_path(program) else { return Some(false) };
    if git == Path::new("/usr/bin/git") {
        match tools() {
            Some(true) => {}
            other => return other,
        }
    }
    version(&git)
}

/// The program `name` names: itself when it holds a `/`, else the first executable of that name on
/// `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') {
        return Some(PathBuf::from(name));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| is_program(p))
}

fn is_program(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// `<git> --version` with the time limit.
fn version_of(git: &Path) -> Option<bool> {
    let mut cmd = Command::new(git);
    cmd.arg("--version");
    forget_location(&mut cmd);
    match run_limited(cmd, git_wait()) {
        Ok(o) => Some(o.status.success()),
        Err(Unanswered::Failed(_)) => Some(false),
        Err(Unanswered::TimedOut) => {
            mark_silent(Path::new(""));
            None
        }
    }
}

/// `xcode-select -p`: whether a Mac's developer tools (and so a working `/usr/bin/git`) are there.
fn developer_tools() -> Option<bool> {
    let mut cmd = Command::new(xcode_select());
    cmd.arg("-p");
    match run_limited(cmd, git_wait()) {
        Ok(o) => Some(o.status.success()),
        Err(Unanswered::Failed(_)) => Some(false),
        Err(Unanswered::TimedOut) => None,
    }
}

#[cfg(not(test))]
fn xcode_select() -> &'static str {
    "/usr/bin/xcode-select"
}
#[cfg(test)]
thread_local! {
    /// `xcode-select`, swapped per thread in tests as `FAKE_GIT` swaps git.
    pub(crate) static FAKE_XCODE_SELECT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn xcode_select() -> String {
    FAKE_XCODE_SELECT.with(|g| g.borrow().clone()).unwrap_or_else(|| "/usr/bin/xcode-select".into())
}

/// Is there a git on this machine? Asked once per process, until it answers: `None` while it does not.
pub(crate) fn git_present() -> Option<bool> {
    #[cfg(not(test))]
    {
        static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if let Some(v) = OK.get() {
            return Some(*v);
        }
        let v = probe_git()?;
        Some(*OK.get_or_init(|| v))
    }
    #[cfg(test)]
    {
        probe_git()
    }
}

/// Paths from `git status --porcelain` that lie under `root_c`, relative to it.
pub(crate) fn status_paths(porcelain: &str, repo: &Path, root_c: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for line in porcelain.lines() {
        if line.len() < 4 {
            continue;
        }
        let mut p = line[3..].trim();
        if let Some((_, renamed_to)) = p.split_once(" -> ") {
            p = renamed_to;
        }
        let p = p.trim_matches('"');
        if let Ok(rel) = repo.join(p).strip_prefix(root_c) {
            files.push(rel.to_string_lossy().to_string());
        }
    }
    files
}

/// Three-way merge of one file with git merge-file: `ours` with the change
/// from `base` to `theirs` laid on top. `None` when the two clash.
fn merge_file(ours: &str, base: &str, theirs: &str) -> Option<String> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-undo-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).ok()?;
    let (a, b, c) = (dir.join("ours"), dir.join("base"), dir.join("theirs"));
    let written = std::fs::write(&a, ours).and(std::fs::write(&b, base)).and(std::fs::write(&c, theirs));
    let out = written.ok().and_then(|_| {
        let mut cmd = Command::new(git_program());
        forget_location(&mut cmd);
        cmd.arg("merge-file").arg("-p").arg("-q").arg(&a).arg(&b).arg(&c).stdin(Stdio::null()).output().ok()
    });
    let _ = std::fs::remove_dir_all(&dir);
    let out = out?;
    if out.status.code() == Some(0) {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

// --- Push and Pull start no program the space's own git config names ---
//
// To reach the shared copy git runs programs its config names: the ssh program, a password helper,
// a proxy, the far side's `git-upload-pack` for a folder address, a signature checker. A folder
// someone sent carries its own `.git/config` (with whatever that includes), and git takes it as if
// the person had written it. So Push and Pull take each such setting from the person's own config
// only (the system's, their global one, the environment's): for each one the space's own config
// (local or worktree) sets, git is told the person's value, or none. Hooks still run, as on a commit.

/// The settings Push and Pull read that name a program git runs on this machine, as
/// `git config --get-regexp` writes their names. A filter's `clean`, `smudge` and `process` run on
/// the files Pull's merge writes; `required` is there so a filter turned off doesn't stop it.
/// `push.gpgSign` is there so the folder can't make Push sign with the person's own key.
/// `extensions.partialClone`, `remote.<name>.promisor` and `remote.<name>.partialCloneFilter` say
/// the copy is a partial clone (`says_partial`).
const NET_KEYS: &str = r"^(core\.(sshcommand|askpass|gitproxy|alternaterefscommand)|credential\.(.*\.)?helper|gpg\.((openpgp|x509|ssh)\.)?program|gpg\.ssh\.defaultkeycommand|push\.gpgsign|filter\..*\.(clean|smudge|process|required)|extensions\.partialclone|remote\..*\.(promisor|partialclonefilter))$";

/// The ssh program Push and Pull use when the person's own config names none: it fails instead
/// of asking for a passphrase or a host key nobody can answer.
pub(crate) const BATCH_SSH: &str = "ssh -o BatchMode=yes -o ConnectTimeout=20";

/// One setting `git config --show-scope` listed: whether it is the person's own (from the
/// system's config, their global config or the environment) or the space's (its `.git/config`,
/// its worktree config and what they include), its name, and its value (`None` with no `=`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scoped {
    pub(crate) own: bool,
    pub(crate) key: String,
    pub(crate) value: Option<String>,
}

/// `git config -z --show-scope --get-regexp` read back: `scope NUL name LF value NUL` each.
pub(crate) fn parse_scoped(out: &[u8]) -> Result<Vec<Scoped>, String> {
    let text = std::str::from_utf8(out).map_err(|_| "a git setting is not UTF-8, so Lorefile can't turn it off".to_string())?;
    let mut parts = text.split('\0');
    let mut found = Vec::new();
    while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
        let (key, value) = match entry.split_once('\n') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (entry, None),
        };
        found.push(Scoped { own: matches!(scope, "system" | "global" | "command"), key: key.to_string(), value });
    }
    Ok(found)
}

/// What Push and Pull add to git: `-c` settings (after `QUIET`) and variables in its environment.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct NetGuard {
    pub(crate) config: Vec<String>,
    pub(crate) env: Vec<(&'static str, String)>,
    /// The program settings the space's own config sets that Push and Pull leave out, as git names
    /// them: a failure says so (`left_out_words`), since one may be the person's own on purpose.
    pub(crate) left_out: Vec<String>,
}

/// What the person's environment already says, which wins over any config.
pub(crate) struct NetEnv {
    /// `GIT_SSH_COMMAND` is set
    pub(crate) ssh_command: bool,
    /// `GIT_PROXY_COMMAND` is set
    pub(crate) proxy_command: bool,
    /// `SSH_ASKPASS`, which git asks when no `core.askPass` names a program
    pub(crate) ssh_askpass: Option<String>,
}

impl NetEnv {
    fn now() -> NetEnv {
        NetEnv {
            ssh_command: std::env::var_os("GIT_SSH_COMMAND").is_some(),
            proxy_command: std::env::var_os("GIT_PROXY_COMMAND").is_some(),
            ssh_askpass: std::env::var("SSH_ASKPASS").ok().filter(|s| !s.is_empty()),
        }
    }
}

/// `gpg.program` is the old name of `gpg.openpgp.program`: one setting.
fn net_key(key: &str) -> &str {
    if key == "gpg.program" {
        "gpg.openpgp.program"
    } else {
        key
    }
}

/// `credential.helper` and `credential.<address>.helper`: git asks every one in order, and an
/// empty one forgets those before it.
fn is_helper(key: &str) -> bool {
    key.starts_with("credential.") && key.ends_with(".helper")
}

/// `extensions.partialClone`, `remote.<name>.promisor` and `remote.<name>.partialCloneFilter`: each
/// says which remote a partial clone fetches what it lacks from.
fn partial_key(key: &str) -> bool {
    key == "extensions.partialclone" || (key.starts_with("remote.") && (key.ends_with(".promisor") || key.ends_with(".partialclonefilter")))
}

/// Whether `s` says the copy is a partial clone: `extensions.partialClone` names a remote, a
/// `remote.<name>.promisor` is true (written bare, it is), or a `remote.<name>.partialCloneFilter`
/// is there at all (git makes that remote a promisor whatever the filter says).
fn says_partial(s: &Scoped) -> bool {
    if !partial_key(&s.key) {
        return false;
    }
    if s.key.ends_with(".partialclonefilter") {
        return true;
    }
    match s.value.as_deref() {
        None => s.key != "extensions.partialclone",
        Some(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "false" | "no" | "off" | "0"),
    }
}

/// What a last-wins setting the space's config sets becomes when the person's config has none:
/// git's own default, or nothing.
fn net_default(key: &str, env: &NetEnv) -> String {
    match key {
        "core.askpass" => env.ssh_askpass.clone().unwrap_or_default(),
        "gpg.openpgp.program" => "gpg".into(),
        "gpg.x509.program" => "gpgsm".into(),
        "gpg.ssh.program" => "ssh-keygen".into(),
        "push.gpgsign" => "false".into(),
        k if k.starts_with("filter.") && k.ends_with(".required") => "false".into(),
        // core.alternateRefsCommand, gpg.ssh.defaultKeyCommand, a filter's clean, smudge, process
        _ => String::new(),
    }
}

/// The guard for the settings `found` lists (in git's order: system, global, local, worktree,
/// the environment's), given what the environment already says.
///
/// - `protocol.ext.allow=never` always: an `ext::` address is itself a command, and the address
///   is the space's own setting. `submodule.recurse=false`: a submodule's config is the folder's too.
/// - A last-wins setting the space sets (`core.askPass`, `core.alternateRefsCommand`, the `gpg`
///   programs, `push.gpgSign`, a filter's keys) takes the person's own last value, or `net_default`.
/// - Password helpers: when the space names one, the list is emptied (`credential.helper=`) and
///   the person's own helpers are named again, in order, each for the address it was for.
/// - The ssh program goes in `GIT_SSH_COMMAND` (unless the environment sets it): the person's own
///   `core.sshCommand`, or `BATCH_SSH`.
/// - `core.gitProxy` takes the first value that matches the host, so a `-c` can't undo the
///   space's: when the space names one, `GIT_PROXY_COMMAND` is set empty (no proxy).
///
/// A name with `=` in it can't be written as a `-c` setting: that is an `Err`. So is a space whose
/// own config says it is a partial clone (`says_partial`): git fetches what such a copy lacks by
/// itself, during a push too, from the remote that config names, with that remote's own
/// `uploadpack` (the first value wins, so a `-c` can't undo it, and `GIT_NO_LAZY_FETCH` needs git
/// 2.45). Push and Pull don't start for one.
pub(crate) fn guard_from(found: &[Scoped], env: &NetEnv) -> Result<NetGuard, String> {
    if let Some(s) = found.iter().find(|s| !s.own && says_partial(s)) {
        return Err(format!("this space's own git settings say it is a partial clone (`{}`), and git fetches what such a copy lacks through programs those settings name, so Lorefile doesn't push or pull from here; use git in a terminal", s.key));
    }
    let mut config: Vec<String> = Vec::new();
    let mut set = |key: &str, value: Option<&str>| -> Result<(), String> {
        if key.contains('=') {
            return Err(format!("this space's git setting `{}` has = in its name, so Lorefile can't turn it off and doesn't push or pull from here", key));
        }
        config.push("-c".into());
        config.push(match value {
            Some(v) => format!("{}={}", key, v),
            None => key.to_string(),
        });
        Ok(())
    };
    set("protocol.ext.allow", Some("never"))?;
    set("submodule.recurse", Some("false"))?;
    let mut done: Vec<&str> = Vec::new();
    for s in found.iter().filter(|s| !s.own) {
        let key = net_key(&s.key);
        if matches!(key, "core.sshcommand" | "core.gitproxy") || is_helper(key) || partial_key(key) || done.contains(&key) {
            continue;
        }
        done.push(key);
        match found.iter().rev().find(|o| o.own && net_key(&o.key) == key) {
            Some(own) => set(key, own.value.as_deref())?,
            None => set(key, Some(&net_default(key, env)))?,
        }
    }
    if found.iter().any(|s| !s.own && is_helper(&s.key)) {
        set("credential.helper", Some(""))?;
        for own in found.iter().filter(|s| s.own && is_helper(&s.key)) {
            set(&own.key, own.value.as_deref())?;
        }
    }
    let mut vars = Vec::new();
    if !env.ssh_command {
        let own = found.iter().rev().find(|s| s.own && s.key == "core.sshcommand").and_then(|s| s.value.clone()).filter(|v| !v.is_empty());
        vars.push(("GIT_SSH_COMMAND", own.unwrap_or_else(|| BATCH_SSH.to_string())));
    }
    if !env.proxy_command && found.iter().any(|s| !s.own && s.key == "core.gitproxy") {
        vars.push(("GIT_PROXY_COMMAND", String::new()));
    }
    // what names a program: not a partial clone's keys (refused above), `push.gpgSign` or a
    // filter's `required`
    let mut left_out: Vec<String> = Vec::new();
    for s in found.iter().filter(|s| !s.own && !partial_key(&s.key) && s.key != "push.gpgsign" && !s.key.ends_with(".required")) {
        if !left_out.contains(&s.key) {
            left_out.push(s.key.clone());
        }
    }
    Ok(NetGuard { config, env: vars, left_out })
}

/// A failed Push or Pull's words, with one more sentence when the space's own config set a program
/// setting they left out (the 0.4.3 review, eng S2): a person's own second SSH key, set in the
/// space's `.git/config`, is the likely reason, and the page says nothing else that points there.
fn left_out_words(words: String, guard: &NetGuard) -> String {
    let names: Vec<String> = guard.left_out.iter().map(|k| format!("`{}`", k)).collect();
    match names.len() {
        0 => words,
        1 => format!("{} This space's own git settings name {}, which Push and Pull don't use: if it is yours, put it in your global git config (see Share).", words, names[0]),
        _ => format!("{} This space's own git settings name {} and {}, which Push and Pull don't use: if they are yours, put them in your global git config (see Share).", words, names[..names.len() - 1].join(", "), names[names.len() - 1]),
    }
}

/// The guard for `repo` now: git lists each setting `NET_KEYS` names with where it comes from.
/// `--show-scope` needs git 2.26 (2020); an older git can't say, and nothing is sent.
fn net_guard(repo: &Path) -> Result<NetGuard, String> {
    let out = ask_output(repo, &["config", "-z", "--show-scope", "--get-regexp", NET_KEYS])?;
    let found = match out.status.code() {
        Some(0) => parse_scoped(&out.stdout)?,
        // exit code 1: none of them is set anywhere
        Some(1) => Vec::new(),
        _ => return Err(format!("git could not say where its settings come from, so nothing was sent; Push and Pull need git 2.26 or later ({})", String::from_utf8_lossy(&out.stderr).trim())),
    };
    guard_from(&found, &NetEnv::now())
}

/// Whether git reaches `url` by running `git-upload-pack` or `git-receive-pack` on this machine
/// (a folder, or a `file://` address), as git decides it (`url_is_local_not_ssh`). Over ssh they
/// run on the far side, where a NAS may need its own path; http, `git://` and a helper (`x::…`)
/// run neither. For these the space's `remote.origin.uploadpack` and `receivepack` would name the
/// program, and the first value wins, so `-c` can't undo them: Push and Pull name git's own.
pub(crate) fn runs_here(url: &str) -> bool {
    let b = url.as_bytes();
    let scheme = b.iter().enumerate().take_while(|&(i, c)| c.is_ascii_alphanumeric() || (i > 0 && matches!(c, b'+' | b'-' | b'.'))).count();
    let rest = &url[scheme..];
    if scheme > 0 && (rest.starts_with("::") || rest.starts_with("://")) {
        return rest.starts_with("://") && &url[..scheme] == "file";
    }
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    match url.find(':') {
        None => true,
        Some(colon) => drive || url.find('/').is_some_and(|slash| slash < colon),
    }
}

/// The settings that say a repository is a partial clone (`says_partial`), as `git config
/// --get-regexp` writes their names: what `far_check` asks the repository at a folder address.
const PARTIAL_KEYS: &str = r"^(extensions\.partialclone|remote\..*\.(promisor|partialclonefilter))$";

/// What runs `git-receive-pack` for an address that is a folder (`runs_here`): git's own, with the
/// far repository's own program settings turned off, since it runs on this computer with that
/// repository's config (the 0.4.3 review, eng B2). Its `core.alternateRefsCommand` (`:` is the
/// shell's no-op, so no program starts and no alternate refs are listed), `core.fsmonitor`, the
/// automatic gc after a push, and `receive.denyCurrentBranch` back at git's default (`updateInstead`
/// checks the pushed files out through that repository's filters). Its hooks still run.
const FAR_RECEIVE_PACK: &str = "--receive-pack=git -c 'core.alternateRefsCommand=: no alternate refs' -c core.fsmonitor=false -c receive.autogc=false -c receive.denyCurrentBranch=refuse receive-pack";

/// What runs `git-upload-pack` for an address that is a folder, as `FAR_RECEIVE_PACK`.
const FAR_UPLOAD_PACK: &str = "--upload-pack=git -c 'core.alternateRefsCommand=: no alternate refs' -c core.fsmonitor=false upload-pack";

/// The folder a local address names (`runs_here`): a path or a `file://` address, a leading `~/`
/// read as the home folder, and a relative one from the space's repository, where Push and Pull run.
fn local_path(repo: &Path, url: &str) -> PathBuf {
    let p = url.strip_prefix("file://").unwrap_or(url);
    let p = match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)).unwrap_or_else(|| PathBuf::from(p)),
        None => PathBuf::from(p),
    };
    if p.is_absolute() {
        p
    } else {
        repo.join(p)
    }
}

/// `path` with the part of it that exists resolved (`..` and symbolic links too), so neither can
/// hide where a folder is; the rest, which isn't there yet, as written.
fn resolved_path(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut at = path.to_path_buf();
    loop {
        if let Ok(mut out) = at.canonicalize() {
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (at.file_name().map(|f| f.to_os_string()), at.parent()) {
            (Some(f), Some(parent)) => {
                rest.push(f);
                at = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The folder a local address names, made whole as far as it exists: what the built-in transport
/// checks before it reaches a folder address.
#[cfg(feature = "git-builtin")]
pub(crate) fn far_path(repo: &Path, url: &str) -> PathBuf {
    resolved_path(&local_path(repo, url))
}

/// The git directory a local address reaches, where git looks for it (`enter_repo`): `<path>/.git`,
/// `<path>`, `<path>.git/.git`, then `<path>.git`.
fn far_git_dir(path: &Path) -> Option<PathBuf> {
    for suffix in ["/.git", "", ".git/.git", ".git"] {
        let mut c = path.as_os_str().to_os_string();
        c.push(suffix);
        let c = PathBuf::from(c);
        if c.join("HEAD").is_file() && c.join("objects").is_dir() {
            return Some(c);
        }
    }
    None
}

/// The far side of an address that is a folder (`runs_here`): `git-upload-pack` and
/// `git-receive-pack` run on this computer there, with that repository's own config, and a folder
/// someone sent can carry that repository too (the 0.4.3 review, eng B2). Refused: an address inside
/// the space's own folder (`repo`), which nobody shares to, and a repository whose own config says
/// it is a partial clone, which fetches what it lacks through programs that config names
/// (`GIT_NO_LAZY_FETCH` stops that only on git 2.45 and later). Its other program settings are
/// turned off where git runs it (`FAR_RECEIVE_PACK`, `FAR_UPLOAD_PACK`). Other addresses: `Ok`.
fn far_check(repo: &Path, url: &str) -> Result<(), String> {
    if !runs_here(url) {
        return Ok(());
    }
    let at = resolved_path(&local_path(repo, url));
    if at.starts_with(resolved_path(repo)) {
        return Err(format!("the address under Share ({}) is a folder inside this space's own folder. Lorefile doesn't push to or pull from a repository inside the space, since a folder someone sent can carry one with settings of its own: point Share at a repository outside this folder", url));
    }
    let Some(dir) = far_git_dir(&at) else { return Ok(()) };
    let out = ask_output(&dir, &["config", "-z", "--show-scope", "--get-regexp", PARTIAL_KEYS])?;
    if out.status.code() == Some(0) {
        if let Some(s) = parse_scoped(&out.stdout)?.into_iter().find(|s| !s.own && says_partial(s)) {
            return Err(format!("the repository at that address says it is a partial clone (`{}`), and git fetches what such a copy lacks through programs its settings name, so Lorefile doesn't push or pull there; use git in a terminal", s.key));
        }
    }
    Ok(())
}

/// Run git against a remote: no prompts (HTTPS and SSH both fail instead of asking), English
/// errors to read, and stopped after 90 seconds. `QUIET_NET` and `guard` first, so the space's own
/// git config starts no program (`net_guard`). Not `quiet_cmd`: that allows no transport at all.
fn git_net(repo: &Path, guard: &NetGuard, args: &[&str]) -> Result<String, String> {
    let mut cmd = git_cmd(repo);
    // `GIT_NO_LAZY_FETCH`: on git 2.45 and later, neither side fetches an object it lacks by itself
    cmd.args(QUIET_NET).args(&guard.config).args(args).env("LC_ALL", "C").env("GIT_NO_LAZY_FETCH", "1").stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in &guard.env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|e| format!("git: {}", e))?;
    let read = |p: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = p {
                let _ = r.read_to_string(&mut s);
            }
            s
        })
    };
    let out_t = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let err_t = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let deadline = std::time::Instant::now() + super::NET_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if std::time::Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("timed out".into());
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => return Err(format!("git: {}", e)),
        }
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        Err(if err.trim().is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { err.trim().to_string() })
    }
}

/// What git said when it could not reach or line up with the shared copy, in words.
pub(crate) fn in_words(err: &str, host: &str) -> String {
    let e = err.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| e.contains(n));
    if e == "timed out" {
        super::net_stopped(host, super::NET_LIMIT)
    } else if has(&["could not read username", "could not read password", "authentication failed", "permission denied (publickey", "terminal prompts disabled", "invalid username or password", "access denied", "permission to", "error: 403"]) {
        // with the built-in, a token signs in where git can't (ontology review 5, note 9)
        let token = if super::TAKES_TOKEN { ", or give a token (`lorefile push --token-stdin`)" } else { "" };
        format!("git could not sign in to {}. Push once from a terminal to set up access, or use an SSH address{}.", host, token)
    } else if has(&["host key verification failed"]) {
        format!("git does not know {} yet. Connect once from a terminal (for GitHub: ssh -T git@github.com) and accept its key, then try again.", host)
    } else if has(&["could not resolve host", "name or service not known", "nodename nor servname", "connection timed out", "operation timed out", "connection refused", "network is unreachable"]) {
        format!("could not reach {}. Check the address and the network.", host)
    } else if has(&["does not appear to be a git repository", "repository not found", "not a git repository", "no such file or directory"]) {
        "There is no repository at that address that git can reach. Create an empty repository there first, and check the address.".to_string()
    } else if has(&["couldn't find remote ref", "could not find remote ref"]) {
        "The shared copy is still empty: Push first.".to_string()
    } else if has(&["non-fast-forward", "fetch first", "[rejected]"]) {
        "The shared copy has changes this space does not have yet. Pull first, then push.".to_string()
    } else if has(&["not possible to fast-forward", "diverging", "unrelated histories"]) {
        "This space and the shared copy have both changed, so Pull cannot line them up by itself. Press Sync (or run lorefile sync): it makes your accepted changes again on top of the shared copy's and asks you only where both changed the same thing. Or merge them in a terminal (git pull), then come back.".to_string()
    } else if has(&["transport 'ext' not allowed"]) {
        "This space's own git settings give an address that is a command (ext::), and Lorefile doesn't run a command a folder's settings name. Check the address under Share.".to_string()
    } else if has(&["would be overwritten", "local changes"]) {
        "Some files here have changes that are not in history yet; commit them first, then pull.".to_string()
    } else {
        format!("git: {}", err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or(err).trim())
    }
}


// ---------------------------------------------------------------------------
// The backend
// ---------------------------------------------------------------------------

/// The tree with nothing in it: what a first Pull into a history with no commit is measured from.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// "No such ref yet" for `update-ref`'s old value.
const ZERO: &str = "0000000000000000000000000000000000000000";

/// The git program on this machine.
pub(crate) struct Shell;

/// `name <email>`, as `--author` takes it.
fn author_arg(who: &Ident) -> String {
    format!("{} <{}>", who.name, who.email)
}

/// Run a read the way `how` says.
fn read(repo: &Path, args: &[&str], how: How) -> Result<String, String> {
    match how {
        How::Asked => ask_raw(repo, args),
        How::Plain => git_raw(repo, args),
        How::Plumb => plumb(repo, args, None, &[]),
    }
}

/// A yes-or-no read the way `how` says; `None` when git did not answer.
fn read_ok(repo: &Path, args: &[&str], how: How) -> Option<bool> {
    match how {
        How::Asked | How::Plumb => ask_ok(repo, args),
        How::Plain => Some(git_ok(repo, args)),
    }
}

/// The one log format every log reads: id, short id, author, email, `%aI`, `%ar`, `%cr`, `%ct`,
/// the committer's name, parents, subject and body, each record started by RS and its head ended
/// by GS; `--name-only` files follow the GS.
const LOG_FORMAT: &str = "--format=%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%aI%x1f%ar%x1f%cr%x1f%ct%x1f%cn%x1f%P%x1f%s%x1f%b%x1d";

/// `git log` with `LOG_FORMAT` read back.
fn parse_log(raw: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for rec in raw.split('\u{1e}').filter(|r| !r.trim().is_empty()) {
        let (head, rest) = rec.split_once('\u{1d}').unwrap_or((rec, ""));
        let f: Vec<&str> = head.splitn(12, '\u{1f}').collect();
        if f.len() < 11 {
            continue;
        }
        out.push(Entry {
            id: f[0].to_string(),
            short: f[1].to_string(),
            author: f[2].to_string(),
            email: f[3].to_string(),
            at: f[4].to_string(),
            ago: f[5].to_string(),
            committed_ago: f[6].to_string(),
            time: f[7].trim().parse().unwrap_or(0),
            committer: f[8].to_string(),
            parents: f[9].split_whitespace().map(String::from).collect(),
            subject: f[10].to_string(),
            body: f.get(11).map(|b| b.to_string()).unwrap_or_default(),
            files: rest.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect(),
        });
    }
    out
}

/// The pathspecs that keep this computer's own files (`stays_here`) out of a commit of `paths`.
fn but_own(repo: &Path, paths: &[String]) -> Result<Vec<String>, String> {
    let off = filters_off(repo)?;
    let mut args: Vec<&str> = off.iter().map(String::as_str).collect();
    args.extend(["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all", "--ignore-submodules=all", "--"]);
    args.extend(paths.iter().map(|p| p.as_str()));
    Ok(ask_raw(repo, &args)?.split('\0').filter_map(|l| l.get(3..)).filter(|p| super::stays_here(repo, p)).map(|p| format!(":(exclude,top,literal){}", p)).collect())
}

impl History for Shell {
    fn name(&self) -> &'static str {
        "shell"
    }

    fn available(&self) -> Option<bool> {
        git_present()
    }

    fn root(&self, dir: &Path) -> Result<Option<PathBuf>, String> {
        match ask(dir, &["rev-parse", "--show-toplevel"]) {
            Ok(top) if top.is_empty() => Ok(None),
            Ok(top) => Ok(Some(canon(&PathBuf::from(top)))),
            Err(e) if is_silent(&e) => Err(e),
            Err(_) => Ok(None),
        }
    }

    fn ignored(&self, repo: &Path, path: &Path) -> Option<bool> {
        let d = canon(path);
        ask_ok(repo, &["check-ignore", "-q", &d.to_string_lossy()])
    }

    fn init(&self, dir: &Path, author: &Ident, first: &str) -> Result<String, String> {
        if git(dir, &["init", "-q", "-b", "main"]).is_err() {
            // git older than 2.28 has no -b
            git(dir, &["init", "-q"])?;
            let _ = git(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        }
        git(dir, &["config", "user.name", LOREFILE_NAME])?;
        git(dir, &["config", "user.email", LOREFILE_EMAIL])?;
        let mut add: Vec<String> = ["add", "-A", "--", "."].map(String::from).to_vec();
        add.extend(but_own(dir, &[".".to_string()])?);
        git(dir, &add.iter().map(|s| s.as_str()).collect::<Vec<_>>())?;
        git(dir, &["commit", "-q", "--allow-empty", &format!("--author={}", author_arg(author)), "-m", first])?;
        git(dir, &["rev-parse", "--short", "HEAD"])
    }

    fn commit(&self, repo: &Path, ask: &CommitAsk) -> Result<Option<String>, String> {
        // a whole folder (Settings › Commit) goes without this computer's own files
        let mut paths = ask.paths.to_vec();
        if paths.iter().any(|p| Path::new(p).is_dir()) {
            paths.extend(but_own(repo, ask.paths)?);
        }
        let mut add: Vec<&str> = vec!["add", "-A", "--"];
        add.extend(paths.iter().map(|p| p.as_str()));
        git(repo, &add)?;
        if ask.skip_same {
            let mut same: Vec<&str> = vec!["diff", "--cached", "--quiet", "--"];
            same.extend(paths.iter().map(|p| p.as_str()));
            if git_ok(repo, &same) {
                return Ok(None);
            }
        }
        let mut com: Vec<String> = Vec::new();
        let committer = match &ask.committer {
            Some(c) => Some(c.clone()),
            None if git(repo, &["config", "user.email"]).map(|s| s.is_empty()).unwrap_or(true) => Some(Ident::new(LOREFILE_NAME, LOREFILE_EMAIL)),
            None => None,
        };
        if let Some(c) = committer {
            com.extend(["-c".to_string(), format!("user.name={}", c.name), "-c".to_string(), format!("user.email={}", c.email)]);
        }
        com.extend(["commit".to_string(), "-q".to_string()]);
        if let Some(a) = &ask.author {
            com.push(format!("--author={}", author_arg(a)));
            // an explicit author date (a change sync replays keeps its own, #66), as `commit-tree` takes it
            if let Some((secs, off)) = a.when {
                com.push(format!("--date=@{} {}{:02}{:02}", secs, if off < 0 { '-' } else { '+' }, off.abs() / 60, off.abs() % 60));
            }
        }
        com.extend(["-m".to_string(), ask.message.to_string(), "--".to_string()]);
        com.extend(paths);
        let com_ref: Vec<&str> = com.iter().map(|s| s.as_str()).collect();
        git(repo, &com_ref)?;
        git(repo, &["rev-parse", "--short", "HEAD"]).map(Some)
    }

    fn head_name(&self, repo: &Path, how: How) -> Result<String, String> {
        read(repo, &["rev-parse", "--abbrev-ref", "HEAD"], how).map(|s| s.trim().to_string())
    }

    fn symbolic_head(&self, repo: &Path) -> Result<String, String> {
        plumb(repo, &["symbolic-ref", "-q", "HEAD"], None, &[]).map(|h| h.trim().to_string())
    }

    fn status(&self, repo: &Path, scope: &Path) -> Option<Vec<String>> {
        let root_s = scope.to_string_lossy().to_string();
        let off = filters_off(repo).ok()?;
        let mut args: Vec<&str> = off.iter().map(String::as_str).collect();
        args.extend(["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=all", "--", &root_s]);
        let out = ask_raw(repo, &args).ok()?;
        if git_silent_about(repo) {
            return None;
        }
        Some(status_paths(&out, repo, scope).into_iter().filter(|p| !super::stays_here(scope, p)).collect())
    }

    fn count(&self, repo: &Path, range: &str, first_parent: bool, scope: Option<&Path>, how: How) -> Result<u64, String> {
        let scope_s = scope.map(|s| s.to_string_lossy().to_string());
        let mut a = vec!["rev-list"];
        if first_parent {
            a.push("--first-parent");
        }
        a.extend(["--count", range]);
        if let Some(s) = &scope_s {
            a.extend(["--", s.as_str()]);
        }
        let n = read(repo, &a, how)?;
        n.trim().parse().map_err(|_| format!("git rev-list gave `{}`, not a number", n.trim()))
    }

    fn remote_url(&self, repo: &Path, how: How) -> Result<String, String> {
        read(repo, &["remote", "get-url", "origin"], how).map(|s| s.trim().to_string())
    }

    fn set_remote(&self, repo: &Path, url: &str) -> Result<(), String> {
        if git(repo, &["remote", "get-url", "origin"]).is_ok() {
            git(repo, &["remote", "set-url", "origin", url])?;
        } else {
            git(repo, &["remote", "add", "origin", url])?;
        }
        // a push address of its own (`pushurl`) would send Push elsewhere: the new address is where
        // Push goes. git says 5 when there is none.
        let _ = git(repo, &["config", "--local", "--unset-all", "remote.origin.pushurl"]);
        Ok(())
    }

    fn set_upstream(&self, repo: &Path, branch: &str) -> Result<(), String> {
        git(repo, &["branch", "-q", &format!("--set-upstream-to=origin/{}", branch)]).map(|_| ())
    }

    fn verify(&self, repo: &Path, rev: &str, how: How) -> Option<bool> {
        read_ok(repo, &["rev-parse", "--verify", "--quiet", rev], how)
    }

    fn resolve(&self, repo: &Path, rev: &str, how: How) -> Result<String, String> {
        let spec = format!("{}^{{commit}}", rev);
        let args: [&str; 4] = match how {
            How::Plumb => ["rev-parse", "-q", "--verify", &spec],
            _ => ["rev-parse", "--verify", "--quiet", &spec],
        };
        read(repo, &args, how).map(|s| s.trim().to_string())
    }

    fn tip(&self, repo: &Path, refname: &str) -> Result<Option<String>, String> {
        let out = ask_output(repo, &["rev-parse", "-q", "--verify", &format!("{}^{{commit}}", refname)])?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if yes_or_no(&out, "rev-parse")? { Ok(Some(id).filter(|t| !t.is_empty())) } else { Ok(None) }
    }

    fn short(&self, repo: &Path, id: &str, how: How) -> Result<String, String> {
        read(repo, &["rev-parse", "--short", id], how).map(|s| s.trim().to_string())
    }

    fn log(&self, repo: &Path, ask: &LogAsk, how: How) -> Result<Vec<Entry>, String> {
        let n = ask.limit.map(|n| format!("-n{}", n));
        let since = ask.since_days.map(|d| format!("--since={}.days", d));
        let scope = ask.scope.map(|s| s.to_string_lossy().to_string());
        let mut a: Vec<&str> = vec!["-c", "core.quotePath=false", "log"];
        if ask.first_parent {
            a.push("--first-parent");
        }
        if ask.merge_files {
            a.push("-m");
        }
        if ask.no_merges {
            a.push("--no-merges");
        }
        if let Some(n) = &n {
            a.push(n);
        }
        if let Some(s) = &since {
            a.push(s);
        }
        a.push(LOG_FORMAT);
        if ask.names {
            a.push("--name-only");
        }
        if ask.relative {
            a.push("--relative");
        }
        if !ask.rev.is_empty() {
            a.push(ask.rev);
        }
        if let Some(s) = &scope {
            a.extend(["--", s.as_str()]);
        }
        read(repo, &a, how).map(|raw| parse_log(&raw))
    }

    fn changed(&self, repo: &Path, from: &str, to: &str, spec: &str, relative: bool, how: How) -> Result<Vec<(char, String)>, String> {
        let mut a = vec!["-c", "core.quotePath=false", "diff-tree", "-r", "--no-renames", "--name-status", "-z"];
        if relative {
            a.push("--relative");
        }
        a.extend([from, to, "--", spec]);
        let raw = read(repo, &a, how)?;
        let parts: Vec<&str> = raw.split('\0').filter(|p| !p.is_empty()).collect();
        Ok(parts
            .chunks(2)
            .filter_map(|c| match c {
                [st, path] => Some((st.chars().next().unwrap_or('M'), path.to_string())),
                _ => None,
            })
            .collect())
    }

    fn numstat(&self, here: &Path, from: &str, to: &str, paths: &[String]) -> std::collections::HashMap<String, (Option<u64>, Option<u64>)> {
        let mut counts = std::collections::HashMap::new();
        let mut args: Vec<String> = ["-c", "core.quotePath=false", "diff-tree", "-r", "--no-renames", "--numstat", "-z", "--relative", from, to, "--"].iter().map(|s| s.to_string()).collect();
        args.extend(paths.iter().map(|p| format!(":(literal){}", p)));
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        if let Ok(raw) = ask_raw(here, &a) {
            for rec in raw.split('\0').filter(|r| !r.is_empty()) {
                let f: Vec<&str> = rec.splitn(3, '\t').collect();
                if let [add, del, path] = f[..] {
                    counts.insert(path.to_string(), (add.parse::<u64>().ok(), del.parse::<u64>().ok()));
                }
            }
        }
        counts
    }

    fn diff(&self, here: &Path, ask: &DiffAsk, how: How) -> Result<String, String> {
        let rel = ask.relative.map(|r| if r.is_empty() { "--relative".to_string() } else { format!("--relative={}", r) });
        let mut args: Vec<&str> = vec!["-c", "core.quotePath=false", if ask.from.is_some() { "diff" } else { "show" }];
        args.extend(PLAIN_DIFF);
        if ask.from.is_none() {
            args.push("--format=");
        }
        if let Some(r) = &rel {
            args.push(r);
        }
        if let Some(f) = ask.from {
            args.push(f);
        }
        args.push(ask.to);
        args.push("--");
        args.extend(ask.spec.iter().map(|s| s.as_str()));
        read(here, &args, how)
    }

    fn blob(&self, repo: &Path, rev: &str, path: &str, how: How) -> Result<Option<Vec<u8>>, String> {
        let spec = format!("{}:{}", rev, path);
        match how {
            How::Plain => {
                let out = git_cmd(repo).args(["cat-file", "blob", &spec]).output().map_err(|e| format!("git: {}", e))?;
                Ok(if out.status.success() { Some(out.stdout) } else { None })
            }
            _ => match plumb_bytes(repo, &["cat-file", "blob", &spec], None) {
                Ok(b) => Ok(Some(b)),
                Err(e) if is_silent(&e) => Err(e),
                Err(_) => Ok(None),
            },
        }
    }

    fn tracked(&self, repo: &Path, way: &[String]) -> Result<bool, String> {
        // the first part of the way, and with it all that is below: the index has no folders, so a name of
        // the way's in this list is a file, a link or a submodule
        let Some(first) = way.iter().min_by_key(|p| p.len()) else { return Ok(false) };
        let listed = plumb_bytes(repo, &["ls-files", "-z", "--", &format!(":(top,literal){}", first)], None)?;
        if listed.split(|b| *b == 0).any(|p| way.iter().any(|w| w.as_bytes() == p)) {
            return Ok(true);
        }
        // `ls-tree` lists nothing for no such path, and fails for a folder it can't read
        let Some(head) = self.tip(repo, "HEAD")? else { return Ok(false) };
        let mut args = vec!["ls-tree", "-z", "--full-tree", &head, "--"];
        args.extend(way.iter().map(|p| p.as_str()));
        // <mode> <kind> <id> TAB <path>. Asked about a folder and a file below it, git lists the folder's
        // other files too, so the names count
        let listed = plumb_bytes(repo, &args, None)?;
        let on_the_way = |l: &[u8]| -> bool {
            let Some(tab) = l.iter().position(|b| *b == b'\t') else { return false };
            l[..tab].split(|b| *b == b' ').nth(1) != Some(b"tree") && way.iter().any(|w| w.as_bytes() == &l[tab + 1..])
        };
        Ok(listed.split(|b| *b == 0).any(on_the_way))
    }

    fn has_text(&self, repo: &Path, bytes: &[u8]) -> Result<bool, String> {
        for b in super::as_git_has_it(bytes) {
            let id = plumb(repo, &["hash-object", "--no-filters", "--stdin"], Some(b), &[])?;
            if yes_or_no(&ask_output(repo, &["cat-file", "-e", id.trim()])?, "cat-file")? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn blobs(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
        let mut out = Vec::new();
        if paths.is_empty() {
            return Ok(out);
        }
        let input: String = paths.iter().map(|p| format!("{}:{}\n", rev, p)).collect();
        let raw = plumb_bytes(repo, &["cat-file", "--batch"], Some(input.into_bytes()))?;
        let mut at = 0usize;
        for _ in paths {
            let nl = raw[at..].iter().position(|b| *b == b'\n').map(|i| at + i).ok_or("git cat-file stopped early")?;
            let head = String::from_utf8_lossy(&raw[at..nl]).to_string();
            at = nl + 1;
            let f: Vec<&str> = head.split_whitespace().collect();
            if f.len() == 3 && f[1] == "blob" {
                let n: usize = f[2].parse().map_err(|_| "git cat-file: a size that is not a number")?;
                let end = at + n;
                // each text ends in a line end of git's own: without it the answer was cut short
                if end >= raw.len() {
                    return Err("git cat-file stopped early".into());
                }
                out.push(Some(raw[at..end].to_vec()));
                at = end + 1;
            } else {
                out.push(None);
            }
        }
        Ok(out)
    }

    fn merge3(&self, ours: &str, base: &str, theirs: &str) -> Option<String> {
        merge_file(ours, base, theirs)
    }

    fn carried(&self, root: &Path) -> Carried {
        match ask_raw(root, &["ls-files", "--cached", "--others", "--exclude-standard", "-t", "-z", "--", "private"]) {
            Ok(out) => crate::edit::parse_carried(&out),
            Err(_) => Carried::default(),
        }
    }

    fn can_commit(&self, repo: &Path, paths: &[String], merge: bool) -> Result<(), String> {
        // a direct save goes through `git add`, which runs the filter
        if !merge {
            return Ok(());
        }
        filtered_at(repo, "HEAD", paths, (super::NOT_ON_A_BRANCH, super::NOT_SAVED))
    }

    fn can_lay(&self, repo: &Path, rev: &str, paths: &[String]) -> Result<(), String> {
        filtered_at(repo, rev, paths, (super::NOT_IN_A_SYNC, super::NOT_SYNCED))
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_tree(&self, repo: &Path, base: &str, parents: &[&str], files: &[(String, Option<String>)], author: &Ident, committer: Option<&Ident>, message: &str) -> Result<String, String> {
        let index = scratch_path("index");
        let texts = scratch_path("texts");
        let _clean = Scratch(vec![index.clone(), texts.clone()]);
        let env = vec![("GIT_INDEX_FILE", index.to_string_lossy().to_string())];
        plumb(repo, &["read-tree", base], None, &env)?;
        let mut lines = String::new();
        let written: Vec<&(String, Option<String>)> = files.iter().filter(|(_, t)| t.is_some()).collect();
        // the texts go in as they are (a draft is read back the same way), so a file a git filter is
        // meant to change is refused before any is written (0.4.6 lane F)
        refuse_filtered(repo, &env, &written.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), (super::NOT_ON_A_BRANCH, super::NOT_SAVED))?;
        if !written.is_empty() {
            std::fs::create_dir_all(&texts).map_err(|e| format!("could not write a temporary file: {}", e))?;
            let mut paths = String::new();
            for (i, (_, t)) in written.iter().enumerate() {
                let p = texts.join(i.to_string());
                std::fs::write(&p, t.as_deref().unwrap_or("")).map_err(|e| format!("could not write a temporary file: {}", e))?;
                paths.push_str(&p.to_string_lossy());
                paths.push('\n');
            }
            let shas = plumb(repo, &["hash-object", "-w", "--no-filters", "--stdin-paths"], Some(paths.into_bytes()), &[])?;
            let shas: Vec<&str> = shas.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            if shas.len() != written.len() {
                return Err("git hash-object gave fewer ids than files".into());
            }
            for ((path, _), sha) in written.iter().zip(shas) {
                lines.push_str(&format!("100644 {}\t{}\n", sha, path));
            }
        }
        for (path, _) in files.iter().filter(|(_, t)| t.is_none()) {
            lines.push_str(&format!("0 {}\t{}\n", ZERO, path));
        }
        if !lines.is_empty() {
            plumb(repo, &["update-index", "--index-info"], Some(lines.into_bytes()), &env)?;
        }
        let tree = plumb(repo, &["write-tree"], None, &env)?.trim().to_string();
        let mut args: Vec<String> = vec!["commit-tree".into(), tree];
        for p in parents {
            args.extend(["-p".to_string(), p.to_string()]);
        }
        args.extend(["-m".to_string(), message.to_string()]);
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        plumb(repo, &a, None, &identity_env(repo, author, committer)).map(|s| s.trim().to_string())
    }

    fn tree_of(&self, repo: &Path, commit: &str) -> Result<String, String> {
        plumb(repo, &["rev-parse", &format!("{}^{{tree}}", commit)], None, &[]).map(|t| t.trim().to_string())
    }

    fn update_ref(&self, repo: &Path, refname: &str, new: &str, old: Option<&str>, message: &str) -> Result<(), String> {
        plumb(repo, &["update-ref", "-m", message, refname, new, old.unwrap_or(ZERO)], None, &[]).map(|_| ())
    }

    fn delete_ref(&self, repo: &Path, refname: &str, old: &str) -> Result<(), String> {
        plumb(repo, &["update-ref", "-d", refname, old], None, &[]).map(|_| ())
    }

    fn refs(&self, repo: &Path, patterns: &[String]) -> Result<Vec<RefRow>, String> {
        let mut args = vec!["for-each-ref", "--format=%(refname)%1f%(objectname)%1f%(authorname)%1f%(authordate:iso-strict)%1f%(contents:subject)"];
        args.extend(patterns.iter().map(|p| p.as_str()));
        let raw = plumb(repo, &args, None, &[])?;
        Ok(raw
            .lines()
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\u{1f}').collect();
                (f.len() >= 5).then(|| RefRow { name: f[0].to_string(), id: f[1].to_string(), author: f[2].to_string(), at: f[3].to_string(), subject: f[4].to_string() })
            })
            .collect())
    }

    fn merge_base(&self, repo: &Path, a: &str, b: &str) -> Result<String, String> {
        plumb(repo, &["merge-base", a, b], None, &[]).map(|s| s.trim().to_string())
    }

    fn reset_paths(&self, repo: &Path, paths: &[String]) {
        let mut reset: Vec<&str> = vec!["reset", "-q", "--"];
        reset.extend(paths.iter().map(|r| r.as_str()));
        let _ = git(repo, &reset);
    }

    fn push(&self, repo: &Path, url: &str, host: &str, _token: Option<&str>) -> Result<(), String> {
        let guard = net_guard(repo)?;
        // submodules have configs of their own, which the guard doesn't read: Push leaves them alone
        let mut args = vec!["push", "-q", "--no-recurse-submodules"];
        let urls = git(repo, &["remote", "get-url", "--push", "--all", "origin"]).unwrap_or_else(|_| url.to_string());
        for u in urls.lines() {
            far_check(repo, u.trim())?;
        }
        if urls.lines().any(|u| runs_here(u.trim())) {
            args.push(FAR_RECEIVE_PACK);
        }
        args.extend(["-u", "origin", "HEAD"]);
        git_net(repo, &guard, &args).map(|_| ()).map_err(|e| left_out_words(in_words(&e, host), &guard))
    }

    fn fetch(&self, repo: &Path, url: &str, host: &str, branch: &str, _token: Option<&str>) -> Result<(), String> {
        let guard = net_guard(repo)?;
        far_check(repo, url)?;
        let mut fetch = vec!["fetch", "-q", "--no-recurse-submodules"];
        if runs_here(url) {
            fetch.push(FAR_UPLOAD_PACK);
        }
        fetch.extend(["origin", branch]);
        git_net(repo, &guard, &fetch).map(|_| ()).map_err(|e| left_out_words(in_words(&e, host), &guard))
    }

    fn is_ancestor(&self, repo: &Path, a: &str, b: &str) -> Result<bool, String> {
        yes_or_no(&ask_output(repo, &["merge-base", "--is-ancestor", a, b])?, "merge-base")
    }

    fn pull(&self, repo: &Path, url: &str, host: &str, branch: &str, _token: Option<&str>) -> Result<(), String> {
        // fetch, then a fast-forward merge that refuses to overwrite ignored files: `pull` has no
        // --no-overwrite-ignore, and without it git replaces a person's own uncommitted rows in data/
        // (ignored, so never committed and not recoverable) with a teammate's shared file of the same name
        let guard = net_guard(repo)?;
        far_check(repo, url)?;
        let mut fetch = vec!["fetch", "-q", "--no-recurse-submodules"];
        if runs_here(url) {
            fetch.push(FAR_UPLOAD_PACK);
        }
        fetch.extend(["origin", branch]);
        git_net(repo, &guard, &fetch).map_err(|e| left_out_words(in_words(&e, host), &guard))?;
        // what it brings is looked at before any file changes: nothing in `.lorefile` or `.git`, no link
        // and no submodule. When both copies changed, the merge below says so and writes nothing
        let theirs = self.resolve(repo, "FETCH_HEAD", How::Plumb)?;
        let head = self.resolve(repo, "HEAD", How::Plumb).ok();
        if head.as_deref().map(|h| self.is_ancestor(repo, h, &theirs)).transpose()?.unwrap_or(true) {
            super::brought(self, repo, head.as_deref().unwrap_or(EMPTY_TREE), &theirs).map_err(super::not_pulled)?;
        }
        // the merge writes files and reaches nothing: `quiet_cmd` (`QUIET`'s fsmonitor, and no
        // transport, so a folder that says it is a partial clone fetches nothing through its own
        // programs), then the guard's filters and signature checker
        let merged = quiet_cmd(repo).args(&guard.config).args(["merge", "-q", "--ff-only", "--no-overwrite-ignore", &theirs]).output().map_err(|e| format!("git: {}", e))?;
        if !merged.status.success() {
            let err = String::from_utf8_lossy(&merged.stderr).trim().to_string();
            return Err(in_words(if err.is_empty() { "git merge failed" } else { &err }, host));
        }
        Ok(())
    }

    // Push's look (#60): lane P's own git questions, as it wrote them.

    fn push_urls(&self, repo: &Path, url: &str, how: How) -> Vec<String> {
        // `How::Asked` for the card: a git that doesn't answer is stopped at the read limit, and
        // the card shows the address as written (#54, fix list 3, item 2)
        let urls = read(repo, &["remote", "get-url", "--push", "--all", "origin"], how).unwrap_or_else(|_| url.to_string());
        urls.lines().map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect()
    }

    fn push_ready(&self, repo: &Path, url: &str, _token: Option<&str>) -> Result<(), String> {
        net_guard(repo)?;
        for u in self.push_urls(repo, url, How::Plain) {
            far_check(repo, &u)?;
        }
        Ok(())
    }

    fn remote_refs(&self, repo: &Path, url: &str, host: &str, _token: Option<&str>) -> Result<Vec<(String, String)>, String> {
        let guard = net_guard(repo)?;
        let mut args = vec!["ls-remote"];
        if runs_here(url) {
            args.push(FAR_UPLOAD_PACK);
        }
        args.push(url);
        let said = git_net(repo, &guard, &args).map_err(|e| in_words(&e, host))?;
        Ok(said.lines().filter_map(|line| line.split_once('\t').map(|(oid, name)| (oid.to_string(), name.trim().to_string()))).collect())
    }

    fn with_left_out(&self, repo: &Path, said: String) -> String {
        match net_guard(repo) {
            Ok(guard) => left_out_words(said, &guard),
            Err(_) => said,
        }
    }

    fn commits_held(&self, repo: &Path, ids: &[String], until: std::time::Instant) -> Result<std::collections::HashMap<String, String>, Unanswered> {
        let mut held = std::collections::HashMap::new();
        let input: String = ids.iter().map(|i| format!("{}^{{commit}}\n", i)).collect();
        let answer = ask_until(repo, &["cat-file", "--batch-check"], Some(input.into_bytes()), until)?;
        for (asked, line) in ids.iter().zip(String::from_utf8_lossy(&answer).lines()) {
            let f: Vec<&str> = line.split(' ').collect();
            if let [oid, "commit", _] = f[..] {
                held.insert(asked.to_string(), oid.to_string());
            }
        }
        Ok(held)
    }

    fn tree_blobs(&self, repo: &Path, rev: &str, until: std::time::Instant) -> Result<Vec<(String, String)>, Unanswered> {
        Ok(crate::edit::parse_tree(&ask_until(repo, &["ls-tree", "-r", "-z", "--full-tree", rev], None, until)?))
    }

    fn walk_minus(&self, repo: &Path, tip: &str, not: &[String], until: std::time::Instant) -> Result<Vec<String>, Unanswered> {
        // `^<commit>` on its own line: what every git reads from --stdin (a `--not` line needs 2.42)
        let mut input = format!("{}\n", tip);
        for t in not {
            input.push('^');
            input.push_str(t);
            input.push('\n');
        }
        let out = ask_until(repo, &["rev-list", "--stdin"], Some(input.into_bytes()), until)?;
        Ok(String::from_utf8_lossy(&out).lines().map(str::trim).filter(|c| !c.is_empty()).map(str::to_string).collect())
    }

    fn added_blobs(&self, repo: &Path, commits: &[String], scopes: &[String], until: std::time::Instant) -> Result<Vec<(String, String)>, Unanswered> {
        // `--root`: the first commit's files too, whatever `log.showRoot` says; `-m`: a merge against
        // each of its parents, the union, so what a merge resolution itself added is listed (lane L,
        // S3), with `log.diffMerges` held at `separate`, which a person's settings could make
        // `first-parent` (git before 2.31 reads `-m` as `separate` and ignores the setting)
        let mut args = vec!["-c", "log.diffMerges=separate", "log", "--no-walk=unsorted", "--stdin", "--root", "-m", "--no-renames", "--no-ext-diff", "--no-textconv", "--diff-filter=d", "--raw", "--no-abbrev", "-z", "--format=", "--"];
        args.extend(scopes.iter().map(String::as_str));
        Ok(crate::edit::parse_raw(&ask_until(repo, &args, Some(commits.join("\n").into_bytes()), until)?))
    }

    fn blob_texts(&self, repo: &Path, ids: &[String], until: std::time::Instant) -> Result<std::collections::HashMap<String, String>, Unanswered> {
        let mut texts = std::collections::HashMap::new();
        if ids.is_empty() {
            return Ok(texts);
        }
        let input: String = ids.iter().map(|i| format!("{}\n", i)).collect();
        let out = ask_until(repo, &["cat-file", "--batch"], Some(input.into_bytes()), until)?;
        let mut at = 0;
        while at < out.len() {
            let end = out[at..].iter().position(|b| *b == b'\n').map(|p| at + p).ok_or_else(|| Unanswered::Failed("git cat-file gave half an answer".into()))?;
            let head = String::from_utf8_lossy(&out[at..end]).to_string();
            at = end + 1;
            let f: Vec<&str> = head.split(' ').collect();
            let [oid, _, size] = f[..] else { return Err(Unanswered::Failed(format!("git could not read {}", head.trim()))) };
            let size: usize = size.parse().map_err(|_| Unanswered::Failed(format!("git cat-file said {}", head)))?;
            let body = out.get(at..at + size).ok_or_else(|| Unanswered::Failed("git cat-file gave half an answer".into()))?;
            texts.insert(oid.to_string(), String::from_utf8_lossy(body).to_string());
            at += size + 1;
        }
        Ok(texts)
    }

    fn merge_base_any(&self, repo: &Path, a: &str, others: &[String], until: std::time::Instant) -> Option<String> {
        let mut args = vec!["merge-base", a];
        args.extend(others.iter().map(String::as_str));
        ask_until(repo, &args, None, until).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|b| !b.is_empty())
    }
}

/// A read-only git question for Push's look (#60): `quiet_cmd`, literal pathspecs, no replace
/// objects, `input` on stdin, and stopped at `until`.
fn ask_until(repo: &Path, args: &[&str], input: Option<Vec<u8>>, until: std::time::Instant) -> Result<Vec<u8>, Unanswered> {
    let left = until.saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return Err(Unanswered::TimedOut);
    }
    let mut cmd = quiet_cmd(repo);
    cmd.arg("--literal-pathspecs").args(args).env("GIT_OPTIONAL_LOCKS", "0").env("GIT_NO_REPLACE_OBJECTS", "1");
    let out = run_limited_in(cmd, left, input)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        // the command's name, past a `-c name=value` before it
        let what = args.iter().find(|a| !a.starts_with('-') && !a.contains('=')).unwrap_or(&"");
        Err(Unanswered::Failed(if err.is_empty() { format!("git {} failed", what) } else { err }))
    }
}

/// Removes a file when dropped: the temporary index, the temporary texts.
struct Scratch(Vec<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            let _ = std::fs::remove_file(p.with_extension("lock"));
        }
    }
}

fn scratch_path(what: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::env::temp_dir().join(format!("lorefile-{}-{}-{}", what, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))
}

/// Why a filtered file is refused, and what did not happen and what to do instead.
type Refusal = (&'static str, (&'static str, &'static str));

/// `refuse_filtered` with the `.gitattributes` the commit `rev` has.
fn filtered_at(repo: &Path, rev: &str, paths: &[String], words: Refusal) -> Result<(), String> {
    let index = scratch_path("index");
    let _clean = Scratch(vec![index.clone()]);
    let env = [("GIT_INDEX_FILE", index.to_string_lossy().to_string())];
    plumb(repo, &["read-tree", rev], None, &env)?;
    refuse_filtered(repo, &env, paths, words)
}

/// `Err` in words when one of `paths` (from the top) is a file a git filter is meant to change
/// (git-crypt, Git LFS): by the folder's attributes, as `git add` reads them, or by the
/// `.gitattributes` in the temporary index `env` names (the tree a branch commit is built on).
/// `git check-attr` reads attributes and runs no program.
fn refuse_filtered(repo: &Path, env: &[(&str, String)], paths: &[String], (why, end): Refusal) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let asked: Vec<u8> = paths.iter().flat_map(|p| p.bytes().chain([0])).collect();
    for (args, env) in [(&["check-attr", "-z", "--stdin", "filter"][..], &[][..]), (&["check-attr", "--cached", "-z", "--stdin", "filter"][..], env)] {
        // <path> NUL filter NUL <value> NUL: a value that is none of git's three words names a filter
        let said = plumb(repo, args, Some(asked.clone()), env)?;
        let fields: Vec<&str> = said.split('\0').collect();
        if let Some(f) = fields.chunks_exact(3).find(|f| !matches!(f[2], "unspecified" | "unset" | "set" | "")) {
            return Err(super::filtered_words(f[0], f[2], why, end));
        }
    }
    Ok(())
}

/// Author (and committer) for `commit-tree`, as the commit paths set them: whoever made the change
/// is the author; the committer is `committer` when given, else the repository's own identity,
/// else Lorefile's.
fn identity_env(top: &Path, author: &Ident, committer: Option<&Ident>) -> Vec<(&'static str, String)> {
    let mut env = vec![("GIT_AUTHOR_NAME", author.name.clone()), ("GIT_AUTHOR_EMAIL", author.email.clone())];
    if let Some((secs, off)) = author.when {
        env.push(("GIT_AUTHOR_DATE", format!("@{} {}{:02}{:02}", secs, if off < 0 { '-' } else { '+' }, off.abs() / 60, off.abs() % 60)));
    }
    let c = match committer {
        Some(c) => c.clone(),
        None => match plumb(top, &["config", "user.email"], None, &[]) {
            Ok(e) if !e.trim().is_empty() => return env,
            _ => Ident::new(LOREFILE_NAME, LOREFILE_EMAIL),
        },
    };
    env.push(("GIT_COMMITTER_NAME", c.name));
    env.push(("GIT_COMMITTER_EMAIL", c.email));
    env
}

#[cfg(test)]
mod tests {
    /// #54, the second security review, item 2: every git program Lorefile starts has git's own
    /// location variables removed, so an exported `GIT_DIR` can't send it to another repository; a
    /// step's own temporary index is set after that and kept.
    #[test]
    fn a_git_program_never_takes_its_repository_from_the_environment() {
        let removed = |c: &Command| -> Vec<String> { c.get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().to_string()).collect() };
        for c in [git_cmd(Path::new("/srv/space")), quiet_cmd(Path::new("/srv/space"))] {
            let gone = removed(&c);
            for v in LOCATION_VARS {
                assert!(gone.iter().any(|g| g == v), "{} is not removed: {:?}", v, gone);
            }
        }
        let mut c = quiet_cmd(Path::new("/srv/space"));
        c.env("GIT_INDEX_FILE", "/tmp/lorefile-index");
        assert!(c.get_envs().any(|(k, v)| k == "GIT_INDEX_FILE" && v.is_some_and(|v| v == "/tmp/lorefile-index")), "a step's own index is kept");
    }

    use super::*;

    #[test]
    fn the_probe_never_runs_usr_bin_git_on_a_mac_without_the_developer_tools() {
        let ran = std::cell::Cell::new(false);
        let version = |_: &Path| {
            ran.set(true);
            Some(true)
        };
        assert_eq!(probe_with("/usr/bin/git", true, || Some(false), version), Some(false));
        assert!(!ran.get(), "/usr/bin/git was run though xcode-select said the tools are missing");
        assert_eq!(probe_with("/usr/bin/git", true, || None, |_| panic!("ran git")), None, "xcode-select did not answer: unknown, git not run");
        // the tools are there: /usr/bin/git works, and is asked
        assert_eq!(probe_with("/usr/bin/git", true, || Some(true), |p| Some(p == Path::new("/usr/bin/git"))), Some(true));
        // another git first on PATH (Homebrew's) is asked without xcode-select
        assert_eq!(probe_with("/opt/homebrew/bin/git", true, || panic!("asked xcode-select"), |_| Some(true)), Some(true));
        // anywhere else, as before: the program is asked by its name
        assert_eq!(probe_with("git", false, || panic!("asked xcode-select"), |p| Some(p == Path::new("git"))), Some(true));
    }

    /// On a Mac, through the thread's fake programs: `xcode-select -p` failing means no git, and
    /// the real `/usr/bin/git` (which works on a developer's Mac) is never asked.
    #[cfg(target_os = "macos")]
    #[test]
    fn on_a_mac_a_failing_xcode_select_means_no_git() {
        FAKE_GIT.with(|g| *g.borrow_mut() = Some("/usr/bin/git".into()));
        // the probe's own steps, past the back-off another test's slow git may have started
        FAKE_XCODE_SELECT.with(|g| *g.borrow_mut() = Some("/usr/bin/false".into()));
        assert_eq!(probe_with(git_program(), true, developer_tools, version_of), Some(false));
        FAKE_XCODE_SELECT.with(|g| *g.borrow_mut() = Some("/nowhere/xcode-select".into()));
        assert_eq!(probe_with(git_program(), true, developer_tools, version_of), Some(false));
        FAKE_GIT.with(|g| *g.borrow_mut() = None);
        FAKE_XCODE_SELECT.with(|g| *g.borrow_mut() = None);
    }
}
