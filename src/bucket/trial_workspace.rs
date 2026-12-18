//! TRIAL, not the feature. The slice B spec (`specs/2026-12-18-workspace-in-a-bucket.md`, a workspace of several
//! spaces kept in one bucket) tried on the stand-in bucket before any of it is built, as #110 was tried before it.
//!
//! What it stands on: a workspace in a bucket is today's `Home` once for each space. The first space stays where a
//! one-space bucket keeps it today (`acme/current.json`), with the workspace's people, tokens and connections in it;
//! each other space has a `current.json` of its own at `acme/spaces/<number>/`. The one step on the bucket that slice B
//! adds, putting a space on the workspace's list, is a probe here (`add_space`): one swap of the first space's
//! `current.json`, where the list is a plain name (`spaces.json`) that a Lorefile without slice B keeps and leaves alone.
//!
//! What it does not try: the build's own pieces (one lock for the workspace's folder, the lists in the workspace's
//! `.lorefile/`, which space a request is in). Each server here is one `Home` per space, side by side.
//!
//! Run: `cargo test --lib bucket::trial_workspace -- --nocapture --test-threads=1`. Each run prints one line.

use super::current::{file_for, print};
use super::home::Home;
use super::stand_in::{Act, StandIn};
use super::{google, Bucket, Fail, Got, Moved};
use crate::team;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The workspace's id, its first space's id, and where both are in the bucket.
const FIRST: &str = "acme";
const LIMIT: Duration = Duration::from_secs(5);
/// What the lists' files and the files only the first space keeps are called in a `current.json`.
const LISTS: [&str; 6] = ["team.json", "tokens.json", "oauth.json", "sign-out", "team-seen.json", "tokens-used.json"];

fn nothing(_: Moved) {}

fn pause() {
    std::thread::sleep(Duration::from_millis(20));
}

fn scratch(tag: &str) -> PathBuf {
    let at = std::env::temp_dir().join(format!("lorefile-trial-ws-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    crate::edit::canon(&at)
}

/// A number nobody else has, for a space's place in the bucket.
fn number() -> String {
    let mut n = [0u8; 8];
    getrandom::getrandom(&mut n).unwrap();
    n.iter().map(|b| format!("{:02x}", b)).collect()
}

/// One space's working copy and its place in the bucket: `acme/` for the first, `acme/spaces/<number>/` for another.
fn open(url: &str, dir: &Path, prefix: &str) -> Result<Home, String> {
    Home::with(dir, format!("gs://restaurant/{}", prefix.trim_end_matches('/')), Box::new(google::Google::at(url, prefix)))
}

fn shelf(url: &str) -> google::Google {
    google::Google::at(url, &format!("{}/", FIRST))
}

fn fetch(b: &dyn Bucket, name: &str) -> Result<Vec<u8>, String> {
    for _ in 0..100 {
        match b.get(name, None, LIMIT) {
            Ok(Got::File { bytes, .. }) => return Ok(bytes),
            Ok(_) => return Err(format!("{} is not there", name)),
            Err(Fail::Busy(_) | Fail::Unreachable(_)) => pause(),
            Err(e) => return Err(format!("{}: {:?}", name, e)),
        }
    }
    Err(format!("{}: no answer", name))
}

/// The workspace's spaces other than the first, as the bucket lists them: id → place inside the workspace.
fn spaces(b: &dyn Bucket) -> Result<BTreeMap<String, String>, String> {
    let current: Json = serde_json::from_slice(&fetch(b, "current.json")?).map_err(|e| e.to_string())?;
    let Some(file) = current["files"]["spaces.json"].as_str() else { return Ok(BTreeMap::new()) };
    let list: Json = serde_json::from_slice(&fetch(b, file)?).map_err(|e| e.to_string())?;
    Ok(list["spaces"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Added {
    Yes,
    /// The id is somebody else's space already.
    Taken,
}

/// PROBE of slice B's one new step on the bucket: the space `id`, whose own `current.json` is at `spaces/<number>/`
/// already, goes on the workspace's list with one swap of the first space's `current.json`. Everything else in that
/// file is left as it is. A swap whose answer was lost is found on the list at the next look.
fn add_space(b: &dyn Bucket, id: &str, number: &str, swaps: &AtomicUsize) -> Result<Added, String> {
    let mine = format!("spaces/{}", number);
    for _ in 0..400 {
        let (generation, bytes) = match b.get("current.json", None, LIMIT) {
            Ok(Got::File { generation, bytes }) => (generation, bytes),
            Ok(_) => return Err("the first space has no current.json".into()),
            Err(Fail::Busy(_) | Fail::Unreachable(_)) => {
                pause();
                continue;
            }
            Err(e) => return Err(format!("{:?}", e)),
        };
        let mut current: Json = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let mut list = match current["files"]["spaces.json"].as_str() {
            Some(file) => serde_json::from_slice::<Json>(&fetch(b, file)?).map_err(|e| e.to_string())?,
            None => json!({ "first": FIRST, "spaces": {} }),
        };
        match list["spaces"][id].as_str() {
            Some(n) if n == mine => return Ok(Added::Yes),
            Some(_) => return Ok(Added::Taken),
            None if id == FIRST => return Ok(Added::Taken),
            None => {}
        }
        list["spaces"][id] = json!(mine);
        let text = serde_json::to_vec_pretty(&list).unwrap();
        let file = file_for("spaces.json", &print(&text));
        match b.put(&file, &text, 0, LIMIT) {
            // (there already: a file is named by what it holds)
            Ok(_) | Err(Fail::Moved) => {}
            Err(Fail::Busy(_) | Fail::Unreachable(_)) => {
                pause();
                continue;
            }
            Err(Fail::Refused(e)) => return Err(e),
        }
        current["files"]["spaces.json"] = json!(file);
        swaps.fetch_add(1, SeqCst);
        match b.put("current.json", &serde_json::to_vec_pretty(&current).unwrap(), generation, LIMIT) {
            Ok(_) => return Ok(Added::Yes),
            Err(Fail::Moved | Fail::Busy(_) | Fail::Unreachable(_)) => pause(),
            Err(Fail::Refused(e)) => return Err(e),
        }
    }
    Err("never had a turn".into())
}

/// PROBE of making a space in a workspace: its own `current.json` first, at a number nobody else has (today's first
/// save into an empty place), then onto the list. A space that lost the race for its id is left in the bucket, on no
/// list, read by nobody.
fn make_space(url: &str, dir: &Path, id: &str, swaps: &AtomicUsize) -> Result<(Added, String, Home), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).map_err(|e| e.to_string())?;
    let n = number();
    let home = open(url, dir, &format!("{}/spaces/{}/", FIRST, n))?;
    let added = add_space(&shelf(url), id, &n, swaps)?;
    Ok((added, n, home))
}

/// A publish in one space: a new entity, committed on `main`, saved before it is said to be.
fn publish(home: &Home, dir: &Path, name: &str) -> Result<(), String> {
    home.write(&nothing, |_| {
        let rel = format!("types/{}.yaml", name.to_lowercase());
        std::fs::create_dir_all(dir.join("types")).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(&rel), format!("entity: {}\ndescription: Made in the trial.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name)).map_err(|e| e.to_string())?;
        crate::edit::commit_files(dir, &[rel], &format!("Add {}", name), "Sam via page").map(|_| ())
    })?
}

/// A person added to the workspace's team, through its first space, whose `current.json` keeps the lists.
fn add_person(home: &Home, lists: &Path, name: &str) -> Result<(), String> {
    home.write(&nothing, |_| team::add(lists, name).map(|_| ()).map_err(|e| e.to_string()))?
}

/// The entities a working copy has.
fn entities(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir.join("types")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".yaml").map(str::to_string)).collect()
}

/// What a request was told.
#[derive(Default)]
struct Told {
    /// (space, what) said to be saved.
    saved: Vec<(String, String)>,
    /// (space, what, why) said not to be.
    not: Vec<(String, String, String)>,
}

impl Told {
    fn note(m: &Mutex<Told>, space: &str, what: &str, done: Result<(), String>) {
        let mut t = m.lock().unwrap();
        match done {
            Ok(()) => t.saved.push((space.into(), what.into())),
            Err(why) => t.not.push((space.into(), what.into(), why)),
        }
    }

    fn saved_in(&self, space: &str) -> BTreeSet<String> {
        self.saved.iter().filter(|(s, _)| s == space).map(|(_, w)| w.to_lowercase()).collect()
    }

    /// Said not to be saved, for sure: never in the bucket. ("Can't say whether it went in" may be either.)
    fn surely_not_in(&self, space: &str) -> BTreeSet<String> {
        self.not.iter().filter(|(s, _, why)| s == space && !why.contains("can't say")).map(|(_, w, _)| w.to_lowercase()).collect()
    }
}

/// How each `current.json` was written: (its name in the bucket, tries to swap it).
fn swaps_by_file(bucket: &StandIn) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for (head, _) in bucket.heard() {
        let first = head.lines().next().unwrap_or("");
        let Some(name) = first.split("name=").nth(1).map(|n| n.split(['&', ' ']).next().unwrap_or("").replace("%2F", "/").replace("%2f", "/")) else { continue };
        if first.contains("/upload/") && name.ends_with("current.json") {
            let short = if name == format!("{}/current.json", FIRST) { "first space".to_string() } else { "a space of spaces/".to_string() };
            *out.entry(short).or_insert(0) += 1;
        }
    }
    out
}

fn uploads(bucket: &StandIn) -> usize {
    bucket.heard().iter().filter(|(h, _)| h.lines().next().is_some_and(|l| l.contains("/upload/"))).count()
}

/// What one run found. Every field is checked by the test; `line` is what it prints.
struct Found {
    line: String,
    broke: Vec<String>,
}

/// One run: a one-space bucket made by today's server ("old"), opened as a workspace by two more servers ("a", "b"),
/// which make a second space ("globex"); then all three save at once, in both spaces and on the team, while spaces
/// are made, two of them racing for one id. A fourth server, started on an empty folder at the end, says what the
/// bucket holds.
fn run(tag: &str, rounds: usize, people: usize, faults: bool) -> Found {
    let began = Instant::now();
    let at = scratch(tag);
    let bucket = StandIn::start();
    bucket.delay(Duration::from_millis(10));
    let url = bucket.url.clone();
    let mut broke: Vec<String> = Vec::new();

    // 1. A bucket of one space, as today's server makes it: the folder is the space, with Sam on its team.
    let old_dir = at.join("old");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::write(old_dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
    team::add(&old_dir, "Sam").map_err(|e| e.to_string()).unwrap();
    let old = open(&url, &old_dir, "acme/").unwrap();
    for i in 1..=2 {
        publish(&old, &old_dir, &format!("TStart{}", i)).unwrap();
    }
    let before: BTreeMap<String, Vec<u8>> = bucket.files();
    let current_before: Json = serde_json::from_slice(&before["acme/current.json"]).unwrap();

    // 2. Server a opens it as the first space of a workspace (its lists beside it, here), and writes nothing in doing so.
    let up = uploads(&bucket);
    let a_acme_dir = at.join("a/acme");
    let a_acme = open(&url, &a_acme_dir, "acme/").unwrap();
    let opened_writes = uploads(&bucket) - up;
    if opened_writes != 0 {
        broke.push(format!("opening a one-space bucket as a workspace wrote {} files", opened_writes));
    }
    if entities(&a_acme_dir) != BTreeSet::from(["tstart1".to_string(), "tstart2".to_string()]) {
        broke.push("the first space did not come over whole".into());
    }

    // 3. It makes the second space: new files under spaces/, and one swap of the first space's current.json.
    let swaps = AtomicUsize::new(0);
    let a_globex_dir = at.join("a/globex");
    let (added, _, a_globex) = make_space(&url, &a_globex_dir, "globex", &swaps).unwrap();
    assert_eq!(added, Added::Yes);
    let current_after: Json = serde_json::from_slice(&bucket.files()["acme/current.json"]).unwrap();
    let mut without = current_after.clone();
    without["files"].as_object_mut().unwrap().remove("spaces.json");
    if without != current_before {
        broke.push("making a space changed the first space's current.json beyond the one line".into());
    }
    let now_files = bucket.files();
    let moved: Vec<&String> = before.iter().filter(|(n, b)| now_files.get(*n) != Some(*b) && !n.ends_with("current.json")).map(|(n, _)| n).collect();
    if !moved.is_empty() {
        broke.push(format!("files of the one-space bucket changed or went: {:?}", moved));
    }

    // 4. Server b, on an empty folder, learns the workspace's spaces from the first space's current.json.
    let b_acme_dir = at.join("b/acme");
    let b_acme = open(&url, &b_acme_dir, "acme/").unwrap();
    let listed = spaces(&shelf(&url)).unwrap();
    let b_globex_dir = at.join("b/globex");
    let b_globex = open(&url, &b_globex_dir, &format!("{}/{}/", FIRST, listed["globex"])).unwrap();

    // 5. All at once.
    // (calls cut off: not done; done with the answer lost; of those, swaps of a current.json)
    let hurt = std::sync::Arc::new([AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)]);
    if faults {
        // one call in 17 gets no answer and is not done; one in 23 is done and its answer is lost
        let hurt = hurt.clone();
        bucket.rule(move |c| match c.n {
            n if n % 23 == 0 => {
                hurt[1].fetch_add(1, SeqCst);
                if c.write && c.file.ends_with("current.json") {
                    hurt[2].fetch_add(1, SeqCst);
                }
                Act::DoAndCut
            }
            n if n % 17 == 0 => {
                hurt[0].fetch_add(1, SeqCst);
                Act::Cut
            }
            _ => Act::Do,
        });
    }
    let told = Mutex::new(Told::default());
    let made: Mutex<Vec<(String, Added)>> = Mutex::new(Vec::new());
    let racers: Mutex<Vec<(Added, String)>> = Mutex::new(Vec::new());
    let race_homes: Mutex<Vec<Home>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        let told = &told;
        let publishes = [("old", "acme", &old, &old_dir), ("a", "acme", &a_acme, &a_acme_dir), ("a", "globex", &a_globex, &a_globex_dir), ("b", "acme", &b_acme, &b_acme_dir), ("b", "globex", &b_globex, &b_globex_dir)];
        for (server, space, home, dir) in publishes {
            s.spawn(move || {
                for i in 1..=rounds {
                    let name = format!("T{}{}{}", server, space, i);
                    Told::note(told, space, &name, publish(home, dir, &name));
                }
            });
        }
        for (server, home, lists) in [("old", &old, &old_dir), ("a", &a_acme, &a_acme_dir), ("b", &b_acme, &b_acme_dir)] {
            s.spawn(move || {
                for i in 1..=people {
                    let name = format!("Ann {} {}", server, i);
                    Told::note(told, "team", &name, add_person(home, lists, &name));
                }
            });
        }
        // another server makes spaces meanwhile
        let (url, at, swaps, made) = (&url, &at, &swaps, &made);
        s.spawn(move || {
            for i in 1..=3 {
                let id = format!("p{}", i);
                let (added, _, home) = make_space(url, &at.join("p").join(&id), &id, swaps).unwrap();
                made.lock().unwrap().push((id, added));
                drop(home);
            }
        });
        // and two make "northwind" at the same moment
        for who in ["x", "y"] {
            let (racers, race_homes) = (&racers, &race_homes);
            s.spawn(move || {
                let (added, n, home) = make_space(url, &at.join(who).join("northwind"), "northwind", swaps).unwrap();
                racers.lock().unwrap().push((added, n));
                race_homes.lock().unwrap().push(home);
            });
        }
    });
    bucket.well();
    drop(race_homes);
    let told = told.into_inner().unwrap();

    // 6. A new server on an empty folder: the first space, then each space the list names.
    let c_acme_dir = at.join("c/acme");
    let c_acme = open(&url, &c_acme_dir, "acme/").unwrap();
    let listed = spaces(&shelf(&url)).unwrap();
    let mut c_homes = Vec::new();
    for (id, place) in &listed {
        match open(&url, &at.join("c").join(id), &format!("{}/{}/", FIRST, place)) {
            Ok(h) => c_homes.push(h),
            Err(e) => broke.push(format!("the space {} the list names can't be opened: {}", id, e)),
        }
    }
    for (space, dir, start) in [("acme", c_acme_dir.clone(), vec!["tstart1", "tstart2"]), ("globex", at.join("c/globex"), vec![])] {
        let have = entities(&dir);
        let said: BTreeSet<String> = told.saved_in(space).into_iter().chain(start.into_iter().map(String::from)).collect();
        let lost: Vec<&String> = said.difference(&have).collect();
        let wrong: Vec<String> = told.surely_not_in(space).into_iter().filter(|w| have.contains(w)).collect();
        if !lost.is_empty() {
            broke.push(format!("{}: said saved and not in the bucket: {:?}", space, lost));
        }
        if !wrong.is_empty() {
            broke.push(format!("{}: said not saved and in the bucket: {:?}", space, wrong));
        }
    }
    let team_now: Vec<String> = team::list(&c_acme_dir).unwrap().into_iter().map(|r| r.name).collect();
    let team_set: BTreeSet<&String> = team_now.iter().collect();
    if team_set.len() != team_now.len() {
        broke.push(format!("somebody is on the team twice: {:?}", team_now));
    }
    let people_said: BTreeSet<String> = told.saved.iter().filter(|(s, _)| s == "team").map(|(_, w)| w.clone()).chain(["Sam".to_string()]).collect();
    let missing: Vec<&String> = people_said.iter().filter(|p| !team_now.contains(p)).collect();
    if !missing.is_empty() {
        broke.push(format!("said added and not on the team: {:?}", missing));
    }
    let wrongly: Vec<&String> = told.not.iter().filter(|(s, _, why)| s == "team" && !why.contains("can't say")).map(|(_, w, _)| w).filter(|w| team_now.contains(w)).collect();
    if !wrongly.is_empty() {
        broke.push(format!("said not added and on the team: {:?}", wrongly));
    }
    // the lists are saved once: in the first space's current.json, and in no other
    let files = bucket.files();
    let books: Vec<(String, Json)> = files.iter().filter(|(n, _)| n.ends_with("/current.json") && n.as_str() != "acme/current.json").map(|(n, b)| (n.clone(), serde_json::from_slice(b).unwrap())).collect();
    let lists_elsewhere: Vec<String> = books.iter().flat_map(|(n, c)| LISTS.iter().filter(|l| !c["files"][**l].is_null()).map(move |l| format!("{} in {}", l, n))).collect();
    if !lists_elsewhere.is_empty() {
        broke.push(format!("lists saved outside the first space: {:?}", lists_elsewhere));
    }
    let own_keys = books.iter().filter(|(_, c)| !c["files"]["oauth.key"].is_null()).count();
    let first_now: Json = serde_json::from_slice(&files["acme/current.json"]).unwrap();
    if first_now["space"] != current_before["space"] {
        broke.push("the first space's number changed".into());
    }
    let gone_files: Vec<&String> = before.keys().filter(|n| !n.ends_with("current.json") && !files.contains_key(*n)).collect();
    if !gone_files.is_empty() {
        broke.push(format!("files of the one-space bucket went: {:?}", gone_files));
    }
    // the list of spaces: every space made is on it once; of two at once with one id, one
    let made = made.into_inner().unwrap();
    let racers = racers.into_inner().unwrap();
    let won: Vec<&(Added, String)> = racers.iter().filter(|(a, _)| *a == Added::Yes).collect();
    if won.len() != 1 {
        broke.push(format!("two servers made northwind at once and {} of them were told it was made", won.len()));
    }
    let want: BTreeSet<String> = ["globex".to_string(), "northwind".to_string()].into_iter().chain(made.iter().filter(|(_, a)| *a == Added::Yes).map(|(id, _)| id.clone())).collect();
    if listed.keys().cloned().collect::<BTreeSet<_>>() != want {
        broke.push(format!("the list of spaces is {:?}, and {:?} were made", listed.keys().collect::<Vec<_>>(), want));
    }
    if let Some((_, n)) = won.first() {
        if listed.get("northwind") != Some(&format!("spaces/{}", n)) {
            broke.push("northwind on the list is not the one that was told it was made".into());
        }
    }
    let places: BTreeSet<String> = files.keys().filter_map(|n| n.strip_prefix("acme/spaces/")?.split('/').next().map(str::to_string)).collect();
    let orphans = places.len().saturating_sub(listed.len());
    let by_file = swaps_by_file(&bucket);
    let not: Vec<String> = told.not.iter().take(4).map(|(s, w, why)| format!("{} {}: {}", s, w, why.chars().take(70).collect::<String>())).collect();
    let line = format!(
        "{}: {:.1} s; calls cut off {}, done with the answer lost {} ({} of them swaps); saves said saved {} (acme {}, globex {}, team {}), said not {}{}; spaces made {} (+ northwind 1 of 2), on the list {}, left on no list {}; swaps tried: {:?}, by the probe {}; a space's own oauth.key in {} of {} other books; opening a one-space bucket wrote {} files",
        tag,
        began.elapsed().as_secs_f32(),
        hurt[0].load(SeqCst),
        hurt[1].load(SeqCst),
        hurt[2].load(SeqCst),
        told.saved.len(),
        told.saved_in("acme").len(),
        told.saved_in("globex").len(),
        told.saved.iter().filter(|(s, _)| s == "team").count(),
        told.not.len(),
        if not.is_empty() { String::new() } else { format!(" {:?}", not) },
        made.iter().filter(|(_, a)| *a == Added::Yes).count(),
        listed.len(),
        orphans,
        by_file,
        swaps.load(SeqCst),
        own_keys,
        books.len(),
        opened_writes,
    );
    drop((old, a_acme, a_globex, b_acme, b_globex, c_acme, c_homes));
    let _ = std::fs::remove_dir_all(&at);
    Found { line, broke }
}

/// The trial: ten runs. Six on a stand-in that answers every call (two of them with 20 publishes a server in each
/// space), four where calls fail. Every run must hold.
#[test]
#[ignore = "trial for the slice B spec: run by hand with --ignored --nocapture"]
fn trial_two_spaces_one_workspace_three_servers_at_once() {
    let mut all = Vec::new();
    let runs = [(6, 3, false), (6, 3, false), (6, 3, false), (6, 3, false), (20, 6, false), (20, 6, false), (6, 3, true), (6, 3, true), (20, 6, true), (20, 6, true)];
    for (i, (rounds, people, faults)) in runs.into_iter().enumerate() {
        let found = run(&format!("run{}-{}x{}{}", i + 1, rounds, people, if faults { "-faults" } else { "" }), rounds, people, faults);
        eprintln!("TRIAL {}", found.line);
        for b in &found.broke {
            eprintln!("TRIAL   broke: {}", b);
        }
        all.push(found);
    }
    let broke: Vec<&String> = all.iter().flat_map(|f| &f.broke).collect();
    assert!(broke.is_empty(), "{:?}", broke);
}

/// A Lorefile without slice B (today's `Home`, which knows no `spaces.json`) saves the first space of a workspace many
/// times while the list of spaces changes under it: it keeps the list each time, and never writes it into its folder.
#[test]
#[ignore = "trial for the slice B spec: run by hand with --ignored --nocapture"]
fn trial_a_lorefile_without_workspaces_keeps_the_list_of_spaces() {
    let at = scratch("older");
    let bucket = StandIn::start();
    bucket.delay(Duration::from_millis(5));
    let url = bucket.url.clone();
    let dir = at.join("old");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\n").unwrap();
    let old = open(&url, &dir, "acme/").unwrap();
    let swaps = AtomicUsize::new(0);
    let made = Mutex::new(Vec::new());
    let told = Mutex::new(Told::default());
    std::thread::scope(|s| {
        s.spawn(|| {
            for i in 1..=40 {
                let name = format!("TOld{}", i);
                Told::note(&told, "acme", &name, publish(&old, &dir, &name));
                if i % 10 == 0 {
                    Told::note(&told, "team", "x", add_person(&old, &dir, &format!("Kim {}", i)));
                }
            }
        });
        s.spawn(|| {
            for i in 1..=20 {
                let id = format!("s{}", i);
                let added = add_space(&shelf(&url), &id, &number(), &swaps).unwrap();
                made.lock().unwrap().push((id, added));
            }
        });
    });
    let listed = spaces(&shelf(&url)).unwrap();
    let told = told.into_inner().unwrap();
    let made = made.into_inner().unwrap();
    eprintln!("TRIAL older: {} saves of the first space by a Lorefile without workspaces ({} said not saved), {} spaces put on the list meanwhile in {} swaps; on the list at the end: {}; spaces.json in its folder: {}", told.saved.len(), told.not.len(), made.len(), swaps.load(SeqCst), listed.len(), dir.join(".lorefile/spaces.json").exists() || dir.join("spaces.json").exists());
    assert_eq!(listed.len(), 20, "{:?}", listed);
    assert!(made.iter().all(|(_, a)| *a == Added::Yes));
    assert!(told.not.is_empty() || told.saved.len() == 44);
    // and a new server of today's kind fills an empty folder from it, the list left in the bucket
    let fresh = open(&url, &at.join("fresh"), "acme/").unwrap();
    assert!(entities(&at.join("fresh")).len() >= told.saved_in("acme").len());
    fresh.write(&nothing, |_| ()).unwrap();
    assert_eq!(spaces(&shelf(&url)).unwrap().len(), 20);
    drop((old, fresh));
    let _ = std::fs::remove_dir_all(&at);
}
