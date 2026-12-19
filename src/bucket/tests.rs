//! Two working copies of one bucket in one process, with the moments between two steps held open: what
//! tests/bucket.rs, with whole servers, could only meet by luck.

use super::home::{Faults, Home};
use super::stand_in::{Act, StandIn};
use super::{google, Moved};
use crate::{team, tokens};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

struct Two {
    bucket: StandIn,
    at: PathBuf,
    a: Home,
    b: Home,
}

impl Drop for Two {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.at);
    }
}

fn nothing(_: Moved) {}

fn open(bucket: &StandIn, dir: &Path) -> Result<Home, String> {
    Home::with(dir, "gs://restaurant/hr".into(), Box::new(google::Google::at(&bucket.url, "hr/")))
}

/// Two servers of one space, with Sam and Priya on the team and a token for Claude, known to both.
fn two(tag: &str) -> Two {
    let at = std::env::temp_dir().join(format!("lorefile-bucket-two-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.join("a")).unwrap();
    let at = crate::edit::canon(&at);
    std::fs::write(at.join("a/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    for name in ["Sam", "Priya"] {
        team::add(&at.join("a"), name).map_err(|e| e.to_string()).unwrap();
    }
    tokens::add(&at.join("a"), "claude", tokens::Level::Propose, false, None, None).map_err(|e| e.to_string()).unwrap();
    let bucket = StandIn::start();
    let (a, b) = (open(&bucket, &at.join("a")).unwrap(), open(&bucket, &at.join("b")).unwrap());
    Two { bucket, at, a, b }
}

impl Two {
    fn dir(&self, which: &str) -> PathBuf {
        self.at.join(which)
    }

    fn current(&self) -> Json {
        serde_json::from_slice(&self.bucket.files()["hr/current.json"]).unwrap()
    }

    /// One of the lists as the bucket has it.
    fn kept(&self, at: &str) -> String {
        String::from_utf8(self.bucket.files()[&format!("hr/{}", self.current()["files"][at].as_str().unwrap())].clone()).unwrap()
    }

    /// Both servers with the bucket's news in, and the list everywhere.
    fn lists(&self, at: &str) -> [String; 3] {
        for s in [&self.a, &self.b, &self.a] {
            s.write(&nothing, |_| ()).unwrap();
        }
        [self.kept(at), std::fs::read_to_string(self.dir("a").join(".lorefile").join(at)).unwrap(), std::fs::read_to_string(self.dir("b").join(".lorefile").join(at)).unwrap()]
    }
}

fn gone(which: &Path, name: &str) {
    team::remove(which, name).map_err(|e| e.to_string()).unwrap();
}

/// Somebody reads a list on one server (a sign-in there, a command in a terminal); a person or a token is
/// taken off it on another; the news come in; and only then the first one writes. Nobody comes back.
#[test]
fn whoever_was_taken_off_a_list_stays_off_however_the_steps_fall() {
    type Off = fn(&Path);
    type Slowly = fn(&Path, &dyn Fn());
    let cases: [(&str, &str, Off, Slowly); 2] = [
        ("team.json", "Sam", |d| gone(d, "Sam"), |d, m| team::slowly(d, m)),
        ("tokens.json", "claude", |d| tokens::revoke(d, "claude").map_err(|e| e.to_string()).unwrap(), |d, m| tokens::slowly(d, m)),
    ];
    for (at, name, take_off, slowly) in cases {
        let t = two(&format!("off-{}", at));
        assert!(t.lists(at).iter().all(|l| l.contains(name)));
        std::thread::scope(|s| {
            slowly(&t.dir("b"), &|| {
                t.a.write(&nothing, |_| take_off(&t.dir("a"))).unwrap();
                assert!(!t.kept(at).contains(name));
                // the other server asks for the news now, and has all the time it needs to write them
                t.bucket.rule(|_| Act::Do);
                s.spawn(|| t.b.write(&nothing, |_| ()).unwrap());
                while t.bucket.calls() < 2 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(400));
            });
        });
        for (where_, list) in ["the bucket", "the first server", "the second"].iter().zip(t.lists(at)) {
            assert!(!list.contains(name), "{} is back in {} of {}", name, at, where_);
        }
        assert!(t.lists("team.json").iter().all(|l| l.contains("Priya")), "and nobody else went");
    }
}

/// Whatever writes an old list into a folder (a backup put back, a fault nobody thought of): whoever was
/// removed is not saved to the bucket again. Somebody the owner adds anew is.
#[test]
fn an_old_list_in_a_folder_brings_nobody_back() {
    let t = two("old-list");
    let old: Vec<(PathBuf, Vec<u8>)> = ["team.json", "tokens.json"].iter().map(|f| t.dir("b").join(".lorefile").join(f)).map(|p| (p.clone(), std::fs::read(p).unwrap())).collect();
    t.a.write(&nothing, |_| {
        gone(&t.dir("a"), "Sam");
        tokens::revoke(&t.dir("a"), "claude").map_err(|e| e.to_string()).unwrap();
    })
    .unwrap();
    t.b.write(&nothing, |_| ()).unwrap();
    for again in 0..2 {
        old.iter().for_each(|(p, bytes)| std::fs::write(p, bytes).unwrap());
        if again == 1 {
            // in the middle of a request
            t.b.write(&nothing, |_| old.iter().for_each(|(p, bytes)| std::fs::write(p, bytes).unwrap())).unwrap();
        }
        assert!(t.lists("team.json").iter().all(|l| !l.contains("Sam") && l.contains("Priya")));
        assert!(t.lists("tokens.json").iter().all(|l| !l.contains("claude")));
    }
    t.b.write(&nothing, |_| {
        team::add(&t.dir("b"), "Sam").map_err(|e| e.to_string()).unwrap();
        tokens::add(&t.dir("b"), "claude", tokens::Level::Propose, false, None, None).map_err(|e| e.to_string()).unwrap();
    })
    .unwrap();
    assert!(t.lists("team.json").iter().all(|l| l.contains("Sam")) && t.lists("tokens.json").iter().all(|l| l.contains("claude")));
    // a list that can't be read takes nobody off for good
    let good = std::fs::read(t.dir("b").join(".lorefile/team.json")).unwrap();
    std::fs::write(t.dir("b").join(".lorefile/team.json"), "{ half").unwrap();
    let _ = t.b.write(&nothing, |_| ());
    std::fs::write(t.dir("b").join(".lorefile/team.json"), &good).unwrap();
    assert!(t.lists("team.json").iter().all(|l| l.contains("Sam") && l.contains("Priya")));
}

/// `lorefile team remove Sam` in a terminal, or an app's own `Team`, against a save that can't go in and is
/// put back: "removed" is said only when Sam stays removed.
#[test]
fn a_change_from_outside_is_not_put_back_with_a_save() {
    // while the save is going on
    let t = two("outside");
    let (tell, begun) = channel();
    std::thread::scope(|s| {
        let t = &t;
        let outside = s.spawn(move || {
            begun.recv().unwrap();
            gone(&t.dir("a"), "Sam");
            assert!(!t.dir("a").join(".lorefile/bucket/trying.json").exists(), "it waited for the save");
        });
        let failed = t.a.write(&nothing, |_| {
            gone(&t.dir("a"), "Priya");
            t.bucket.rule(|c| if c.write { Act::Say(403) } else { Act::Do });
            let _ = tell.send(());
            std::thread::sleep(Duration::from_millis(300));
        });
        assert!(failed.unwrap_err().contains("not saved"));
        t.bucket.well();
        outside.join().unwrap();
    });
    for l in t.lists("team.json") {
        assert!(!l.contains("Sam") && l.contains("Priya"), "Sam's removal stays, Priya's was not saved: {}", l);
    }
    // in the moment between the look at the bucket and the save
    let t = two("outside-before");
    t.a.write(&nothing, |_| std::fs::write(t.dir("a").join(".lorefile/earlier.jsonl"), "{}\n").unwrap()).unwrap();
    t.bucket.rule(|c| if c.write { Act::Say(403) } else { Act::Do });
    let before = |_: Moved| {
        std::thread::scope(|s| drop(s.spawn(|| if team::list(&t.dir("b")).unwrap().len() == 2 { gone(&t.dir("b"), "Sam") })));
    };
    t.b.write(&before, |_| gone(&t.dir("b"), "Priya")).unwrap_err();
    let here = std::fs::read_to_string(t.dir("b").join(".lorefile/team.json")).unwrap();
    assert!(!here.contains("Sam") && here.contains("Priya"), "{}", here);
    t.bucket.well();
    assert!(t.lists("team.json").iter().all(|l| !l.contains("Sam") && l.contains("Priya")));
    // a server killed right when its save began, while the terminal was at the list: it stays
    gone(&t.dir("b"), "Priya");
    std::fs::write(t.dir("b").join(".lorefile/bucket/trying.json"), "").unwrap();
    assert!(t.lists("team.json").iter().all(|l| !l.contains("Priya")));
    t.b.write(&nothing, |_| drop(team::add(&t.dir("b"), "Priya").map_err(|e| e.to_string()).unwrap())).unwrap();
    // a save that was cut off, and its server is gone: said, with nothing changed
    std::fs::write(t.dir("b").join(".lorefile/bucket/trying.json"), "{}").unwrap();
    let said = team::remove(&t.dir("b"), "Priya").map_err(|e| e.to_string()).unwrap_err();
    assert!(said.contains("nothing was changed") && said.contains("start it again first"), "{}", said);
    assert!(t.lists("team.json").iter().all(|l| l.contains("Priya")));
}

/// A server that can't take the definitions' news, whatever the reason, still learns who was removed; one
/// that can't ask the bucket says so to whoever signs in.
#[test]
fn who_may_come_in_is_the_buckets_whatever_the_rest_does() {
    let t = two("stuck");
    let here = || std::fs::read_to_string(t.dir("b").join(".lorefile/team.json")).unwrap();
    std::fs::write(t.dir("b").join("ontology.yaml"), "name: hr\nformat: 5\n# by hand\n").unwrap();
    t.a.write(&nothing, |_| gone(&t.dir("a"), "Sam")).unwrap();
    let told = std::cell::Cell::new(false);
    assert!(t.b.write(&|m| told.set(m.access), |_| ()).unwrap_err().contains("ontology.yaml was changed in the folder"));
    assert!(told.get() && !here().contains("Sam") && here().contains("Priya"));
    assert!(t.b.sign_in(&nothing, |sure| sure), "the list is the bucket's, so Priya can sign in");
    // a current.json this Lorefile can't use, but for who is on the team
    let good = t.bucket.files()["hr/current.json"].clone();
    t.a.write(&nothing, |_| gone(&t.dir("a"), "Priya")).unwrap();
    let mut later = t.current();
    later["layout"] = json!(99);
    t.bucket.put("hr/current.json", later.to_string().as_bytes());
    assert!(t.b.write(&nothing, |_| ()).unwrap_err().contains("a newer Lorefile saved it"));
    assert!(!here().contains("Priya"));
    // one that says nothing of it, none, and no answer
    t.bucket.put("hr/current.json", b"{}");
    assert!(!t.b.sign_in(&nothing, |sure| sure));
    t.bucket.remove("hr/current.json");
    assert!(!t.b.sign_in(&nothing, |sure| sure));
    t.bucket.put("hr/current.json", &good);
    assert!(t.b.sign_in(&nothing, |sure| sure));
    t.bucket.rule(|_| Act::Say(503));
    assert!(!t.b.sign_in(&nothing, |sure| sure) && !t.b.sign_in(&nothing, |sure| sure));
}

/// The activity log when a folder meets its bucket again: whatever the bucket has of it isn't sent twice,
/// also when its pieces were put into one since.
#[test]
fn the_log_is_counted_once_however_its_pieces_lie() {
    let t = two("log");
    let line = |dir: &Path, n: usize| crate::proposals::log(dir, "Sam via page", "a line", &n.to_string()); // event: none (a test)
    (0..5).for_each(|n| t.a.write(&nothing, |_| line(&t.dir("a"), n)).unwrap());
    t.b.write(&nothing, |_| ()).unwrap();
    let log = |dir: &str| std::fs::read_to_string(t.dir(dir).join(".lorefile/activity.jsonl")).unwrap();
    (5..60).for_each(|n| t.a.write(&nothing, |_| line(&t.dir("a"), n)).unwrap());
    assert!(t.current()["log"].as_array().unwrap().len() < 50);
    assert_eq!((log("a").lines().count(), log("b").lines().count()), (60, 5));
    // the second one forgets its bucket, and has a line of its own by now
    let Two { bucket, at, a, b } = &t;
    let _ = (a, b);
    let again = at.join("c");
    for f in ["ontology.yaml", ".gitignore", ".lorefile/activity.jsonl"] {
        std::fs::create_dir_all(again.join(".lorefile")).unwrap();
        std::fs::copy(at.join("b").join(f), again.join(f)).unwrap();
    }
    let copied = std::process::Command::new("cp").arg("-R").arg(at.join("b/.git")).arg(again.join(".git")).status().unwrap();
    assert!(copied.success());
    line(&again, 60);
    let c = open(bucket, &again).unwrap();
    c.write(&nothing, |_| ()).unwrap();
    t.a.write(&nothing, |_| ()).unwrap();
    assert_eq!((log("a").lines().count(), log("c")), (61, log("a")));
}

/// Two servers fill one empty bucket at the same moment, each with its own folder. The second one finds the
/// bucket filled when its own save gets there, however late that is. It looks at the two as a start a moment later does:
/// another space stops it, with nothing changed anywhere; a copy that is ahead goes on, with all it has.
#[test]
fn the_second_of_two_first_starts_overwrites_nobody() {
    let at = std::env::temp_dir().join(format!("lorefile-bucket-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    let make = |name: &str| {
        let d = at.join(name);
        std::fs::create_dir_all(d.join("private")).unwrap();
        std::fs::write(d.join("ontology.yaml"), format!("name: {}\nformat: 5\n", name)).unwrap();
        std::fs::write(d.join("private/pay.yaml"), format!("terms:\n  - term: {} pay\n    means: Shift\n", name)).unwrap();
        team::add(&d, &format!("{} cook", name)).map_err(|e| e.to_string()).unwrap();
        d
    };
    let (hr, kitchen) = (make("Hr"), make("Kitchen"));
    let first = StandIn::start();
    drop(open(&first, &hr).unwrap());
    let copy = at.join("copy");
    assert!(std::process::Command::new("cp").arg("-R").arg(&hr).arg(&copy).status().unwrap().success());
    std::fs::remove_dir_all(copy.join(".lorefile/bucket")).unwrap();
    std::fs::write(copy.join("glossary.yaml"), "terms:\n  - term: rota\n    means: Shift\n").unwrap();
    crate::edit::join_history(&copy, "Dana via page", "One more word").unwrap();
    let seen = |d: &Path| {
        let mut all: Vec<(PathBuf, Vec<u8>)> = walkdir::WalkDir::new(d).into_iter().flatten().filter(|e| e.file_type().is_file() && !["bucket", "objects", "logs"].iter().any(|p| e.path().components().any(|c| c.as_os_str() == *p))).map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap())).collect();
        all.sort();
        all
    };
    for when in 2..9 {
        let b = StandIn::start();
        let before = seen(&kitchen);
        b.meanwhile(when, first.files());
        match open(&b, &kitchen) {
            // it was through before the other one came
            Ok(_) => assert_ne!(b.files()["hr/current.json"], first.files()["hr/current.json"], "{}", when),
            Err(said) => {
                assert!(said.contains("hold two different spaces"), "{}: {}", when, said);
                assert_eq!(seen(&kitchen), before, "{}: the folder changed", when);
                assert_eq!(b.files()["hr/current.json"], first.files()["hr/current.json"], "{}: the bucket changed", when);
            }
        }
        for made in [".git", ".gitignore", ".lorefile"] {
            let _ = std::fs::remove_dir_all(kitchen.join(made)).or_else(|_| std::fs::remove_file(kitchen.join(made)));
        }
        team::add(&kitchen, "Kitchen cook").map_err(|e| e.to_string()).unwrap();
        let (b, ahead) = (StandIn::start(), at.join(format!("ahead-{}", when)));
        assert!(std::process::Command::new("cp").arg("-R").arg(&copy).arg(&ahead).status().unwrap().success());
        b.meanwhile(when, first.files());
        drop(open(&b, &ahead).unwrap_or_else(|e| panic!("{}: {}", when, e)));
        drop(open(&b, &at.join(format!("new-{}", when))).unwrap());
        assert!(at.join(format!("new-{}/glossary.yaml", when)).exists(), "{}: the copy's own word is lost", when);
    }
    let _ = std::fs::remove_dir_all(&at);
}

/// Sam is added in a terminal. The save goes in, and nobody hears of it. Sam is taken off in the terminal while
/// the bucket is silent: the bucket's Sam is not a new one then. The same with the server started again in between.
#[test]
fn taken_off_after_a_save_that_gave_no_answer() {
    for again in [false, true] {
        for kind in ["team.json", "tokens.json"] {
            let Two { bucket, at, a, b } = &mut two(&format!("unsure-{}-{}", again, kind));
            let dir = at.join("a");
            match kind {
                "team.json" => drop(team::add(&dir, "Zoe").map_err(|e| e.to_string()).unwrap()),
                _ => drop(tokens::add(&dir, "zoe", tokens::Level::Propose, false, None, None).map_err(|e| e.to_string()).unwrap()),
            }
            bucket.lose_the_next_swap();
            a.write(&nothing, |_| ()).unwrap_err();
            assert!(bucket.reached(Act::DoAndCut));
            if again {
                // (the folder is one server's at a time)
                bucket.well();
                let other = open(bucket, &at.join("other")).unwrap();
                bucket.rule(|_| Act::Cut);
                drop(std::mem::replace(a, other));
                *a = open(bucket, &dir).unwrap();
            }
            match kind {
                "team.json" => gone(&dir, "Zoe"),
                _ => tokens::revoke(&dir, "zoe").map_err(|e| e.to_string()).unwrap(),
            }
            bucket.well();
            for s in [&*a, &*b, &*a] {
                s.write(&nothing, |_| ()).unwrap();
            }
            for d in ["a", "b"] {
                let list = std::fs::read_to_string(at.join(d).join(".lorefile").join(kind)).unwrap().to_lowercase();
                assert!(!list.contains("zoe") && (list.contains("sam") || list.contains("claude")), "{} {}: {}", kind, d, list);
            }
        }
    }
}

/// A list that was deleted is an empty one, on every server, and whoever was on it stays off: also on a server
/// that can't take the rest of the news, and with an old copy of the folder that forgot its bucket.
#[test]
fn a_deleted_list_is_an_empty_one() {
    let t = two("deleted");
    let old = t.at.join("old");
    assert!(std::process::Command::new("cp").arg("-R").arg(t.dir("a")).arg(&old).status().unwrap().success());
    std::fs::remove_dir_all(old.join(".lorefile/bucket")).unwrap();
    std::fs::write(t.dir("b").join("ontology.yaml"), "name: hr\nformat: 5\n# by hand\n").unwrap();
    for list in ["team.json", "tokens.json"] {
        std::fs::remove_file(t.dir("a").join(".lorefile").join(list)).unwrap();
    }
    t.a.write(&nothing, |_| ()).unwrap();
    t.b.write(&nothing, |_| ()).unwrap_err();
    let empty = |d: &Path| team::list(d).unwrap().is_empty() && tokens::list(d).unwrap().is_empty();
    assert!(empty(&t.dir("a")) && empty(&t.dir("b")));
    let c = open(&t.bucket, &old).unwrap();
    c.write(&nothing, |_| ()).unwrap();
    t.a.write(&nothing, |_| ()).unwrap();
    assert!(empty(&old) && empty(&t.dir("a")) && !t.kept("team.json").contains("Sam"));
}

/// A folder that can't be read is not an empty one.
#[cfg(unix)]
#[test]
fn what_cannot_be_read_is_not_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let t = two("unread");
    t.a.write(&nothing, |_| {
        std::fs::create_dir_all(t.dir("a").join("private/pay")).unwrap();
        std::fs::create_dir_all(t.dir("a").join(".lorefile/proposals")).unwrap();
        std::fs::write(t.dir("a").join("private/pay/rates.yaml"), "terms: []\n").unwrap();
        std::fs::write(t.dir("a").join(".lorefile/proposals/p-1.json"), "{}").unwrap();
    })
    .unwrap();
    for folder in ["private/pay", ".lorefile/proposals"] {
        let (dir, before) = (t.dir("a").join(folder), t.current()["files"].clone());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        // (root reads everything)
        if std::fs::read_dir(&dir).is_err() {
            let said = t.a.write(&nothing, |_| ()).unwrap_err();
            assert!(said.contains(folder) && said.contains("can't be read"), "{}", said);
        }
        assert_eq!(t.current()["files"], before);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        t.a.write(&nothing, |_| ()).unwrap();
        t.b.write(&nothing, |_| ()).unwrap();
        assert!(t.dir("b").join("private/pay/rates.yaml").exists() && t.dir("b").join(".lorefile/proposals/p-1.json").exists());
    }
}

/// A folder under `private/` gets other capitals, or a file takes its name: it is so everywhere after one save,
/// and two Macs don't save the two names back and forth.
#[test]
fn a_private_folder_with_other_capitals_settles() {
    let t = two("capitals");
    let (a, b) = (t.dir("a").join("private"), t.dir("b").join("private"));
    t.a.write(&nothing, |_| {
        std::fs::create_dir_all(a.join("Pay")).unwrap();
        std::fs::write(a.join("Pay/rates.yaml"), "terms: []\n").unwrap();
    })
    .unwrap();
    t.b.write(&nothing, |_| ()).unwrap();
    // what nobody saves stays in the folder, and the folder with it
    std::fs::write(b.join("Pay/.DS_Store"), "x").unwrap();
    std::fs::rename(a.join("Pay"), a.join("x")).unwrap();
    std::fs::rename(a.join("x"), a.join("pay")).unwrap();
    let mut last = Json::Null;
    for _ in 0..3 {
        last = t.current()["saves"].clone();
        t.a.write(&nothing, |_| ()).unwrap();
        t.b.write(&nothing, |_| ()).unwrap();
    }
    assert_eq!(t.current()["saves"], last, "still at it");
    let names = |d: &Path| std::fs::read_dir(d).unwrap().flatten().filter(|e| e.path().join("rates.yaml").exists() || e.path().is_file()).map(|e| e.file_name().into_string().unwrap()).collect::<Vec<_>>();
    assert_eq!((names(&a), names(&b)), (vec!["pay".to_string()], vec!["pay".to_string()]));
    std::fs::remove_file(b.join("pay/.DS_Store")).unwrap_or_default();
    std::fs::remove_dir_all(a.join("pay")).unwrap();
    std::fs::write(a.join("pay"), "a note\n").unwrap();
    t.a.write(&nothing, |_| ()).unwrap();
    t.b.write(&nothing, |_| ()).unwrap();
    assert_eq!(std::fs::read_to_string(b.join("pay")).unwrap(), "a note\n");
}

// --- a start that is cut off halfway through filling a folder (#118) -----------------------------------------

/// A start of `dir` that runs out of open files at the `fill`th step of filling it, and in the first `empty`
/// tries to empty it again.
fn open_faulty(bucket: &StandIn, dir: &Path, fill: usize, empty: usize) -> Result<Home, String> {
    let faults = Faults::default();
    faults.fill.store(fill, std::sync::atomic::Ordering::Relaxed);
    faults.empty.store(empty, std::sync::atomic::Ordering::Relaxed);
    Home::with_faults(dir, "gs://restaurant/hr".into(), Box::new(google::Google::at(&bucket.url, "hr/")), faults)
}

/// Every file in the folder that isn't Lorefile's own note of the bucket (its lock, its copies of the bucket's
/// files, and what it moved aside) or the line that keeps git out of `.lorefile/`, with its text.
fn left(dir: &Path) -> Vec<(String, String)> {
    let own = dir.join(".lorefile/bucket");
    let mut all: Vec<(String, String)> = walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file() && !e.path().starts_with(&own) && e.path() != dir.join(".lorefile/.gitignore")).map(|e| (e.path().strip_prefix(dir).unwrap().to_string_lossy().into_owned(), String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned())).collect();
    all.sort();
    all
}

/// A bucket with a space in it, made from the folder `a`: a definition, a private file, two people and a token.
fn filled(at: &Path) -> StandIn {
    let a = at.join("a");
    std::fs::create_dir_all(a.join("private")).unwrap();
    std::fs::write(a.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    std::fs::write(a.join("private/pay.yaml"), "terms:\n  - term: tronc\n    means: Shift\n").unwrap();
    for name in ["Sam", "Priya"] {
        team::add(&a, name).map_err(|e| e.to_string()).unwrap();
    }
    tokens::add(&a, "claude", tokens::Level::Propose, false, None, None).map_err(|e| e.to_string()).unwrap();
    let bucket = StandIn::start();
    drop(open(&bucket, &a).unwrap());
    bucket
}

fn scratch(tag: &str) -> PathBuf {
    let at = std::env::temp_dir().join(format!("lorefile-bucket-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    crate::edit::canon(&at)
}

/// The process runs out of open files at each step of filling an empty folder in turn. Each time the folder is
/// empty again after the start, the error says why, and the next start opens the space.
#[test]
fn a_fill_cut_off_at_any_step_leaves_the_folder_empty() {
    let at = scratch("cut-fill");
    let bucket = filled(&at);
    let names = |d: &Path| left(d).into_iter().map(|(f, _)| f).filter(|f| !f.starts_with(".git/")).collect::<Vec<_>>();
    // what a start that isn't cut off brings
    drop(open(&bucket, &at.join("whole")).unwrap());
    let whole = names(&at.join("whole"));
    assert!(whole.contains(&"ontology.yaml".to_string()) && whole.contains(&".lorefile/team.json".to_string()), "{:?}", whole);
    let mut cut = 0;
    for step in 1.. {
        let c = at.join(format!("c-{}", step));
        match open_faulty(&bucket, &c, step, 0) {
            Ok(_) => break,
            Err(said) => {
                cut += 1;
                assert!(said.contains(&super::home::out_of_files_said()), "{}: the reason is missing: {}", step, said);
                assert!(!said.contains("could not be emptied"), "{}: {}", step, said);
                assert_eq!(left(&c), vec![], "{}: the folder isn't empty: {}", step, said);
                assert!(!c.join(".git").exists() && !c.join(".lorefile/bucket/trying.json").exists() && !c.join(".lorefile/bucket/known.json").exists(), "{}", step);
            }
        }
        drop(open(&bucket, &c).unwrap_or_else(|e| panic!("{}: the next start: {}", step, e)));
        assert_eq!(names(&c), whole, "{}: the next start", step);
        assert!(step < 50, "the fill never got through");
    }
    // before the history, after it, before its files are laid, between them, and after
    assert!(cut >= 5, "only {} steps", cut);
    let _ = std::fs::remove_dir_all(&at);
}

/// The process is still out of open files when it empties the folder again: the error says why the start
/// failed, and the folder stays marked as half filled. The next start that can't empty it either says so; the
/// one after it empties the folder first, and opens the space.
#[test]
fn a_folder_that_could_not_be_emptied_is_emptied_by_the_next_start() {
    let at = scratch("cut-empty");
    let bucket = filled(&at);
    let c = at.join("c");
    // the definitions are there, and some of the lists
    let said = open_faulty(&bucket, &c, 5, 99).err().expect("it opened");
    assert!(said.starts_with("writing ") && said.contains(&super::home::out_of_files_said()), "the reason comes first: {}", said);
    assert!(said.contains("could not be emptied again yet") && said.contains("the next start empties it first"), "{}", said);
    assert!(c.join("ontology.yaml").exists() && c.join(".lorefile/bucket/trying.json").exists(), "{}", said);
    let said = open_faulty(&bucket, &c, 0, 99).err().expect("it opened");
    assert!(said.contains("is still half filled by a start that was cut off") && said.contains(&super::home::out_of_files_said()), "{}", said);
    assert!(c.join(".lorefile/bucket/trying.json").exists(), "{}", said);
    // a whole fill that only couldn't say it was over is filled again too
    let home = open(&bucket, &c).unwrap();
    assert!(!c.join(".lorefile/bucket/trying.json").exists());
    let lists = |d: &Path| ["team.json", "tokens.json"].map(|f| std::fs::read_to_string(d.join(".lorefile").join(f)).unwrap());
    assert_eq!(lists(&c), lists(&at.join("a")));
    assert_eq!(std::fs::read_to_string(c.join("private/pay.yaml")).unwrap(), std::fs::read_to_string(at.join("a/private/pay.yaml")).unwrap());
    home.write(&nothing, |_| team::add(&c, "Lee").map_err(|e| e.to_string()).unwrap()).unwrap();
    drop(home);
    std::fs::write(c.join(".lorefile/bucket/trying.json"), serde_json::to_vec(&json!({ "step": "Fill", "had": [], "left": {} })).unwrap()).unwrap();
    drop(open(&bucket, &c).unwrap());
    assert!(std::fs::read_to_string(c.join(".lorefile/team.json")).unwrap().contains("Lee"));
    let _ = std::fs::remove_dir_all(&at);
}

/// What a person had in the folder before the start stays, word for word: a note of their own, and rows in
/// private/data/. What the fill brought into private/ is moved aside, as the folder was there before.
#[test]
fn a_fill_cut_off_keeps_what_was_there() {
    let at = scratch("cut-own");
    let bucket = filled(&at);
    let c = at.join("c");
    std::fs::create_dir_all(c.join("private/data")).unwrap();
    std::fs::write(c.join("notes.txt"), "mine\n").unwrap();
    std::fs::write(c.join("private/data/rows.csv"), "a,b\n").unwrap();
    let before = left(&c);
    for step in 1..50 {
        match open_faulty(&bucket, &c, step, 0) {
            Ok(_) => break,
            Err(said) => {
                assert!(said.contains("This folder has files of its own"), "{}: {}", step, said);
                assert_eq!(left(&c), before, "{}: {}", step, said);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&at);
}

/// A folder that holds another space is still refused, and stays as it was.
#[test]
fn a_folder_of_another_space_is_still_refused() {
    let at = scratch("cut-other");
    let bucket = filled(&at);
    let k = at.join("kitchen");
    std::fs::create_dir_all(&k).unwrap();
    std::fs::write(k.join("ontology.yaml"), "name: kitchen\nformat: 5\n").unwrap();
    let other = StandIn::start();
    drop(Home::with(&k, "gs://restaurant/kitchen".into(), Box::new(google::Google::at(&other.url, "kitchen/"))).unwrap());
    // (the bucket's packs may be fetched to compare the two histories)
    let mine = |d: &Path| left(d).into_iter().filter(|(f, _)| !f.starts_with(".git/objects/") && !f.starts_with(".git/logs/")).collect::<Vec<_>>();
    let before = mine(&k);
    let said = open(&bucket, &k).err().expect("it opened");
    assert!(said.contains("hold two different spaces"), "{}", said);
    assert_eq!(mine(&k), before);
    let _ = std::fs::remove_dir_all(&at);
}

/// A `Home` that is dropped closes what it opened (#115): opened and dropped a hundred times, no more files
/// are open than before, and each next start has the folder at once (a lock still held would keep it out).
#[cfg(unix)]
#[test]
fn a_home_that_is_dropped_leaves_nothing_open() {
    let at = scratch("dropped");
    let bucket = filled(&at);
    let c = at.join("c");
    drop(open(&bucket, &c).unwrap());
    let open_now = || std::fs::read_dir("/dev/fd").unwrap().count();
    let before = open_now();
    for n in 0..100 {
        drop(open(&bucket, &c).unwrap_or_else(|e| panic!("{}: {}", n, e)));
    }
    // (other tests open files meanwhile; one left open by each start would be a hundred)
    assert!(open_now() < before + 50, "{} files open before, {} after", before, open_now());
    let _ = std::fs::remove_dir_all(&at);
}

/// A space kept in a bucket learns nothing of the folder beside it, which may be another company's: a
/// rule or a reference names no space there, with the same words whether that space is there or not.
/// Two plain folders still see each other.
#[test]
fn a_space_in_a_bucket_learns_nothing_of_the_one_beside_it() {
    use crate::ontology::Ontology;
    let at = scratch("neighbour");
    let space = |dir: &Path, name: &str| {
        std::fs::create_dir_all(dir.join("types")).unwrap();
        std::fs::write(dir.join("ontology.yaml"), format!("name: {}\nformat: 5\n", name)).unwrap();
    };
    for pair in ["plain", "bucket"] {
        space(&at.join(pair).join("acme"), "acme");
        space(&at.join(pair).join("globex"), "globex");
        std::fs::write(at.join(pair).join("globex/types/secret_plan.yaml"), "entity: SecretPlan\ndescription: What globex plans.\nproperties:\n  id: { type: string, key: true, description: Its number. }\n").unwrap();
    }
    let rule = |root: &Path, text: &str| {
        crate::rules::set_space(root);
        crate::rules::eval(&crate::rules::compile(text).unwrap(), &indexmap::IndexMap::new())
    };
    let plain = at.join("plain/acme");
    assert_eq!(rule(&plain, r#"defined("globex:entity:SecretPlan")"#), Ok(true), "plain folders see each other");
    let bucket = StandIn::start();
    let acme = at.join("bucket/acme");
    let home = open(&bucket, &acme).unwrap();
    for f in ["defined", "accepted"] {
        let there = rule(&acme, &format!(r#"{}("globex:entity:SecretPlan")"#, f));
        let not = rule(&acme, &format!(r#"{}("nobody:entity:SecretPlan")"#, f));
        assert!(there.is_err() && there == not.map_err(|e| e.replace("nobody", "globex")), "{}: {:?}", f, there);
    }
    let ont = Ontology::from_raw(crate::loader::load(&acme).unwrap());
    let there = crate::rules::resolve_ref(&ont, "globex:entity:SecretPlan", false);
    assert_eq!(there, crate::rules::resolve_ref(&ont, "nobody:entity:SecretPlan", false).map_err(|e| e.replace("nobody", "globex")));
    assert!(there.is_err());
    // the space itself it still names
    assert_eq!(rule(&acme, r#"defined("acme:entity:SecretPlan")"#), Ok(false));
    drop(home);
    let _ = std::fs::remove_dir_all(&at);
}

/// A `uses:` written into a space kept in a bucket after it started reads nothing beside it, which may
/// be another company's space. A plain folder still uses the space beside it.
#[test]
fn a_space_in_a_bucket_uses_nothing_beside_it() {
    let at = scratch("uses");
    for name in ["acme", "globex"] {
        std::fs::create_dir_all(at.join("plain").join(name)).unwrap();
        std::fs::create_dir_all(at.join("bucket").join(name)).unwrap();
        for pair in ["plain", "bucket"] {
            std::fs::write(at.join(pair).join(name).join("ontology.yaml"), format!("name: {}\nformat: 5\n", name)).unwrap();
        }
    }
    let bucket = StandIn::start();
    let acme = at.join("bucket/acme");
    let home = open(&bucket, &acme).unwrap();
    let uses = "name: acme\nformat: 5\nuses:\n  - space: globex\n";
    std::fs::write(acme.join("ontology.yaml"), uses).unwrap();
    std::fs::write(at.join("plain/acme/ontology.yaml"), uses).unwrap();
    assert!(crate::compose::base_dirs(&acme).is_empty());
    assert_eq!(crate::compose::base_dirs(&at.join("plain/acme")), vec![at.join("plain/globex")]);
    drop(home);
    let _ = std::fs::remove_dir_all(&at);
}

/// Settled suggestions (0.4.24). A bucket that a Lorefile before 0.4.24 filled keeps a card for each suggestion ever
/// made: a server reads it as before, and its next save moves the decided ones into a piece and the index. A new
/// server then fetches the index and what waits, and a piece only when a card of it is asked for; every list says
/// the same on each server, and a save of a server without the piece keeps it in the bucket.
#[test]
fn decided_suggestions_go_into_a_piece_a_new_server_fetches_when_asked() {
    let at = scratch("settled");
    let a = at.join("a");
    std::fs::create_dir_all(a.join(".lorefile/proposals")).unwrap();
    std::fs::write(a.join("ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
    crate::spaces::lorefile_dir(&a).unwrap();
    let id = |i: usize| format!("p-20261201-1000{:02}-{}", i % 60, i);
    for i in 0..60 {
        let status = if i % 12 == 0 { "pending" } else { "accepted" };
        let text = format!("terms:\n  - term: tronc {}\n    means: Shift\n", i);
        let card = json!({ "id": id(i), "file": "glossary.yaml", "content": text, "before": "", "via": "agent via MCP (token \"claude\")", "created_at": format!("2026-12-01T10:00:{:02}Z", i), "status": status, "ok": true, "summary": format!("added word tronc {}", i), "accepted_by": "Priya via page", "files": [{ "file": "glossary.yaml", "content": text, "before": "", "summary": format!("added word tronc {}", i) }] });
        std::fs::write(a.join(format!(".lorefile/proposals/{}.json", id(i))), serde_json::to_string_pretty(&card).unwrap()).unwrap();
    }
    let bucket = StandIn::start();
    let first = open(&bucket, &a).unwrap();
    let current = || serde_json::from_slice::<Json>(&bucket.files()["hr/current.json"]).unwrap();
    let names = |c: &Json, start: &str| c["files"].as_object().unwrap().keys().filter(|k| k.starts_with(start)).count();
    let shown = |dir: &Path| crate::proposals::list(dir).iter().map(|p| format!("{} {} {} {}", p.id, p.status, p.summary, p.state_words())).collect::<Vec<_>>();
    // as 0.4.23 keeps them: a card each, read as before by another server, and a read moves none
    assert_eq!(names(&current(), "proposals/"), 60);
    let b = at.join("b");
    let second = open(&bucket, &b).unwrap();
    assert_eq!(shown(&b), shown(&a));
    assert_eq!(crate::proposals::waiting(&b).len(), 5);
    assert_eq!(std::fs::read_dir(b.join(".lorefile/proposals")).unwrap().count(), 60);
    let was = bucket.files()["hr/current.json"].len();
    // the first save moves them
    first.write(&nothing, |_| ()).unwrap();
    let c = current();
    assert_eq!((names(&c, "proposals/"), names(&c, "settled.jsonl"), names(&c, "settled-")), (5, 1, 1), "{}", c);
    assert!(bucket.files()["hr/current.json"].len() < was / 3);
    // a new server: the index and what waits, no piece
    let cold = at.join("c");
    let third = open(&bucket, &cold).unwrap();
    let piece = |dir: &Path| std::fs::read_dir(dir.join(".lorefile/settled")).map(|d| d.flatten().filter(|e| e.file_name() != "index.jsonl").count()).unwrap_or(0);
    assert!(cold.join(".lorefile/settled/index.jsonl").exists());
    assert_eq!((piece(&cold), std::fs::read_dir(cold.join(".lorefile/proposals")).unwrap().count()), (0, 5));
    assert_eq!(shown(&cold), shown(&a));
    // a card's own page: its piece comes from the bucket, whole
    let whole = crate::proposals::get(&cold, &id(7)).unwrap();
    assert!(whole.content.contains("tronc 7") && !whole.slim, "{:?}", whole);
    assert_eq!(piece(&cold), 1);
    // the second server takes the news: the cards go, the index comes, the piece stays in the bucket
    second.write(&nothing, |_| ()).unwrap();
    assert_eq!((piece(&b), std::fs::read_dir(b.join(".lorefile/proposals")).unwrap().count()), (0, 5));
    assert_eq!(shown(&b), shown(&a));
    // a save on it, without the piece, keeps the piece in the bucket
    second.write(&nothing, |_| std::fs::write(b.join(".lorefile/earlier.jsonl"), "{}\n").unwrap()).unwrap();
    assert_eq!(names(&current(), "settled-"), 1);
    assert_eq!(crate::proposals::get(&b, &id(11)).unwrap().summary, "added word tronc 11");
    drop((first, second, third));
    let _ = std::fs::remove_dir_all(&at);
}

/// Somebody who saves through one server and reads through the other at once sees their save (0.4.29): a
/// read for them asks the bucket now. A plain read asks at most every `LOOK`, so in that moment it may not.
#[test]
fn a_save_through_one_server_is_read_at_once_through_the_other() {
    let t = two("read-now");
    t.a.read_in(None, &nothing, |_| ());
    t.b.read_in(None, &nothing, |_| ());
    let looked = std::time::Instant::now();
    t.a.write(&nothing, |_| drop(team::add(&t.dir("a"), "Rosa").map_err(|e| e.to_string()).unwrap())).unwrap();
    let has_rosa = || team::list(&t.dir("b")).unwrap().iter().any(|r| r.name == "Rosa");
    // a plain read a moment after its last look asks nothing, and keeps what it had
    t.b.read_in(None, &nothing, |_| ());
    if looked.elapsed() < Duration::from_millis(1500) {
        assert!(!has_rosa(), "a plain read within LOOK does not ask the bucket");
    }
    // a read for somebody who may have saved asks now, and brings the save in
    t.b.read_in_now(None, &nothing, |_| ());
    assert!(has_rosa(), "a read now has the other server's save");
    // and again at once: nothing moved, so it costs one small question and changes nothing
    t.b.read_in_now(None, &nothing, |_| ());
    assert!(has_rosa());
}

/// A bucket that doesn't answer: a read now asks once, then waits out `LOOK_DOWN` like any read, so a slow or
/// failing bucket never holds up every request (0.4.29 review).
#[test]
fn a_read_now_waits_while_the_bucket_is_down() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let t = two("read-now-down");
    t.b.read_in(None, &nothing, |_| ());
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    t.bucket.rule(move |c| {
        if !c.write {
            count.fetch_add(1, Ordering::SeqCst);
        }
        Act::Say(503)
    });
    let began = std::time::Instant::now();
    for _ in 0..5 {
        t.b.read_in_now(None, &nothing, |_| ());
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1, "asked once, then it waits");
    assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    t.bucket.well();
}

/// Many reads at once right after another server saved: the news is brought in once, and the others find it here.
#[test]
fn reads_at_once_bring_the_news_in_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let t = two("read-now-many");
    t.a.read_in(None, &nothing, |_| ());
    t.b.read_in(None, &nothing, |_| ());
    t.a.write(&nothing, |_| drop(team::add(&t.dir("a"), "Rosa").map_err(|e| e.to_string()).unwrap())).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    t.bucket.rule(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Act::Do
    });
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| t.b.read_in_now(None, &nothing, |_| ()));
        }
    });
    assert!(team::list(&t.dir("b")).unwrap().iter().any(|r| r.name == "Rosa"));
    // eight small questions, and one settle's worth of calls: never a settle for each read
    let n = asked.load(Ordering::SeqCst);
    assert!(n <= 16, "{} calls to the bucket for 8 reads", n);
    t.bucket.well();
}
