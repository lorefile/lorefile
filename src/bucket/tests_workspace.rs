//! A workspace kept in a bucket (slice B, `specs/2026-12-18-workspace-in-a-bucket.md`): several servers of one
//! workspace in one process, on the stand-in bucket. The first test is the trial (`trial_workspace.rs`) run through the
//! workspace's own `Home`, as build step 1 asks; the others hold one decision each.

use super::home::Home;
use super::stand_in::StandIn;
use super::{google, Moved};
use crate::team;
use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

fn nothing(_: Moved) {}

fn scratch(tag: &str) -> PathBuf {
    let at = std::env::temp_dir().join(format!("lorefile-ws-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    crate::edit::canon(&at)
}

/// A server of the workspace `acme` on an empty folder (or its working copy).
fn workspace(b: &StandIn, dir: &Path) -> Home {
    Home::on_stand_in(dir, &b.url, "acme/").unwrap_or_else(|e| panic!("{}", e))
}

/// A server of today's kind: the folder is the space.
fn alone(b: &StandIn, dir: &Path) -> Home {
    Home::with(dir, "gs://restaurant/acme".into(), Box::new(google::Google::at(&b.url, "acme/"))).unwrap_or_else(|e| panic!("{}", e))
}

fn space(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("ontology.yaml"), format!("name: {}\nformat: 5\n", name)).unwrap();
}

/// A new entity, committed on `main` in the space at `dir`.
fn entity(dir: &Path, name: &str) -> Result<(), String> {
    let rel = format!("types/{}.yaml", name.to_lowercase());
    std::fs::create_dir_all(dir.join("types")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(&rel), format!("entity: {}\ndescription: Made in a test.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name)).map_err(|e| e.to_string())?;
    crate::edit::commit_files(dir, &[rel], &format!("Add {}", name), "Sam via page").map(|_| ())
}

fn publish(home: &Home, dir: &Path, name: &str) -> Result<(), String> {
    home.write(&nothing, |_| entity(dir, name))?
}

fn entities(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir.join("types")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".yaml").map(str::to_string)).collect()
}

fn files(b: &StandIn) -> std::collections::BTreeMap<String, Vec<u8>> {
    b.files()
}

fn json_of(b: &StandIn, name: &str) -> Json {
    serde_json::from_slice(&files(b)[name]).unwrap()
}

/// The workspace's list of spaces as the bucket has it.
fn listed(b: &StandIn) -> Json {
    let c = json_of(b, "acme/current.json");
    c["files"]["spaces.json"].as_str().map(|f| json_of(b, &format!("acme/{}", f))).unwrap_or(Json::Null)
}

/// The other spaces' `current.json`, by name.
fn others(b: &StandIn) -> Vec<(String, Json)> {
    files(b).keys().filter(|n| n.starts_with("acme/spaces/") && n.ends_with("/current.json")).map(|n| (n.clone(), json_of(b, n))).collect()
}

fn uploads(b: &StandIn) -> usize {
    b.heard().iter().filter(|(h, _)| h.lines().next().is_some_and(|l| l.contains("/upload/"))).count()
}

/// The trial, through the workspace's `Home`: a bucket of one space made by today's kind of server, opened as a
/// workspace by two more on empty folders, one of which makes a second space; all three save in both spaces and on
/// the team at once; a fourth server on an empty folder has every space, everything each was told was saved, and
/// nobody twice. Each space saves by itself; the lists are saved once; nothing of the one-space bucket moves.
#[test]
fn a_workspace_in_a_bucket_saves_each_space_by_itself() {
    let at = scratch("trial");
    let b = StandIn::start();
    b.delay(Duration::from_millis(5));
    // 1. a bucket of one space, as before workspaces
    let old_dir = at.join("old");
    space(&old_dir, "acme");
    team::add(&old_dir, "Sam").map_err(|e| e.to_string()).unwrap();
    let old = alone(&b, &old_dir);
    publish(&old, &old_dir, "TStart").unwrap();
    let before = files(&b);
    // 2. opened as a workspace on an empty folder: nothing written, the first space in a folder of its own, the lists
    // in the workspace's
    let up = uploads(&b);
    let a = workspace(&b, &at.join("a"));
    assert_eq!(uploads(&b), up, "opening a one-space bucket as a workspace writes nothing");
    assert_eq!(entities(&at.join("a/acme")), BTreeSet::from(["tstart".to_string()]));
    assert!(at.join("a/.lorefile/team.json").exists() && !at.join("a/acme/.lorefile/team.json").exists());
    assert!(at.join("a/.lorefile/oauth.key").exists() && !at.join("a/acme/.lorefile/oauth.key").exists());
    // 3. a second space: its own current.json under spaces/, and one line more in the first space's
    a.write(&nothing, |_| space(&at.join("a/globex"), "globex")).unwrap();
    let list = listed(&b);
    assert_eq!(list["first"], "acme");
    let globex = list["spaces"]["globex"]["folder"].as_str().unwrap().to_string();
    assert!(files(&b).contains_key(&format!("acme/{}/current.json", globex)));
    for (name, bytes) in &before {
        assert!(name.ends_with("current.json") || files(&b).get(name) == Some(bytes), "{} of the one-space bucket stays as it was", name);
    }
    // 4. another server on an empty folder: both spaces
    let bb = workspace(&b, &at.join("b"));
    assert!(at.join("b/globex/ontology.yaml").exists() && entities(&at.join("b/acme")).contains("tstart"));
    // 5. all at once
    let told: Mutex<Vec<(String, String, Result<(), String>)>> = Mutex::default();
    std::thread::scope(|s| {
        let told = &told;
        for (server, home, root) in [("old", &old, &old_dir), ("a", &a, &at.join("a")), ("b", &bb, &at.join("b"))] {
            let root = root.clone();
            s.spawn(move || {
                for i in 1..=4 {
                    let dir = if server == "old" { root.clone() } else { root.join("acme") };
                    let name = format!("T{}acme{}", server, i);
                    told.lock().unwrap().push(("acme".into(), name.clone(), publish(home, &dir, &name)));
                    if server != "old" {
                        let name = format!("T{}globex{}", server, i);
                        told.lock().unwrap().push(("globex".into(), name.clone(), publish(home, &root.join("globex"), &name)));
                    }
                    if i % 2 == 0 {
                        let who = format!("Ann {} {}", server, i);
                        let done = home.write(&nothing, |_| team::add(&root, &who).map(drop).map_err(|e| e.to_string())).and_then(|r| r);
                        told.lock().unwrap().push(("team".into(), who, done));
                    }
                }
            });
        }
    });
    // 6. a new server: everything each was told was saved, nothing it was told wasn't
    let c = workspace(&b, &at.join("c"));
    let told = told.into_inner().unwrap();
    for (space, what, done) in &told {
        let there = match space.as_str() {
            "team" => team::list(&at.join("c")).unwrap().iter().any(|r| r.name == *what),
            s => entities(&at.join("c").join(s)).contains(&what.to_lowercase()),
        };
        match done {
            Ok(()) => assert!(there, "{} {} was said to be saved and is not", space, what),
            Err(why) if !why.contains("can't say") => assert!(!there, "{} {} was said not to be saved ({}) and is", space, what, why),
            Err(_) => {}
        }
    }
    assert!(told.iter().filter(|(_, _, d)| d.is_ok()).count() >= told.len() - 2, "{:?}", told.iter().filter(|(_, _, d)| d.is_err()).collect::<Vec<_>>());
    let people: Vec<String> = team::list(&at.join("c")).unwrap().into_iter().map(|r| r.name).collect();
    assert_eq!(people.iter().collect::<BTreeSet<_>>().len(), people.len(), "nobody twice: {:?}", people);
    // the lists, and the key of the apps that sign in, are saved once: in the first space's current.json
    for (name, c) in others(&b) {
        for at in ["team.json", "tokens.json", "oauth.json", "oauth.key", "sign-out", "team-seen.json", "tokens-used.json", "spaces.json"] {
            assert!(c["files"][at].is_null(), "{} in {}", at, name);
        }
    }
    // a server of today's kind goes on with the first space, and says how to serve them all
    assert!(old.json()["note"].as_str().is_some_and(|n| n.contains("holds 2 spaces")), "{}", old.json());
    assert_eq!(c.json()["spaces"], 2);
    drop((old, a, bb, c));
    let _ = std::fs::remove_dir_all(&at);
}

/// Decision 6: two servers make one space at the same moment: one is told it was made, the other that it is there
/// already, and the list names the first one's.
#[test]
fn two_servers_make_one_space_at_once_and_one_wins() {
    let at = scratch("race");
    let b = StandIn::start();
    b.delay(Duration::from_millis(5));
    space(&at.join("a/acme"), "acme");
    let a = workspace(&b, &at.join("a"));
    let bb = workspace(&b, &at.join("b"));
    let made = |home: &Home, root: &Path| {
        home.write(&nothing, |_| match root.join("northwind").exists() {
            true => Err("there is a space named northwind already".to_string()),
            false => Ok(space(&root.join("northwind"), "northwind")),
        })
    };
    let (one, two) = std::thread::scope(|s| {
        let x = s.spawn(|| made(&a, &at.join("a")));
        let y = s.spawn(|| made(&bb, &at.join("b")));
        (x.join().unwrap(), y.join().unwrap())
    });
    let won = [&one, &two].iter().filter(|r| matches!(r, Ok(Ok(())))).count();
    assert_eq!(won, 1, "{:?} {:?}", one, two);
    assert!([&one, &two].iter().all(|r| r.is_ok()), "the other is told, in words, by the request itself: {:?} {:?}", one, two);
    let list = listed(&b);
    assert_eq!(list["spaces"].as_object().unwrap().len(), 2, "the first and northwind: {}", list);
    // both servers have it, the same one
    let n = list["spaces"]["northwind"]["folder"].as_str().unwrap();
    for root in [at.join("a"), at.join("b")] {
        assert_eq!(super::kept_in(&root.join("northwind")).unwrap(), format!("gs://restaurant/acme/{}", n));
    }
    drop((a, bb));
    let _ = std::fs::remove_dir_all(&at);
}

/// Decision 12: a request that changes two spaces is refused, and both are as they were.
#[test]
fn a_request_that_changes_two_spaces_is_refused() {
    let at = scratch("two");
    let b = StandIn::start();
    space(&at.join("a/acme"), "acme");
    let a = workspace(&b, &at.join("a"));
    a.write(&nothing, |_| space(&at.join("a/globex"), "globex")).unwrap();
    let said = a.write(&nothing, |_| {
        entity(&at.join("a/acme"), "Both").unwrap();
        entity(&at.join("a/globex"), "Both").unwrap();
    });
    assert!(said.unwrap_err().contains("two spaces at once"));
    assert!(!entities(&at.join("a/acme")).contains("both") && !entities(&at.join("a/globex")).contains("both"), "both put back");
    // one space at a time goes in
    publish(&a, &at.join("a/globex"), "Alone").unwrap();
    assert!(entities(&at.join("a/globex")).contains("alone"));
    drop(a);
    let _ = std::fs::remove_dir_all(&at);
}

/// Decision 5: a person removed on another server while a request of theirs in another space is on its way: before
/// that space's swap the lists are looked at again, and the request, answered again, is refused.
#[test]
fn somebody_removed_on_another_server_is_refused_in_another_space() {
    let at = scratch("removed");
    let b = StandIn::start();
    space(&at.join("a/acme"), "acme");
    team::add(&at.join("a"), "Priya").map_err(|e| e.to_string()).unwrap();
    let a = workspace(&b, &at.join("a"));
    a.write(&nothing, |_| space(&at.join("a/globex"), "globex")).unwrap();
    let bb = workspace(&b, &at.join("b"));
    let tries = Mutex::new(0);
    let said = a.write(&nothing, |_| {
        *tries.lock().unwrap() += 1;
        if !team::list(&at.join("a")).unwrap().iter().any(|r| r.name == "Priya") {
            return Err("Priya is not on the team");
        }
        entity(&at.join("a/globex"), "ByPriya").unwrap();
        // the owner removes her on the other server, while this one is on its way
        if *tries.lock().unwrap() == 1 {
            std::thread::scope(|s| s.spawn(|| bb.write(&nothing, |_| team::remove(&at.join("b"), "Priya").map_err(|e| e.to_string())).unwrap().unwrap()).join().unwrap());
        }
        Ok(())
    });
    assert_eq!(said.unwrap(), Err("Priya is not on the team"));
    assert_eq!(*tries.lock().unwrap(), 2, "answered again once the lists came in");
    let c = workspace(&b, &at.join("c"));
    assert!(!entities(&at.join("c/globex")).contains("bypriya"));
    drop((a, bb, c));
    let _ = std::fs::remove_dir_all(&at);
}

/// Requirement 4, decision 8: a space of a workspace builds on another of the same workspace, on every server; a
/// space outside the workspace is never read.
#[test]
fn spaces_of_a_workspace_build_on_each_other_and_on_nothing_outside() {
    let at = scratch("uses");
    let b = StandIn::start();
    space(&at.join("a/acme"), "acme");
    entity(&at.join("a/acme"), "Invoice").ok();
    // beside the workspace's folder: somebody else's space, with a word found nowhere else
    space(&at.join("outside"), "outside");
    let a = workspace(&b, &at.join("a"));
    a.write(&nothing, |_| {
        std::fs::create_dir_all(at.join("a/dev")).unwrap();
        std::fs::write(at.join("a/dev/ontology.yaml"), "name: dev\nformat: 5\nuses:\n  - space: acme\n").unwrap();
    })
    .unwrap();
    assert_eq!(crate::compose::base_dirs(&at.join("a/dev")), vec![at.join("a/acme")]);
    let c = workspace(&b, &at.join("c"));
    assert_eq!(crate::compose::base_dirs(&at.join("c/dev")), vec![at.join("c/acme")]);
    let ont = crate::ontology::Ontology::from_raw(crate::loader::load(&at.join("c/dev")).unwrap());
    assert!(ont.types.contains_key("Invoice"), "the base's entity, read through the space built on it: {:?}", ont.types.keys().collect::<Vec<_>>());
    // a space that names one beside the workspace reads nothing there
    std::fs::write(at.join("c/dev/ontology.yaml"), "name: dev\nformat: 5\nuses:\n  - space: ../outside\n").unwrap();
    assert!(crate::compose::base_dirs(&at.join("c/dev")).is_empty());
    drop((a, c));
    let _ = std::fs::remove_dir_all(&at);
}

/// A space's folder of a workspace's working copy, started as a space alone, would take the workspace's lists for
/// deleted: it is refused, with where to start instead.
#[test]
fn one_space_of_a_workspace_is_not_started_alone() {
    let at = scratch("alone");
    let b = StandIn::start();
    space(&at.join("a/acme"), "acme");
    team::add(&at.join("a"), "Priya").map_err(|e| e.to_string()).unwrap();
    drop(workspace(&b, &at.join("a")));
    let said = Home::with(&at.join("a/acme"), "gs://restaurant/acme".into(), Box::new(google::Google::at(&b.url, "acme/"))).err().unwrap();
    assert!(said.contains("one space of a workspace") && said.contains(&at.join("a").display().to_string()), "{}", said);
    // and the team is still there, in the bucket and the folder
    let c = workspace(&b, &at.join("c"));
    assert!(team::list(&at.join("c")).unwrap().iter().any(|r| r.name == "Priya"));
    drop(c);
    let _ = std::fs::remove_dir_all(&at);
}

/// Room left for the other lanes (rename, archive, a space on somebody's branch, delete for good, a publish across
/// spaces): the list carries a name and a state per space, a request changes them with the save it makes anyway, a
/// space deleted for good leaves the list and its folder is never used again, and a workspace file
/// (`.lorefile/workspace-<what>.json`) is saved once, with the lists.
#[test]
fn the_list_carries_names_and_states_and_a_deleted_space_never_comes_back() {
    use super::{listed, relist, unlist, State};
    let at = scratch("list");
    let b = StandIn::start();
    space(&at.join("a/acme"), "acme");
    let a = workspace(&b, &at.join("a"));
    let (ra, rb) = (at.join("a"), at.join("b"));
    // outside a save, the list doesn't change
    assert!(relist(&ra, "acme", |l| l.name = Some("Acme Co".into())).unwrap_err().contains("inside a request that saves"));
    // a rename, and a space made on Sam's branch, listed before its folder is made: one save each
    a.write(&nothing, |_| relist(&ra, "acme", |l| l.name = Some("Acme Co".into()))).unwrap().unwrap();
    a.write(&nothing, |_| {
        relist(&ra, "launch", |l| (l.state, l.by) = (State::Branch, Some("Sam".into()))).unwrap();
        space(&ra.join("launch"), "launch");
    })
    .unwrap();
    let bb = workspace(&b, &rb);
    let seen = listed(&rb).unwrap().unwrap();
    let get = |id: &str| seen.iter().find(|l| l.id == id).cloned().unwrap();
    assert_eq!((get("acme").name.as_deref(), get("acme").first), (Some("Acme Co"), true));
    assert_eq!((get("launch").state, get("launch").by.as_deref()), (State::Branch, Some("Sam")));
    assert!(rb.join("launch/ontology.yaml").exists(), "a space on a branch is in the bucket, as any space");
    // a listed space whose folder the request didn't make is refused
    assert!(a.write(&nothing, |_| relist(&ra, "ghost", |l| l.name = Some("Ghost".into()))).unwrap_err().contains("didn't make"));
    // delete for good: archived first; the entry leaves, its folder is retired, every server closes it
    assert!(a.write(&nothing, |_| unlist(&ra, "launch")).unwrap().unwrap_err().contains("archive it first"));
    a.write(&nothing, |_| relist(&ra, "launch", |l| (l.state, l.by) = (State::Archived, None))).unwrap().unwrap();
    a.write(&nothing, |_| unlist(&ra, "launch")).unwrap().unwrap();
    assert!(a.write(&nothing, |_| unlist(&ra, "acme")).unwrap().unwrap_err().contains("first space"));
    let list = listed_in_bucket(&b);
    assert!(list["spaces"]["launch"].is_null() && list["retired"].as_array().is_some_and(|r| r.len() == 1), "{}", list);
    assert!(!ra.join("launch").exists(), "moved aside here");
    bb.read_in(None, &nothing, |_| ());
    std::thread::sleep(Duration::from_millis(2100));
    bb.read_in(None, &nothing, |_| ());
    assert!(!rb.join("launch").exists() && listed(&rb).unwrap().unwrap().iter().all(|l| l.id != "launch"), "and on the other server");
    // a workspace file, saved once with the lists, on every server
    a.write(&nothing, |_| std::fs::write(ra.join(".lorefile/workspace-publishing.json"), "{\"moving\": \"Invoice\"}\n").unwrap()).unwrap();
    assert!(json_of(&b, "acme/current.json")["files"]["workspace-publishing.json"].is_string());
    std::thread::sleep(Duration::from_millis(2100));
    bb.read_in(None, &nothing, |_| ());
    assert!(std::fs::read_to_string(rb.join(".lorefile/workspace-publishing.json")).unwrap().contains("Invoice"));
    // a new space never gets a retired folder
    a.write(&nothing, |_| space(&ra.join("launch"), "launch")).unwrap();
    let list = listed_in_bucket(&b);
    assert_ne!(list["spaces"]["launch"]["folder"], list["retired"][0]);
    drop((a, bb));
    let _ = std::fs::remove_dir_all(&at);
}

fn listed_in_bucket(b: &StandIn) -> Json {
    listed(b)
}
