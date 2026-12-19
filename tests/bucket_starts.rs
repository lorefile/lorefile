//! A soak of starts (#110): folders of every kind are started on an empty and on a filled bucket, one after
//! another and at the same time, killed at any moment, with lost answers and git's locks in the way, and
//! started again. What must hold is read from the files, not from the program:
//!
//! 1. a server that starts with nothing to say has the bucket's space, and the bucket has all that was on the
//!    folder's own `main`, drafts, cards, private files and lists;
//! 2. one that stops has changed nothing in its folder, nor (without a fault) in the bucket, and says what to do;
//! 3. nothing of one space ever gets into another one's bucket or folder;
//! 4. once the faults are over, a plain start works, or the message names the one step that makes it work;
//! 5. whoever was taken off a list, on a page or in a terminal, is on none at the end.
//!
//! The short version has fixed seeds. The long one: `LOREFILE_TEST_STARTS=<seconds> cargo test --locked --test
//! bucket_starts -- --nocapture`.
#![cfg(all(unix, feature = "cli", feature = "bucket"))]

#[path = "support/servers.rs"]
mod servers;
#[path = "support/bucket.rs"]
mod support;

use serde_json::{json, Value as Json};
use servers::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use support::{Act, StandIn};

static STARTS: AtomicUsize = AtomicUsize::new(0);
static KILLS: AtomicUsize = AtomicUsize::new(0);
static STOPS: AtomicUsize = AtomicUsize::new(0);

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.roll(of.len())]
    }
}

// --- folders of every kind ---------------------------------------------------------------------------------

/// The folders each round takes copies of, by name. What is in a file says which space it belongs to.
fn kinds() -> &'static BTreeMap<&'static str, PathBuf> {
    static KINDS: OnceLock<BTreeMap<&str, PathBuf>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let s = scratch("starts-kinds");
        let plain = Place { address: String::new(), env: vec![] };
        let at = |kind: &str| s.join(kind).join("hr");
        let entity = |name: &str| format!("entity: {}\ndescription: A thing.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name);
        let private = |dir: &Path, word: &str| fs::write(dir.join(format!("private/{}.yaml", word)), format!("terms:\n  - term: {} secret\n    means: Customer\n", word)).unwrap();
        let add = |dir: &Path, name: &str| assert!(command(&["team", "add", name, "--dir", dir.to_str().unwrap()], &plain).output().unwrap().status.success());
        for (kind, name, who) in [("hr", "Hr", "Harry"), ("kitchen", "Kitchen", "Kit")] {
            let dir = at(kind);
            restaurant(&dir);
            fs::remove_file(dir.join("private/glossary.yaml")).unwrap();
            fs::write(dir.join(format!("types/{}_only.yaml", kind)), entity(&format!("{}Only", name))).unwrap();
            private(&dir, kind);
            add(&dir, who);
            let claude = token(&dir, &format!("claude-{}", kind), &plain);
            let srv = Server::start(&dir, &plain);
            assert!(srv.publish("Dana", &format!("{}One", name)));
            assert_eq!(srv.draft("Sam", &format!("{}Draft", name)).0, 200);
            srv.suggest(&claude, &format!("{} word", kind));
        }
        let copy = |from: &str, to: &str| {
            copy_dir(&at(from), &at(to));
            at(to)
        };
        let ahead = copy("hr", "ahead");
        private(&ahead, "more");
        {
            let srv = Server::start(&ahead, &plain);
            assert!(srv.publish("Dana", "HrTwo") && srv.publish("Dana", "HrThree"));
            assert_eq!(srv.draft("Lee", "HrLee").0, 200);
        }
        add(&copy("hr", "people"), "Zoe");
        let fork = copy("hr", "fork");
        assert!(Server::start(&fork, &plain).publish("Dana", "HrFork"));
        // a first edit in a draft only, so main is where it was
        assert_eq!(Server::start(&copy("hr", "drafts"), &plain).draft("Ann", "HrAnn").0, 200);
        fs::remove_dir_all(copy("hr", "no-history").join(".git")).unwrap();
        // a space nobody has served yet: no history, no .lorefile
        let fresh = copy("hr", "fresh");
        fs::remove_dir_all(fresh.join(".git")).unwrap();
        fs::remove_dir_all(fresh.join(".lorefile")).unwrap();
        // the definitions are gone, and what Lorefile kept beside them is there
        let rest = at("rest");
        copy_dir(&at("kitchen").join(".lorefile"), &rest.join(".lorefile"));
        fs::create_dir_all(at("empty")).unwrap();
        ["hr", "kitchen", "ahead", "people", "fork", "drafts", "no-history", "fresh", "rest", "empty"].into_iter().map(|k| (k, at(k))).collect()
    })
}

// --- what the files say -------------------------------------------------------------------------------------

/// Everything of a folder that somebody would miss.
#[derive(Clone, Debug, Default, PartialEq)]
struct Has {
    /// Each branch's tip.
    heads: BTreeMap<String, String>,
    /// The definitions, the cards and the private files, with their text. A card by its id and what was decided.
    files: BTreeMap<String, String>,
    /// Who is on the lists: each by name and by the hash of what they sign in with.
    who: BTreeSet<(String, String)>,
    /// Of those, whom the bucket says to be removed.
    gone: BTreeSet<String>,
    log: usize,
    /// A server was killed in the middle of a step: the next one puts that right first.
    half: bool,
}

fn who(list: &str) -> Vec<(String, String)> {
    let j: Json = serde_json::from_str(list).unwrap_or(Json::Null);
    ["people", "tokens"].iter().flat_map(|k| j[*k].as_array().cloned().unwrap_or_default()).map(|e| (e["name"].as_str().unwrap().to_string(), e["hash"].as_str().unwrap().to_string())).collect()
}

/// How `current.json`'s list of who was removed names an entry of a list: its id, or what it signs in with.
fn number(list: &str, hash: &str) -> String {
    use sha2::Digest;
    let j: Json = serde_json::from_str(list).unwrap_or(Json::Null);
    let e = ["people", "tokens"].iter().flat_map(|k| j[*k].as_array().cloned().unwrap_or_default()).find(|e| e["hash"] == hash).unwrap_or_default();
    let own = e.get("id").or(e.get("hash")).and_then(Json::as_str).unwrap_or_default().to_string();
    sha2::Sha256::digest(own.as_bytes()).iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

fn read(served: &Path) -> Has {
    // a server on an empty folder lays it out as a workspace (slice B): the space in a folder of its own, the lists
    // in the served folder
    let lists = served;
    let space = servers::space_of(served);
    let dir = space.as_path();
    let mut has = Has::default();
    if dir.join(".git").exists() {
        for l in git(dir, &["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"]).lines() {
            let (n, t) = l.split_once(' ').unwrap();
            has.heads.insert(n.into(), t.into());
        }
    }
    fn walk(top: &Path, at: &Path, has: &mut Has) {
        for e in fs::read_dir(at).into_iter().flatten().flatten() {
            let rel = e.path().strip_prefix(top).unwrap().to_string_lossy().to_string();
            if e.path().is_dir() {
                if ![".git", ".lorefile/bucket", ".lorefile/examples", "data"].contains(&rel.as_str()) {
                    walk(top, &e.path(), has);
                }
            } else if e.file_name().to_string_lossy().starts_with(".lorefile-") {
                // what a write that was killed left beside its file
            } else if !rel.starts_with(".lorefile/") || rel.starts_with(".lorefile/proposals/") || rel.starts_with(".lorefile/draft-reviews/") {
                has.files.insert(rel, String::from_utf8_lossy(&fs::read(e.path()).unwrap()).into_owned());
            }
        }
    }
    walk(dir, dir, &mut has);
    for list in ["team.json", "tokens.json"] {
        let text = fs::read_to_string(lists.join(".lorefile").join(list)).unwrap_or_default();
        has.who.extend(who(&text));
        has.gone.extend(who(&text).into_iter().map(|(_, h)| format!("{}={}", h, number(&text, &h))));
    }
    has.log = fs::read_to_string(dir.join(".lorefile/activity.jsonl")).unwrap_or_default().lines().count();
    has.half = dir.join(".lorefile/bucket/trying.json").exists();
    has
}

/// What the bucket's `current.json` names, with a repository that has every branch.
struct Judge {
    git: PathBuf,
    taken: BTreeSet<String>,
}

impl Judge {
    fn new(at: &Path) -> Judge {
        fs::create_dir_all(at).unwrap();
        git(at, &["init", "-q", "--bare"]);
        Judge { git: at.to_path_buf(), taken: BTreeSet::new() }
    }

    fn bucket(&mut self, b: &StandIn) -> Option<Has> {
        use std::io::Write;
        let files = b.files();
        let now: Json = serde_json::from_slice(files.get("hr/current.json")?).unwrap();
        let get = |f: &Json| files.get(&format!("hr/{}", f.as_str().unwrap())).unwrap_or_else(|| panic!("the bucket names {} and doesn't have it", f)).clone();
        let mut has = Has::default();
        for (name, branch) in now["branches"].as_object().unwrap() {
            for p in branch["packs"].as_array().unwrap().iter().filter(|p| self.taken.insert(p.to_string())) {
                let mut c = Command::new("git").arg("-C").arg(&self.git).args(["index-pack", "--stdin", "--fix-thin"]).env("GIT_CONFIG_GLOBAL", "/dev/null").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
                c.stdin.take().unwrap().write_all(&get(p)).unwrap();
                assert!(c.wait().unwrap().success(), "{} can't be read", p);
            }
            has.heads.insert(name.clone(), branch["tip"].as_str().unwrap().to_string());
        }
        for (at, f) in now["files"].as_object().unwrap() {
            let text = String::from_utf8_lossy(&get(f)).into_owned();
            match at.as_str() {
                "team.json" | "tokens.json" => has.who.extend(who(&text)),
                at if at.starts_with("private/") => drop(has.files.insert(at.into(), text)),
                at if at.contains('/') => drop(has.files.insert(format!(".lorefile/{}", at), text)),
                _ => {}
            }
        }
        for f in git(&self.git, &["ls-tree", "-r", "--name-only", &has.heads["main"]]).lines() {
            has.files.insert(f.into(), git(&self.git, &["show", &format!("{}:{}", has.heads["main"], f)]));
        }
        has.gone = now["gone"].as_array().into_iter().flatten().filter_map(|g| g.as_str().map(str::to_string)).collect();
        has.log = now["log"].as_array().unwrap().iter().map(|p| get(&p["file"]).iter().filter(|c| **c == b'\n').count()).sum();
        Some(has)
    }

    /// The folder's commits too, so the two can be compared after they went different ways.
    fn take(&self, dir: &Path) {
        if dir.join(".git").exists() {
            git(&self.git, &["fetch", "-q", "--no-tags", dir.to_str().unwrap(), &format!("+refs/heads/*:refs/{}/*", dir.parent().unwrap().file_name().unwrap().to_string_lossy())]);
        }
    }

    fn within(&self, old: &str, new: &str) -> bool {
        Command::new("git").arg("-C").arg(&self.git).args(["merge-base", "--is-ancestor", old, new]).stderr(Stdio::null()).status().unwrap().success()
    }
}

/// Which space something is of, by the names in it.
fn space_of(has: &Has) -> Option<&'static str> {
    ["hr", "kitchen"].into_iter().find(|k| has.files.contains_key(&format!("types/{}_only.yaml", k)))
}

/// Nothing of the other space is in here.
fn unmixed(has: &Has, what: &str) {
    let Some(mine) = space_of(has) else { return };
    let (word, name) = if mine == "hr" { ("kitchen", "Kit") } else { ("hr", "Harry") };
    for (f, text) in &has.files {
        assert!(!f.contains(&format!("{}_", word)) && !f.contains(&format!("private/{}", word)) && ![format!("{} secret", word), format!("{} word", word)].iter().any(|w| text.contains(w)), "{}: {} of {} is in {}", what, f, word, mine);
    }
    assert!(!has.who.iter().any(|(n, _)| n == name || *n == format!("claude-{}", word)), "{}: {} is on the lists of {}", what, name, mine);
}

/// The bucket has all that the folder had.
fn kept(j: &Judge, had: &Has, b: &Has, off: &BTreeSet<String>, what: &str) {
    let main = &b.heads["main"];
    for (name, tip) in &had.heads {
        let there = b.heads.get(name).is_some_and(|t| j.within(tip, t)) || j.within(tip, main);
        assert!(there, "{}: the bucket has nothing of {} at {}", what, name, tip);
    }
    for (f, text) in had.files.iter().filter(|(f, _)| f.starts_with("private/") || f.starts_with(".lorefile/")) {
        let there = b.files.get(f);
        assert!(there == Some(text) || there.is_some() && f.starts_with(".lorefile/") || f.starts_with(".lorefile/draft-reviews/"), "{}: {} is not in the bucket as it was", what, f);
    }
    // (an entry is named by its number in the bucket's list of the removed)
    let removed = |h: &String| had.gone.iter().any(|g| g.split_once('=').is_some_and(|(of, n)| of == h && b.gone.contains(n)));
    for (name, hash) in had.who.iter().filter(|(_, h)| !off.contains(h) && !removed(h)) {
        assert!(b.who.iter().any(|(_, h)| h == hash), "{}: {} is not on the bucket's list ({:?})", what, name, b.who);
    }
}

// --- one start ------------------------------------------------------------------------------------------------

enum End {
    Up(Server),
    Stopped(String),
    Killed,
}

fn start(dir: &Path, place: &Place, kill: Option<Duration>) -> End {
    STARTS.fetch_add(1, SeqCst);
    if let Some(after) = kill {
        KILLS.fetch_add(1, SeqCst);
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        let mut c = command(&["serve", "--dir", dir.to_str().unwrap(), "--bucket", &place.address, "--port", "0", "--no-examples", "--allow-edit"], place).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(after);
        let _ = c.kill();
        let _ = c.wait();
        return End::Killed;
    }
    match Server::try_start(dir, place, &[]) {
        Ok(s) => End::Up(s),
        Err(e) => {
            STOPS.fetch_add(1, SeqCst);
            End::Stopped(e)
        }
    }
}

/// What a message tells a person to do. One that tells nothing fails the test.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// There is no space anywhere.
    Make,
    Again,
    /// An ordinary server there couldn't commit, as a lock was in its way.
    Commit,
    Empty,
    Delete(PathBuf),
    /// Commands for a shell, with `lorefile` in them.
    Run(String),
}

fn step(said: &str) -> Step {
    let cut = |from: &str, to: &str| said.split_once(from).and_then(|(_, r)| r.split_once(to)).map(|(p, _)| p.to_string());
    if let Some(p) = cut("Git's lock file ", " is there") {
        return Step::Delete(p.into());
    }
    if let Some(commands) = cut("To start, take them off here: ", "  They come back") {
        return Step::Run(commands);
    }
    if said.contains("Commit the change there with git") {
        return Step::Commit;
    }
    if said.contains("make a space in the folder first (lorefile init") {
        return Step::Make;
    }
    if said.contains("give --dir an empty") || said.contains("Start with an empty folder") || said.contains("start again with an empty one") || said.contains("start it with an empty folder") {
        return Step::Empty;
    }
    if said.contains("can't be reached") || said.contains("tart again") || said.contains("Try again in a moment") || said.contains("try again in a moment") {
        return Step::Again;
    }
    panic!("this says nothing a person could do: {}", said);
}

struct Folder {
    dir: PathBuf,
    /// Was up with nothing to say: what it had then is the bucket's.
    said: Vec<Has>,
    /// What it had when nothing was half done there.
    good: Has,
}

impl Folder {
    /// What is the folder's own now: the rest of a step that was cut off isn't.
    fn own(&mut self) -> Has {
        let now = read(&self.dir);
        if !now.half {
            self.good = now;
            return self.good.clone();
        }
        Has { half: true, ..self.good.clone() }
    }
}

struct Round {
    b: StandIn,
    place: Place,
    s: PathBuf,
    judge: Judge,
    folders: Vec<Folder>,
    /// What somebody was told is published.
    published: BTreeSet<String>,
    /// Whom somebody was told is taken off, by their hash, with the folder it was done in when that was in a
    /// terminal: the bucket learns of it when that folder is started.
    off: BTreeMap<String, Option<usize>>,
    n: usize,
}

impl Round {
    fn now(&mut self) -> Option<Has> {
        let now = self.judge.bucket(&self.b)?;
        unmixed(&now, "the bucket");
        Some(now)
    }

    fn off(&self) -> BTreeSet<String> {
        self.off.keys().cloned().collect()
    }

    /// Somebody works in the folder while no server of the bucket's runs there: as in an ordinary one when it
    /// is that, else in a terminal. Returns what was done.
    fn life(&mut self, i: usize, dice: &mut Dice) -> Option<String> {
        let dir = self.folders[i].dir.clone();
        let has = self.folders[i].own();
        let name = if space_of(&has)? == "hr" { "Hr" } else { "Kitchen" };
        let plain = Place { address: String::new(), env: vec![] };
        self.n += 1;
        // (a folder that knew another filling of this bucket meets it as a new one: the bucket's list counts then)
        let space = |bytes: Option<Vec<u8>>| bytes.and_then(|b| serde_json::from_slice::<Json>(&b).ok()).map(|j| j["current"]["space"].as_str().or(j["space"].as_str()).unwrap_or_default().to_string());
        let known = space(fs::read(dir.join(".lorefile/bucket/known.json")).ok()).is_some_and(|s| Some(s) == space(self.b.files().get("hr/current.json").cloned()));
        if !known && !has.half && dice.roll(2) == 0 {
            let srv = Server::try_start(&dir, &plain, &[]).ok()?;
            let word = format!("{}Life{}", name, self.n);
            return srv.publish("Dana", &word).then(|| format!("{} is published there, with no bucket", word));
        }
        let run = |op: &str, who: &str| command(&["team", op, who, "--dir", dir.to_str().unwrap()], &plain).output().unwrap().status.success();
        let people = who(&fs::read_to_string(dir.join(".lorefile/team.json")).unwrap_or_default());
        match people.is_empty() || dice.roll(2) == 0 {
            true => {
                let who = format!("{} Guest {}", name, "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().nth(self.n % 26).unwrap());
                run("add", &who).then(|| format!("{} is added there in a terminal", who))
            }
            false => {
                let (who, hash) = dice.one(&people).clone();
                run("remove", &who).then(|| {
                    // (a folder that isn't the bucket's yet has nothing to say about the bucket's list)
                    if known {
                        self.off.insert(hash, Some(i));
                    }
                    format!("{} is removed there in a terminal{}", who, if known { "" } else { ", with no bucket" })
                })
            }
        }
    }

    /// A folder is started, alone, and what became of it is looked at.
    fn alone(&mut self, i: usize, kill: Option<Duration>, faults: bool, work: bool, what: &str) -> Option<Step> {
        let dir = self.folders[i].dir.clone();
        let (had, before) = (self.folders[i].own(), self.b.files().get("hr/current.json").cloned());
        self.judge.take(&dir);
        let end = start(&dir, &self.place, kill);
        self.after(i, &had, end, (!faults).then_some(before), work, what)
    }

    fn after(&mut self, i: usize, had: &Has, end: End, bucket: Option<Option<Vec<u8>>>, work: bool, what: &str) -> Option<Step> {
        let dir = self.folders[i].dir.clone();
        match end {
            End::Killed => None,
            End::Stopped(said) => {
                let has = read(&dir);
                unmixed(&has, what);
                // the first save may be in the bucket: the history it began with has to stay
                let unsure = said.contains("whether it went in") && had.heads.is_empty();
                if !had.half && !unsure {
                    assert_eq!(space_of(&has), space_of(had), "{}: it stopped, and the folder is another: {}", what, said);
                    assert_eq!(&has, had, "{}: it stopped, and the folder changed: {}", what, said);
                }
                if let Some(before) = bucket {
                    assert_eq!(self.b.files().get("hr/current.json").cloned(), before, "{}: it stopped, and the bucket changed: {}", what, said);
                }
                Some(step(&said))
            }
            End::Up(srv) => {
                let problem = srv.http("GET", "/api/storage", &[("Authorization", &format!("Bearer {}", TOKEN))], None).1["problem"].as_str().map(str::to_string);
                unmixed(&read(&dir), what);
                if let Some(said) = &problem {
                    // people can read what is here, and it says what to do
                    assert!(space_of(had).is_none_or(|s| Some(s) == space_of(&read(&dir))), "{}: the folder is another: {}", what, said);
                    if bucket.is_some() {
                        return Some(step(said));
                    }
                }
                if problem.is_none() {
                    let now = self.now().unwrap_or_else(|| panic!("{}: it is up, and the bucket is empty", what));
                    let has = read(&dir);
                    unmixed(&has, what);
                    assert_eq!(space_of(&has), space_of(&now), "{}: up with another space than the bucket's", what);
                    assert!(space_of(had).is_none_or(|s| Some(s) == space_of(&now)), "{}: a folder of another space is up", what);
                    self.judge.take(&dir);
                    kept(&self.judge, had, &now, &self.off(), what);
                    // what was done in a terminal here is the bucket's now
                    let back: Vec<_> = self.off.iter().filter(|(h, at)| (at.is_none() || **at == Some(i)) && now.who.iter().any(|(_, w)| w == *h)).collect();
                    assert!(back.is_empty(), "{}: back on the bucket's list: {:?} {:?}", what, back, now.who);
                    self.off.values_mut().filter(|at| **at == Some(i)).for_each(|at| *at = None);
                    self.folders[i].said.push(had.clone());
                }
                if work {
                    self.n += 1;
                    let name = format!("{}W{}", if space_of(&read(&dir)) == Some("kitchen") { "Kitchen" } else { "Hr" }, self.n);
                    // sometimes the server dies in the middle of it
                    let dies = (self.n % 3 == 0).then(|| Duration::from_millis((self.n as u64 * 7919) % 400));
                    let (pid, cookie) = (srv.child.id().to_string(), srv.cookie());
                    let said = std::thread::scope(|t| {
                        let said = t.spawn(|| {
                            let sent = |path: &str, body: Json| srv.http("POST", path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", "Dana"), ("Cookie", &cookie)], Some(&body)).0;
                            sent("/api/create", json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: Made by Dana.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name) })) == 200 && sent("/api/draft/publish", json!({})) == 200
                        });
                        if let Some(after) = dies {
                            std::thread::sleep(after);
                            KILLS.fetch_add(1, SeqCst);
                            let _ = Command::new("kill").args(["-9", &pid]).status();
                        }
                        said.join().unwrap()
                    });
                    if said {
                        self.published.insert(name);
                    }
                }
                None
            }
        }
    }

    fn fill(&mut self, dice: &mut Dice) {
        let kind = *dice.one(&["hr", "ahead", "kitchen", "drafts"]);
        let dir = self.s.join(format!("first{}/hr", self.folders.len()));
        copy_dir(&kinds()[kind], &dir);
        self.folders.push(Folder { dir, said: vec![], good: Has::default() });
        assert_eq!(self.alone(self.folders.len() - 1, None, false, dice.roll(2) == 0, "the first one"), None);
    }
}

fn round(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    (0..8).for_each(|_| {
        dice.roll(2);
    });
    let (b, s) = (StandIn::start(), scratch(&format!("starts-{}", seed)));
    let mut r = Round { place: Place::of(&b), judge: Judge::new(&s.join("judge")), b, s: s.clone(), folders: vec![], published: BTreeSet::new(), off: BTreeMap::new(), n: 0 };
    if dice.roll(5) < 3 {
        r.fill(&mut dice);
    }
    let mut story = vec![format!("seed {}, the bucket {}", seed, if r.folders.is_empty() { "empty" } else { "filled" })];
    let names: Vec<&str> = kinds().keys().copied().collect();
    for i in 0..2 + dice.roll(3) {
        let kind = *dice.one(&names);
        let dir = s.join(format!("{}-{}/hr", i, kind));
        if kind != "empty" {
            copy_dir(&kinds()[kind], &dir);
        }
        r.folders.push(Folder { dir, said: vec![], good: Has::default() });
    }
    let what = |story: &[String]| story.join("\n  ");
    for _ in 0..5 + dice.roll(5) {
        // what gets in the way this time
        let faults = match dice.roll(4) {
            0 => {
                let (n, act) = (1 + dice.roll(25), *dice.one(&[Act::Cut, Act::DoAndCut, Act::Say(429), Act::Say(503)]));
                let dark = dice.roll(2) == 0;
                r.b.rule(move |c| if c.n == n || dark && c.n > n { act } else { Act::Do });
                story.push(format!("call {}{}: {:?}", n, if dark { " and all after it" } else { "" }, act));
                true
            }
            1 => {
                r.b.lose_the_next_swap();
                story.push("the next swap's answer is lost, and then silence".into());
                true
            }
            _ => false,
        };
        // somebody empties the bucket and fills it with another space, or with this one again
        if !faults && dice.roll(12) == 0 && r.now().is_some() {
            r.b.files().keys().for_each(|f| r.b.remove(f));
            r.published.clear();
            r.off.clear();
            r.folders.iter_mut().for_each(|f| f.said.clear());
            r.judge = Judge::new(&s.join(format!("judge-{}", r.n)));
            r.fill(&mut dice);
            story.push("the bucket is emptied, and filled anew".into());
        }
        let pick = |r: &Round, dice: &mut Dice| dice.roll(r.folders.len());
        let i = pick(&r, &mut dice);
        let name = |r: &Round, i: usize| r.folders[i].dir.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        match dice.roll(8) {
            0 if !servers::space_of(&r.folders[i].dir).join(".lorefile/bucket/trying.json").exists() => {
                let _ = fs::remove_dir_all(servers::space_of(&r.folders[i].dir).join(".lorefile/bucket"));
                // what was done there since is for its own list now
                r.off.retain(|_, at| *at != Some(i));
                story.push(format!("{} forgets its bucket", name(&r, i)));
            }
            2 | 3 => {
                if let Some(done) = r.life(i, &mut dice) {
                    story.push(format!("{}: {}", name(&r, i), done));
                }
            }
            1 if servers::space_of(&r.folders[i].dir).join(".git").exists() => {
                let lock = *dice.one(&["index.lock", "HEAD.lock", "refs/heads/main.lock"]);
                fs::write(servers::space_of(&r.folders[i].dir).join(".git").join(lock), "").unwrap();
                story.push(format!("a killed git leaves {} in {}", lock, name(&r, i)));
            }
            _ => {}
        }
        let kill = |dice: &mut Dice| (dice.roll(3) == 0).then(|| Duration::from_millis(20 + dice.roll(900) as u64));
        if dice.roll(3) == 0 && r.folders.len() > 1 {
            let mut j = pick(&r, &mut dice);
            if i == j {
                j = (i + 1) % r.folders.len();
            }
            let (ki, kj, gap) = (kill(&mut dice), kill(&mut dice), Duration::from_millis(dice.roll(200) as u64));
            story.push(format!("{} and {} start at once, {:?} apart, killed after {:?} and {:?}", name(&r, i), name(&r, j), gap, ki, kj));
            println!("{}", story.last().unwrap());
            let dirs = [r.folders[i].dir.clone(), r.folders[j].dir.clone()];
            let had = [i, j].map(|f| r.folders[f].own());
            dirs.iter().for_each(|d| r.judge.take(d));
            let place = r.place.clone();
            let (a, c) = std::thread::scope(|t| {
                let a = t.spawn(|| start(&dirs[0], &place, ki));
                std::thread::sleep(gap);
                (start(&dirs[1], &place, kj), a.join().unwrap())
            });
            r.after(j, &had[1], a, None, false, &what(&story));
            r.after(i, &had[0], c, None, false, &what(&story));
        } else {
            let (k, work) = (kill(&mut dice), dice.roll(2) == 0);
            story.push(format!("{} starts{}{}", name(&r, i), k.map(|k| format!(", killed after {:?}", k)).unwrap_or_default(), if work { ", and Dana publishes" } else { "" }));
            println!("{}", story.last().unwrap());
            r.alone(i, k, faults, work, &what(&story));
        }
        r.b.well();
        r.now();
    }
    // the faults are over: each folder starts, or says the one step that makes it
    story.push("the faults are over".into());
    for i in 0..r.folders.len() {
        let name = r.folders[i].dir.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        story.push(format!("{} starts", name));
        let mut steps = Vec::new();
        while let Some(step) = r.alone(i, None, false, false, &what(&story)) {
            story.push(format!("it says: {:?}", step));
            // one step for each thing that is in the way: two locks, two people
            assert!(steps.len() < 5 && (step != Step::Again || !steps.contains(&step)), "{}", what(&story));
            match &step {
                Step::Again => {}
                Step::Commit => {
                    for lock in ["index.lock", "HEAD.lock", "refs/heads/main.lock"] {
                        let _ = fs::remove_file(servers::space_of(&r.folders[i].dir).join(".git").join(lock));
                    }
                    commit_by_hand(&r.folders[i].dir, "By hand");
                }
                Step::Make => {
                    assert!(r.now().is_none(), "{}", what(&story));
                    break;
                }
                Step::Delete(p) => fs::remove_file(p).unwrap(),
                Step::Run(commands) => {
                    let o = shell(commands, &r.place);
                    assert!(o.status.success(), "{}: {}", what(&story), String::from_utf8_lossy(&o.stderr));
                }
                Step::Empty => {
                    if r.now().is_some() {
                        r.folders.push(Folder { dir: r.s.join(format!("instead-{}/hr", i)), said: vec![], good: Has::default() });
                        assert_eq!(r.alone(r.folders.len() - 1, None, false, false, &what(&story)), None, "{}: an empty folder didn't work either", what(&story));
                    }
                    break;
                }
            }
            steps.push(step);
        }
    }
    // and whatever was said to be saved, at any time, is there
    if let Some(now) = r.now() {
        let back: Vec<_> = now.who.iter().filter(|(_, h)| r.off.get(h).is_some_and(Option::is_none)).collect();
        assert!(back.is_empty(), "{:?} came back: {}", back, what(&story));
        let said: Vec<Has> = r.folders.iter().flat_map(|f| f.said.clone()).collect();
        said.iter().for_each(|had| kept(&r.judge, had, &now, &r.off(), &what(&story)));
        for name in &r.published {
            assert!(now.files.values().any(|t| t.contains(&format!("entity: {}\n", name))), "{} was published: {}", name, what(&story));
        }
        whole(&r.judge.git);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn every_start_goes_on_or_stops_with_nothing_changed() {
    kinds();
    let long: Option<u64> = std::env::var("LOREFILE_TEST_STARTS").ok().and_then(|v| v.parse().ok());
    let first: u64 = std::env::var("LOREFILE_TEST_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let (next, until) = (AtomicUsize::new(first as usize), Instant::now() + Duration::from_secs(long.unwrap_or(0)));
    let failed = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|t| {
        for _ in 0..4 {
            t.spawn(|| {
                while !failed.load(SeqCst) {
                    let seed = next.fetch_add(1, SeqCst) as u64;
                    if long.map_or(seed >= first + 12, |_| Instant::now() > until) {
                        return;
                    }
                    if let Err(e) = std::panic::catch_unwind(|| round(seed)) {
                        failed.store(true, SeqCst);
                        std::panic::resume_unwind(e);
                    }
                }
            });
        }
    });
    println!("{} rounds, {} starts, {} of them killed, {} stopped by themselves", next.load(SeqCst) - first as usize, STARTS.load(SeqCst), KILLS.load(SeqCst), STOPS.load(SeqCst));
}

/// #118: a server runs out of open files halfway through filling an empty folder (made so in a debug build by
/// `LOREFILE_TEST_BUCKET_FAULT`): the definitions are laid, and one of the lists. It stops and says why, and
/// the folder is empty again. When it is out of open files while it empties the folder too, the folder stays
/// marked as half filled. Either way the next start opens the bucket's space, as a start that was never cut off.
#[test]
fn a_start_cut_off_halfway_through_filling_is_put_right() {
    let (b, s) = (StandIn::start(), scratch("starts-cut"));
    let place = Place::of(&b);
    let first = s.join("first/hr");
    copy_dir(&kinds()["hr"], &first);
    drop(Server::start(&first, &place));
    let whole = s.join("whole/hr");
    drop(Server::start(&whole, &place));
    let mine = |has: Has| (has.heads, has.files, has.who, has.log);
    assert!(space_of(&read(&whole)) == Some("hr"));
    for (fault, emptied) in [("fill:5", true), ("fill:5,empty:99", false)] {
        let dir = s.join(format!("{}/hr", fault.replace([':', ','], "-")));
        let mut cut = place.clone();
        cut.env.push(("LOREFILE_TEST_BUCKET_FAULT".into(), fault.into()));
        let said = Server::try_start(&dir, &cut, &[]).err().unwrap_or_else(|| panic!("{}: it started", fault));
        assert!(said.contains("Too many open files"), "{}: the reason is missing: {}", fault, said);
        match emptied {
            true => assert_eq!(read(&dir), Has::default(), "{}: the folder is not empty again: {}", fault, said),
            false => {
                assert!(said.contains("the next start empties it first"), "{}: {}", fault, said);
                let has = read(&dir);
                assert!(has.half && has.files.contains_key("ontology.yaml"), "{}: {:?}", fault, has);
            }
        }
        let srv = Server::try_start(&dir, &place, &[]).unwrap_or_else(|e| panic!("{}: the next start: {}", fault, e));
        assert_eq!(srv.http("GET", "/api/storage", &[("Authorization", &format!("Bearer {}", TOKEN))], None).1["problem"], Json::Null, "{}", fault);
        drop(srv);
        assert_eq!(mine(read(&dir)), mine(read(&whole)), "{}: the next start has another folder", fault);
    }
    let _ = fs::remove_dir_all(&s);
}
