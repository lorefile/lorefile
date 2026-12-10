//! Two working copies of one bucket in one process, with the moments between two steps held open: what
//! tests/bucket.rs, with whole servers, could only meet by luck.

use super::home::Home;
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
    assert!(said.contains("nothing was changed") && said.contains("start it first"), "{}", said);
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
