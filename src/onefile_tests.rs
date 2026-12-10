//! The one-file export (#99): what goes in comes back, a file from a stranger has an agent's powers
//! and no more, and nothing private is in a file nobody asked to hold it.

use super::*;
use crate::{Change as Ops, Decider, Note, Space, SummaryAsk};
use std::path::PathBuf;

/// A scratch folder of its own, gone when dropped.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-onefile-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(edit::canon(&d))
    }
    fn space(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = self.0.join(name);
        for (f, t) in files {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), t).unwrap();
        }
        d
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str = "name: shop\nformat: 5\n";
const ORDER: &str = "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n";

fn yaml(dir: &Path) -> Vec<(String, String)> {
    crate::store::folder::list(dir).unwrap().into_iter().map(|f| (f.clone(), std::fs::read_to_string(dir.join(&f)).unwrap())).collect()
}

fn term(t: &str) -> Ops {
    Ops::ops([json!({ "op": "add_term", "term": t, "means": "Order", "description": "A word." })])
}

/// Every shipped example goes into a file and comes back: the same YAML, byte for byte, the same
/// summary, and the same file again.
#[test]
fn every_shipped_example_comes_back_byte_for_byte() {
    for name in ["ecommerce", "b2b-sales", "saas-pricing", "supply-chain"] {
        let t = Tmp::new("round");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(name);
        let (tar, into) = (t.0.join("x.tar"), t.0.join(name));
        let w = export(&dir, &tar, false).unwrap();
        assert!(export(&dir, &tar, false).unwrap_err().contains("exists already"), "never written over");
        let l = load(&tar, &into, true, "person via CLI").unwrap();
        assert_eq!((l.files, yaml(&into)), (w.files, yaml(&dir)), "{}", name);
        let summary = |d: &Path| Space::load(d).unwrap().summary(&SummaryAsk::new()).unwrap();
        assert_eq!(summary(&into), summary(&dir), "{}", name);
        assert!(!into.join("data").exists(), "rows stay where they are");
        let (again, _) = pack(&into, false, &LIMITS).unwrap();
        let files = |b: &[u8]| unpack(b, &LIMITS).unwrap().files;
        assert_eq!(files(&again), files(&std::fs::read(&tar).unwrap()));
    }
}

/// A shop with a history, an accepted change, and one waiting proposal of each kind.
fn busy(t: &Tmp) -> PathBuf {
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER), ("sources/shop.yaml", "connection: shop\nkind: bigquery\ndescription: The shop's tables.\n"), ("logic/money.yaml", "metrics:\n  - metric: orders\n    description: How many orders.\n    owner: Sales\n    sql: select count(*) from orders\n")]);
    edit::init_space(&dir, &dir, "person via CLI");
    let s = Space::load(&dir).unwrap();
    assert!(s.validate().ok(), "{:?}", s.validate().diagnostics());
    s.propose(&term("basket"), &Note::new("Support says basket").from_agent("shop-assistant")).unwrap();
    let w = s.proposals().unwrap().remove(0);
    s.accept(&w, &Decider::person("Priya")).unwrap();
    let s = Space::load(&dir).unwrap();
    s.propose(&term("purchase"), &Note::new("Sales says purchase").from_agent("crm-agent")).unwrap();
    let run = crate::Run::new("weekly orders", "2026-12-04").step(2, "open the till drawer", "a quokka sat in it").claim(json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, listed by its number.", "evidence_step": 2 })).answers("Sam", []);
    assert!(s.learn_run(&run).unwrap().saved);
    let l = crate::spaces::Loaded::open(&dir, false).unwrap();
    let cfg = edit::EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Auto, git_silent: false, own: false, reviewed: false }.for_space(&dir, &dir);
    let g = edit::grade(&dir, cfg, &l.report, &edit::GradeOp::Accept { kind: trust::Kind::Metric, name: "orders".into() }, "Priya via page");
    assert!(g.written, "{:?}", g.refused);
    let l = crate::spaces::Loaded::open(&dir, false).unwrap();
    let server = crate::mcp::Server::with_data(&l.ont, l.data());
    let said = server.call_tool("propose_change", &json!({ "file": "types/customer.yaml", "content": "entity: Customer\ndescription: Who buys.\nproperties:\n  customer_id: { type: string, key: true, description: The id. }\n", "reason": "we sell to people" }));
    assert_ne!(said["isError"], json!(true), "{}", said);
    let said = server.call_tool("propose_patch", &json!({ "op": "record_check", "kind": "metric", "name": "orders", "against": "shop", "note": "matched the till" }));
    assert_ne!(said["isError"], json!(true), "{}", said);
    dir
}

/// What waits, waits again: the same change, why and from whom, as an agent's and from a file; a
/// run's proposal is still a run's, without its step texts. The past changes come as a list, apart
/// from the log, and the loaded space starts a history of its own.
#[test]
fn proposals_and_past_changes_come_along() {
    let t = Tmp::new("busy");
    let dir = busy(&t);
    let (tar, into) = (t.0.join("shop.tar"), t.0.join("loaded"));
    let w = export(&dir, &tar, false).unwrap();
    assert_eq!(w.proposals, 4, "{:?}", w);
    let bytes = String::from_utf8_lossy(&std::fs::read(&tar).unwrap()).to_string();
    assert!(!bytes.contains("quokka") && !bytes.contains("till drawer"), "a run's step texts stay where the run was saved");
    // a report of a check is about a definition someone accepted: here nobody has, unless asked
    let bare = load(&tar, &t.0.join("bare"), false, "person via CLI").unwrap();
    assert!(bare.proposals == 3 && bare.notes.iter().any(|n| n == "Left out: 1 report that a definition was checked. Each is about a grade, and the grades were not loaded (--keep-grades, only for your own export)."), "{:?}", bare);
    assert!(!bare.notes.iter().any(|n| n.contains("not apply")), "{:?}", bare);
    let l = load(&tar, &into, true, "person via CLI").unwrap();
    assert_eq!(l.proposals, 4, "{:?}", l);
    let would = |d: &Path| {
        let now = crate::spaces::Loaded::open(d, false).unwrap();
        let mut v: Vec<String> = proposals::list(d).iter().filter(|p| p.status == "pending").map(|p| match (&p.check, review::prepare(&now.ont, p)) {
            (Some(c), _) => format!("check {:?}", c),
            (_, review::Prepared::Fresh { files, .. } | review::Prepared::Replayed { files, .. }) => format!("{} {:?}", p.reason, files),
            (_, review::Prepared::Stale { why }) => panic!("{}", why),
        }).collect();
        v.sort();
        v
    };
    assert_eq!(would(&into), would(&dir));
    let there = proposals::list(&into);
    assert!(there.iter().all(|p| p.via.starts_with("agent via file")), "{:?}", there.iter().map(|p| &p.via).collect::<Vec<_>>());
    assert!(there.iter().any(|p| p.via == "agent via file (crm-agent)"));
    let run = there.iter().find_map(|p| p.run.as_ref()).expect("a run's proposal");
    assert_eq!((run.name.as_str(), run.by.as_str(), run.claims[0].steps[0].n, run.claims[0].confirmed), ("weekly orders", "Sam", 2, false));
    // each can be accepted here, the run's signed by who accepts it
    let s = Space::load(&into).unwrap();
    for w in s.proposals().unwrap() {
        s.accept(&w, &Decider::person("Ann")).unwrap_or_else(|e| panic!("{}: {}", w.summary, e));
    }
    assert!(yaml(&into).iter().any(|(_, t)| t.contains("by: Ann")), "the run's decision names who accepted it");
    if crate::history::available() == Some(true) {
        assert_eq!(l.history, "on");
        let old = past::read(&into).unwrap();
        assert_eq!((l.changes, old.len()), (w.changes, w.changes));
        assert!(old.iter().any(|c| c.text.contains("basket") && c.files.contains(&"glossary.yaml".to_string())), "{:?}", old);
        let own = Space::load(&into).unwrap().history(50).unwrap();
        assert!(own.iter().any(|e| e.summary == "Loaded shop from shop.tar") && !own.iter().any(|e| e.summary.contains("basket")), "{:?}", own);
        assert!(!proposals::activity(&into, 100).iter().any(|a| a["text"].as_str().unwrap().contains("basket")), "apart from the log");
        // and they travel on: the new space's own changes first, then these
        let next = pack(&into, false, &LIMITS).unwrap().1;
        assert_eq!(next.changes, own.len() + old.len());
    }
}

// ---------------------------------------------------------------------------
// A file from a stranger
// ---------------------------------------------------------------------------

type Entry<'a> = (&'a [u8], tar::EntryType, &'a str, &'a [u8]);

/// An archive with each name as given, which `tar::Builder` would refuse to write.
fn archive(entries: &[Entry]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for (name, kind, link, body) in entries {
        let mut h = tar::Header::new_old();
        h.as_old_mut().name[..name.len()].copy_from_slice(name);
        h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        h.set_entry_type(*kind);
        h.set_mode(0o644);
        h.set_size(body.len() as u64);
        h.set_cksum();
        b.append(&h, *body).unwrap();
    }
    b.into_inner().unwrap()
}

fn about(version: u64, format: u32, (files, proposals, changes): (usize, usize, usize)) -> Vec<u8> {
    json!({ "lorefile_file": version, "format": format, "written_by": "0", "space": "shop", "files": files, "proposals": proposals, "changes": changes }).to_string().into_bytes()
}

/// A file of these entries that is whole: it begins by saying what it holds, and has both lists.
fn whole(entries: &[Entry]) -> Vec<u8> {
    use tar::EntryType::Regular as F;
    let lines = |name: &[u8]| entries.iter().filter(|e| e.0 == name).flat_map(|e| e.3.split(|b| *b == b'\n')).filter(|l| !l.trim_ascii().is_empty()).count();
    let a = about(1, 5, (entries.iter().filter(|e| e.0.starts_with(b"space/")).count(), lines(b"proposals.jsonl"), lines(b"changes.jsonl")));
    let mut all: Vec<Entry> = vec![(b"lorefile.json", F, "", &a)];
    all.extend_from_slice(entries);
    for list in [&b"proposals.jsonl"[..], b"changes.jsonl"] {
        if !entries.iter().any(|e| e.0 == list) {
            all.push((list, F, "", b""));
        }
    }
    archive(&all)
}

/// A good file's entries, and these after them.
fn with(more: &[Entry]) -> Vec<u8> {
    use tar::EntryType::Regular as F;
    let mut all: Vec<Entry> = vec![(b"space/ontology.yaml", F, "", MANIFEST.as_bytes()), (b"space/types/order.yaml", F, "", ORDER.as_bytes())];
    all.extend_from_slice(more);
    whole(&all)
}

/// Load bytes as a file; what it said, and whether the target is as it was.
fn try_load(t: &Tmp, bytes: &[u8], limits: &Limits) -> Result<(Loaded, PathBuf), String> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let (f, fresh, empty) = (t.0.join(format!("{}.tar", n)), t.0.join(format!("new-{}", n)), t.0.join(format!("empty-{}", n)));
    std::fs::write(&f, bytes).unwrap();
    std::fs::create_dir(&empty).unwrap();
    let r = load_within(&f, &fresh, false, "person via CLI", limits);
    if r.is_err() {
        assert!(!fresh.exists(), "a refused file left a folder");
        assert!(load_within(&f, &empty, false, "person via CLI", limits).is_err());
        assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0, "a refused file wrote into an empty folder");
    }
    r.map(|l| (l, fresh))
}

#[test]
fn a_file_from_a_stranger_is_refused_whole() {
    use tar::EntryType::{Block, Directory, Fifo, Link, Regular as F, Symlink};
    let t = Tmp::new("hostile");
    let outside = t.0.join("outside.yaml");
    assert!(try_load(&t, &with(&[]), &LIMITS).is_ok(), "the file the others are made from is good");
    let abs = outside.to_string_lossy().to_string();
    let abs: Vec<u8> = format!("space/{}", abs.chars().take(80).collect::<String>()).into_bytes();
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("up", with(&[(b"space/../../outside.yaml", F, "", b"x: 1")]), "a path with .. in it"),
        ("up at the top", with(&[(b"../outside.yaml", F, "", b"x: 1")]), "a path with .. in it"),
        ("absolute", with(&[(b"/etc/outside.yaml", F, "", b"x: 1")]), "not something a space's file holds"),
        ("absolute inside", with(&[(&abs, F, "", b"x: 1")]), "relative to the ontology folder"),
        ("backslashes", with(&[(b"space/types\\..\\..\\a.yaml", F, "", b"x: 1")]), "backslashes"),
        ("symlink", with(&[(b"space/types/a.yaml", Symlink, "/etc/passwd", b"")]), "is a link"),
        ("hard link", with(&[(b"space/types/a.yaml", Link, "space/ontology.yaml", b"")]), "is a link"),
        ("pipe", with(&[(b"space/types/a.yaml", Fifo, "", b"")]), "not a plain file"),
        ("device", with(&[(b"space/types/a.yaml", Block, "", b"")]), "not a plain file"),
        ("folder", with(&[(b"space/types/", Directory, "", b"")]), "a folder"),
        ("sign-in", with(&[(b"space/.lorefile/tokens.yaml", F, "", b"x: 1")]), "hidden"),
        (".lorefile at the top", with(&[(b".lorefile/auth.toml", F, "", b"x")]), "not something a space's file holds"),
        ("sign-in, in its new place", with(&[(b"space/.git/lorefile/oauth.yaml", F, "", b"x: 1")]), "hidden"),
        (".git at the top", with(&[(b".git/lorefile/oauth.json", F, "", b"x")]), "not something a space's file holds"),
        ("git hook", with(&[(b"space/.git/hooks/post-commit", F, "", b"#!/bin/sh")]), "hidden"),
        ("not YAML", with(&[(b"space/run.sh", F, "", b"#!/bin/sh")]), "must be a YAML file"),
        ("rows", with(&[(b"space/types/data/a.yaml", F, "", b"x: 1")]), "not a path of a space's file"),
        ("dot path", with(&[(b"space/./types/a.yaml", F, "", b"x: 1")]), "not a path of a space's file"),
        ("twice", with(&[(b"space/types/order.yaml", F, "", ORDER.as_bytes())]), "in it twice"),
        ("twice on a Mac", with(&[(b"space/types/Order.yaml", F, "", ORDER.as_bytes())]), "upper and lower case"),
        ("a Windows device", with(&[(b"space/types/con.yaml", F, "", ORDER.as_bytes())]), "for a device"),
        ("a Windows stream", with(&[(b"space/types/a.yaml:b.yaml", F, "", ORDER.as_bytes())]), "Windows can't hold"),
        ("another name", with(&[(b"readme.txt", F, "", b"hello")]), "not something a space's file holds"),
        ("not text", with(&[(b"space/types/a.yaml", F, "", &[0xff, 0xfe, 0x00])]), "is not text"),
        ("a name that is not text", with(&[(b"space/types/\xff.yaml", F, "", b"x: 1")]), "a name that is not text"),
        ("two beginnings", with(&[(b"lorefile.json", F, "", b"{}")]), "does not begin with one"),
        ("no beginning", archive(&[(b"space/ontology.yaml", F, "", MANIFEST.as_bytes())]), "does not begin with one"),
        ("newer file", archive(&[(b"lorefile.json", F, "", &about(2, 5, (0, 0, 0)))]), "a newer Lorefile"),
        ("newer format", archive(&[(b"lorefile.json", F, "", &about(1, 6, (0, 0, 0)))]), "needs a newer Lorefile"),
        ("no space", whole(&[]), "no ontology.yaml"),
        ("not a tar", b"PK\x03\x04 this is a zip, or says so".repeat(40).to_vec(), "is not a whole file that `lorefile export --to` wrote"),
        ("nothing", Vec::new(), "it is empty"),
        // the second can't be made once the first is a file: the save fails part way
        ("a file that is a folder too", with(&[(b"space/types/a.yaml", F, "", b"# a"), (b"space/types/a.yaml/b.yaml", F, "", b"# b")]), "was not loaded"),
        ("a space with an error", with(&[(b"space/types/a.yaml", F, "", b"entity: A\nextends: Nobody\n")]), "so it was not loaded"),
        ("a base that is not here", whole(&[(b"space/ontology.yaml", F, "", b"name: shop\nformat: 5\nuses:\n  - space: base\n")]), "there is no space `base` beside this one"),
    ];
    for (what, bytes, words) in cases {
        let said = try_load(&t, &bytes, &LIMITS).map(|(l, _)| l).expect_err(what);
        assert!(said.contains(words), "{}: {}", what, said);
    }
    assert!(!outside.exists());
    // a name is printed without what a terminal would act on
    let said = try_load(&t, &with(&[(b"\x1b[2Jspace", F, "", b"")]), &LIMITS).map(|(l, _)| l).unwrap_err();
    assert!(!said.contains('\u{1b}'), "{:?}", said);
    // cut short
    let long = with(&[(b"space/types/a.yaml", F, "", &[b'#'; 4000])]);
    assert!(try_load(&t, &long[..long.len() - 4000], &LIMITS).is_err());
}

/// A copy or a download that stopped leaves a file that is cut. Wherever that is, between two entries
/// too, it is refused, or everything is in it: never a space without its proposals and no word of it.
#[test]
fn a_file_cut_short_is_never_taken_for_a_whole_one() {
    let t = Tmp::new("cut");
    let (good, w) = pack(&busy(&t), false, &LIMITS).unwrap();
    let all = |p: &Packed| (p.files.clone(), p.proposals.len(), p.changes.clone());
    let want = all(&unpack(&good[..], &LIMITS).unwrap());
    assert!(want.1 == 4 && want.1 == w.proposals, "{:?}", w);
    // every entry begins on a 512-byte line: each line, beside it, and in the middle of the block
    let (mut refused, mut last) = (0, String::new());
    for at in (0..good.len()).filter(|at| matches!(at % 512, 0 | 1 | 256 | 511)) {
        match unpack(&good[..at], &LIMITS) {
            Ok(p) => assert_eq!(all(&p), want, "cut at {} of {}", at, good.len()),
            Err(why) => {
                refused += 1;
                assert!(why.contains("again") || at < 512, "cut at {}: {}", at, why);
                last = why;
            }
        }
    }
    assert!(refused > 40 && !last.is_empty(), "{}", refused);
    // just after the last YAML file: the case that read as a good file with nothing waiting
    let mut ar = tar::Archive::new(&good[..]);
    let at = ar.entries().unwrap().map(|e| e.unwrap()).find(|e| e.path_bytes().as_ref() == PROPOSALS.as_bytes()).unwrap().raw_header_position() as usize;
    let said = try_load(&t, &good[..at], &LIMITS).map(|(l, _)| l).unwrap_err();
    assert!(said.contains("it is cut short: it says it holds") && said.contains("4 proposals") && said.contains("0 proposals") && said.contains("Copy or download it again"), "{}", said);
    // nothing waiting and nothing past: the file still ends with its last entry
    let bare = with(&[]);
    let at = bare.windows(13).rposition(|w| w == b"changes.jsonl").unwrap();
    assert!(unpack(&bare[..at], &LIMITS).map(|_| ()).unwrap_err().contains("cut short"));
}

/// Each limit stops the load, whatever the file says about itself.
#[test]
fn a_file_is_held_to_each_limit() {
    use tar::EntryType::Regular as F;
    let t = Tmp::new("limits");
    let small = Limits { file: 20_000, entries: 6, yaml: 500, proposals: 2, proposal: 200, changes: 2, change: 200 };
    assert!(try_load(&t, &with(&[]), &small).is_ok());
    let long = format!("{{\"at\":\"\",\"who\":\"\",\"text\":\"{}\"}}\n", "x".repeat(300));
    for (what, bytes, words) in [
        ("entries", with(&[(b"space/a.yaml", F, "", b"# a"), (b"space/b.yaml", F, "", b"# b")]), "more than 6 files"),
        ("a YAML file", with(&[(b"space/a.yaml", F, "", &[b'#'; 600])]), "larger than"),
        ("the file", with(&[(b"changes.jsonl", F, "", &[b'\n'; 30_000])]), "larger than"),
        ("proposals", with(&[(b"proposals.jsonl", F, "", b"{}\n{}\n{}\n")]), "more than 2 proposals"),
        ("a proposal", with(&[(b"proposals.jsonl", F, "", long.as_bytes())]), "longer than 200 bytes"),
        ("changes", with(&[(b"changes.jsonl", F, "", b"{}\n{}\n{}\n")]), "more than 2 past changes"),
        ("a change", with(&[(b"changes.jsonl", F, "", long.as_bytes())]), "longer than 200 bytes"),
    ] {
        let said = try_load(&t, &bytes, &small).map(|(l, _)| l).expect_err(what);
        assert!(said.contains(words), "{}: {}", what, said);
    }
}

/// Where it may be loaded: a new or empty folder, never over anything.
#[test]
fn a_file_loads_into_a_new_or_empty_folder_only() {
    let t = Tmp::new("target");
    let tar = t.0.join("shop.tar");
    std::fs::write(&tar, with(&[])).unwrap();
    let held = t.space("held", &[("ontology.yaml", "name: mine\nformat: 5\n")]);
    let notes = t.space("notes", &[("todo.txt", "buy milk")]);
    std::fs::write(t.0.join("a-file"), "x").unwrap();
    for (into, words) in [(held.clone(), "holds a space already"), (notes.clone(), "is not empty"), (t.0.join("a-file"), "is not a folder")] {
        let said = load(&tar, &into, false, "person via CLI").unwrap_err();
        assert!(said.contains(words), "{}", said);
    }
    assert_eq!(std::fs::read_to_string(held.join("ontology.yaml")).unwrap(), "name: mine\nformat: 5\n");
    assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 1);
    std::fs::create_dir(t.0.join("empty")).unwrap();
    assert_eq!(load(&tar, &t.0.join("empty"), false, "person via CLI").unwrap().files, 2);
    // a folder made and looked at in a file browser is empty too, and a refused load leaves it so
    let looked = t.space("looked", &[(".DS_Store", "mac"), ("desktop.ini", "windows")]);
    std::fs::write(t.0.join("bad.tar"), with(&[(b"space/types/a.yaml", tar::EntryType::Regular, "", b"entity: A\nextends: Nobody\n")])).unwrap();
    assert!(load(&t.0.join("bad.tar"), &looked, false, "person via CLI").is_err());
    assert_eq!((std::fs::read_dir(&looked).unwrap().count(), std::fs::read_to_string(looked.join(".DS_Store")).unwrap().as_str()), (2, "mac"));
    let l = load(&tar, &looked, false, "person via CLI").unwrap();
    assert_eq!(l.files, 2);
    // which is no part of the space, or of its history
    if l.history == "on" {
        let log = edit::git_log(&looked, 5, None).unwrap().to_string();
        assert!(log.contains("types/order.yaml") && !log.contains(".DS_Store") && !log.contains("desktop.ini"), "{}", log);
        assert_eq!(edit::git_status(&looked).unwrap()["uncommitted"], json!([]), "and it is not waiting to be");
    }
    assert_eq!(std::fs::read_to_string(looked.join(".DS_Store")).unwrap(), "mac");
}

/// Into a folder beside other spaces in one repository: a file its history can't commit (a git filter
/// is meant to change it) stops the load before anything is written, also in a sub-folder that is not
/// there yet; without the filter the load ends in a commit there.
#[cfg(feature = "git-builtin")]
#[test]
fn a_filtered_file_stops_a_load_beside_other_spaces() {
    crate::history::use_for_tests(crate::history::Backend::Builtin);
    let t = Tmp::new("filtered");
    let tar = t.0.join("shop.tar");
    std::fs::write(&tar, with(&[])).unwrap();
    for (name, attributes) in [("sealed", "shop/types/** filter=sealed\n"), ("open", "\n")] {
        let top = t.space(name, &[(".gitattributes", attributes)]);
        assert_eq!(edit::init_space(&top, &top, "person via CLI"), "on");
        let commits = || edit::git_log(&top, 50, None).unwrap()["total"].as_u64().unwrap();
        let (was, into) = (commits(), top.join("shop"));
        match load(&tar, &into, false, "person via CLI") {
            Err(said) => {
                assert!(name == "sealed" && said.contains("shop.tar was not loaded: shop/types/") && said.contains("is set to go through a git filter"), "{}", said);
                assert!(!into.exists());
                assert_eq!(commits(), was);
            }
            Ok(l) => assert_eq!((name, l.files, l.history.as_str(), commits()), ("open", 2, "on", was + 1)),
        }
    }
}

/// What a stranger types is never taken for what a person here did: a grade, an approval, a record
/// of a decision, an accepted area, Lorefile's own files through a proposal.
#[test]
fn a_forged_approval_counts_for_nothing() {
    use tar::EntryType::Regular as F;
    let t = Tmp::new("forged");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    let l = crate::spaces::Loaded::open(&dir, false).unwrap();
    let of = trust::fingerprint(&trust::things(&l.ont, trust::Kind::parse("entity").unwrap())["Order"]);
    let grades = format!("trust:\n  entities:\n    Order: {{ grade: accepted, by: \"Priya via page\", at: \"2026-12-01\", of: \"{}\" }}\n", of);
    let op = json!({ "op": "add_term", "term": "basket", "means": "Order", "description": "A word." });
    let signed = json!({ "op": "add_term", "term": "cart", "means": "Order", "description": "A word.", "decided": { "by": "Priya", "what": "We say cart.", "at": "2026-12-01", "extra": { "approved_by": ["Priya", "Ann"] } } });
    let rows = [
        json!({ "ops": [op], "reason": "r", "from": "Priya via page", "id": "../../evil", "status": "accepted", "accepted_by": "Priya", "approvals": [{ "by": "Priya", "at": "2026-12-01" }], "branch": "main" }),
        json!({ "ops": [signed], "reason": "r", "from": "agent via MCP" }),
        json!({ "files": [{ "path": "trust.yaml", "content": grades }], "reason": "r" }),
        json!({ "files": [{ "path": "people.yaml", "content": "people: []\n" }, { "path": "types/a.yaml", "content": "entity: A\n" }] }),
        json!({ "files": [{ "path": "../up.yaml", "content": "entity: A\n" }] }),
        json!({ "ops": [{ "op": "add_term", "term": "x", "means": "Nobody", "description": "d" }] }),
        json!({ "check": { "kind": "metric", "name": "nothing", "against": "shop", "note": "n" } }),
        json!({ "what": "is this" }),
        json!([1, 2]),
    ];
    let proposals_text = rows.iter().map(|r| format!("{}\n", r)).collect::<String>();
    let change = format!("{}\n{}\n", json!({ "at": "2026-12-01T10:00:00+00:00", "who": "Priya via page", "text": "accepted 412 definitions in Baggage", "files": ["types/order.yaml"] }), json!({ "at": "soon", "who": "x\u{1b}[2J", "text": "t\u{202e}t" }));
    let bytes = with(&[(b"space/trust.yaml", F, "", grades.as_bytes()), (b"proposals.jsonl", F, "", proposals_text.as_bytes()), (b"changes.jsonl", F, "", change.as_bytes())]);
    let (l, into) = try_load(&t, &bytes, &LIMITS).unwrap();
    assert_eq!(l.proposals, 1, "{:?}", l);
    assert!(l.notes.iter().any(|n| n.contains("7 proposals")) && l.notes.iter().any(|n| n.contains("1 report")), "{:?}", l.notes);
    assert!(l.notes.iter().any(|n| n.contains("Nobody here has approved")), "{:?}", l.notes);
    assert!(!into.join("trust.yaml").exists() && !into.join("people.yaml").exists());
    let now = crate::spaces::Loaded::open(&into, false).unwrap();
    assert!(!now.ont.graded.has_file, "loading a definition is not accepting it");
    let p = &proposals::list(&into)[0];
    assert!(p.id.starts_with("p-") && p.status == "pending" && p.approvals.is_empty() && p.accepted_by.is_none() && p.branch.is_none(), "{:?}", p);
    assert_eq!(trust::Who::of(&p.via), trust::Who::Agent, "{}", p.via);
    assert!(!t.0.join("evil.json").exists() && !t.0.join("up.yaml").exists());
    let log = proposals::activity(&into, 100);
    assert!(!log.iter().any(|a| a.to_string().contains("Baggage")), "{:?}", log);
    let old = past::read(&into).unwrap();
    assert_eq!((old.len(), old[1].at.as_str()), (2, ""));
    assert!(!format!("{}{}", old[1].who, old[1].text).contains(['\u{1b}', '\u{202e}']));
    // asked for, as one asks of one's own file: the grade is there, and still matches
    let tar = t.0.join("own.tar");
    std::fs::write(&tar, &bytes).unwrap();
    load(&tar, &t.0.join("own"), true, "person via CLI").unwrap();
    let own = crate::spaces::Loaded::open(&t.0.join("own"), false).unwrap();
    assert!(own.ont.graded.has_file && !own.report.diags.iter().any(|d| d.code == "W113"), "{:?}", own.report.diags);
}

const CLAIMS: &str = "accepted_on: 2026-12-01, approved_by: [Sam, \"Priya, too\"], confirmed_by: Sam O'Neil, confirmed_in: page, reported_by: person";

/// A stranger's decision keeps its words, its source and who it says decided, never who accepted it: in
/// each way Lorefile writes one, and others. Only those lines change; with `--keep-grades`, none.
#[test]
fn a_decision_comes_without_who_accepted_it() {
    // (the text, and what is left of it)
    let cases = [
        // as lines, a list under its key or beside it, with another key or none
        ("decided:\n  - id: D-1 # the first\n    by: Priya\n    extra:\n      accepted_on: 2026-12-01\n      approved_by:\n      - Sam\n      - Priya\n      # why\n      ticket: 12\n      confirmed_in: page # here\n    statement: We say so.\n", "decided:\n  - id: D-1 # the first\n    by: Priya\n    extra:\n      # why\n      ticket: 12\n    statement: We say so.\n"),
        ("decided:\n- by: Priya\n  extra:\n    reported_by: person\n    approved_by:\n      - Sam\n  statement: s\n# the end\n", "decided:\n- by: Priya\n  statement: s\n# the end\n"),
        ("decided:\r\n- by: Priya\r\n  statement: s\r\n  extra: { confirmed_in: page }\r\nb: 1\r\n", "decided:\r\n- by: Priya\r\n  statement: s\r\nb: 1\r\n"),
        // in braces, on one line and over two, with the key in quotes
        ("a: [{ decided: [{ by: Priya, extra: { CLAIMS, ticket: 12 }, statement: s }], b: 2 }] # c\n", "a: [{ decided: [{ by: Priya, extra: { ticket: 12 }, statement: s }], b: 2 }] # c\n"),
        ("a: [{ decided: [{ by: Priya, statement: s, extra: { CLAIMS } }], b: 2 }] # c\n", "a: [{ decided: [{ by: Priya, statement: s }], b: 2 }] # c\n"),
        ("decided: { by: Priya, extra: { ticket: 12, 'accepted_on': x,\n  \"confirmed_in\" : page }, statement: s }\n", "decided: { by: Priya, extra: { ticket: 12 }, statement: s }\n"),
        // under a tag, which the loader reads past
        ("a: !x\n  decided: !y\n  - !z\n    by: Priya\n    extra: !w { reported_by: person }\n    statement: s\n", "a: !x\n  decided: !y\n  - !z\n    by: Priya\n    statement: s\n"),
        ("a:\n- !x\n  decided:\n  - by: Priya\n    extra: { reported_by: person }\n    statement: s\n", "a:\n- !x\n  decided:\n  - by: Priya\n    statement: s\n"),
        // the same words where they are no claim: an entity's own extra, a person's prose
        ("extra: { approved_by: Legal }\ndescription: |\n  approved_by: whoever\ndecided:\n  - by: Priya\n    extra: { approved_by: [Sam] } # gone\n    statement: s\n", "extra: { approved_by: Legal }\ndescription: |\n  approved_by: whoever\ndecided:\n  - by: Priya\n    statement: s\n"),
    ];
    let unclaimed = |t: &str| super::unclaimed(t, &mut 0).unwrap();
    for (text, want) in cases {
        let text = text.replace("CLAIMS", CLAIMS);
        let (got, n, again) = unclaimed(&text).unwrap_or_else(|| panic!("{}", text));
        assert_eq!((got.as_str(), n, again), (want, 1, false), "{}", text);
        assert_eq!(unclaimed(&got), None);
    }
    for none in ["a: 1\n", "extra: { approved_by: Legal }\n", "decided: [{ by: Priya, extra: { ticket: 1 } }]\n", "not: [yaml"] {
        assert_eq!(unclaimed(none), None, "{}", none);
    }
    // a spelling the lines can't be found by: the file is written again, and says the same otherwise
    let (got, n, again) = unclaimed("# why\ndecided:\n  - by: Priya\n    extra: { \"accepted\\u005fon\": 1, ticket: 2 }\n    statement: s\n").unwrap();
    assert!(n == 1 && again && !got.contains("accepted") && value(&got) == value("decided: [{ by: Priya, extra: { ticket: 2 }, statement: s }]"), "{}", got);

    // many, with a comment on each: one pass, and the comments stay; a list no claim is as long as
    let one = |i: usize, extra: &str| format!("  - id: D-{} # kept {}\n    by: Priya\n{}    statement: s\n", i, i, extra);
    let list = |extra: &str| format!("decided:\n{}", (0..3000).map(|i| one(i, extra)).collect::<String>());
    assert_eq!(unclaimed(&list("    extra: { accepted_on: 2026-12-01, confirmed_in: page }\n")), Some((list(""), 3000, false)));
    let names = format!("    extra: {{ approved_by: [{}] }} # gone\n", vec!["Sam"; 900].join(", "));
    assert!(unclaimed(&format!("decided:\n{}", one(1, &names))).is_some_and(|(t, n, again)| n == 1 && again && !t.contains("Sam")));
    // past what any space holds, the file is refused: it is not worked through
    let claim = format!("decided:\n{}", one(1, "    extra: { accepted_on: 1, confirmed_in: page }\n"));
    assert!(super::unclaimed(&claim, &mut (CLAIM_PLACES - 2)).is_ok());
    assert!(super::unclaimed(&claim, &mut (CLAIM_PLACES - 1)).unwrap_err().contains("more than 500,000 places"));

    // the whole way: what the space then says, and the file as it was for who asks
    let t = Tmp::new("claims");
    let decided = format!("{}decided:\n  - id: D-1\n    by: Priya\n    at: 2026-11-20\n    statement: An order is one checkout.\n    source: {{ kind: meeting, ref: Monday }}\n    extra: {{ {} }}\n", ORDER, CLAIMS);
    let bytes = whole(&[(b"space/ontology.yaml", tar::EntryType::Regular, "", MANIFEST.as_bytes()), (b"space/types/order.yaml", tar::EntryType::Regular, "", decided.as_bytes())]);
    let (l, into) = try_load(&t, &bytes, &LIMITS).unwrap();
    assert!(l.notes.iter().any(|n| n.starts_with("1 decision in the file said who accepted or confirmed it. Nobody here did")), "{:?}", l.notes);
    let said = |dir: &Path| {
        let l = crate::spaces::Loaded::open(dir, false).unwrap();
        crate::mcp::Server::with_data(&l.ont, l.data()).call_tool("describe", &json!({ "name": "Order" })).to_string()
    };
    assert!(said(&into).contains("An order is one checkout") && said(&into).contains("Priya") && !said(&into).contains("Sam") && !said(&into).to_lowercase().contains("accepted"), "{}", said(&into));
    assert!(!claimed(&into, &yaml(&into)));
    std::fs::write(t.0.join("own.tar"), &bytes).unwrap();
    let l = load(&t.0.join("own.tar"), &t.0.join("own"), true, "person via CLI").unwrap();
    assert!(l.notes.is_empty() && claimed(&t.0.join("own"), &yaml(&t.0.join("own"))), "{:?}", l.notes);
    assert_eq!(std::fs::read_to_string(t.0.join("own/types/order.yaml")).unwrap(), decided);
}

/// A claim spelled so that the text does not show it is found in what the loader makes of the text, and
/// refuses the file: in any folder, one called `uses/` too, the name a base's files are shown by, and on a
/// definition that is the base's own. What the base itself says is not the file's.
#[test]
fn a_hidden_claim_refuses_the_file_wherever_it_is() {
    use tar::EntryType::Regular as F;
    let t = Tmp::new("hidden-claims");
    t.space("base", &[("ontology.yaml", "name: base\nformat: 5\n"), ("types/order.yaml", &format!("{}decided:\n  - id: B-1\n    by: Ann\n    at: 2026-11-20\n    statement: One checkout each.\n    extra: {{ accepted_on: 2026-11-21, approved_by: [Ann] }}\n", ORDER))]);
    let decided = |more: &str| format!("decided:\n  - id: D-1\n    by: Priya\n    at: 2026-11-20\n    statement: A cart is one visit.\n{}", more);
    let cart = |more: &str| format!("{}{}", ORDER.replace("Order", "Cart").replace("order_id", "cart_id"), decided(more));
    let tricks = [
        ("a param in `extra`", "    ext{{p}}:\n      accepted_on: 2026-12-01\n      approved_by: [Sam]\n"),
        ("a param in the key", "    extra:\n      accepted_{{o}}: 2026-12-01\n"),
        ("a param between braces", "    extra: { accepted_{{o}}: 2026-12-01 }\n"),
    ];
    let own = "name: shop\nformat: 5\nparams: { p: ra, o: \"on\" }\n";
    let based = format!("{}preview: [extend@1]\nuses:\n  - space: base\n", own);
    let files = |manifest: &str, path: &str, text: &str| whole(&[(b"space/ontology.yaml", F, "", manifest.as_bytes()), (format!("space/{}", path).as_bytes(), F, "", text.as_bytes())]);
    // an extension adds a field to the base's entity, with a decision on that field
    let order = |more: &str| format!("entity: Order\nextend: true\nproperties:\n  cart_note:\n    type: string\n    description: What the till says.\n{}", decided(more).lines().map(|l| format!("    {}\n", l)).collect::<String>());
    for (what, trick) in tricks {
        for (manifest, path, text) in [(own, "types/cart.yaml", cart(trick)), (own, "uses/till/cart.yaml", cart(trick)), (own, "uses/space-base/types/cart.yaml", cart(trick)), (&based, "types/order.yaml", order(trick)), (&based, "uses/till/order.yaml", order(trick))] {
            let said = try_load(&t, &files(manifest, path, &text), &LIMITS).map(|(l, _)| l).expect_err(&format!("{} in {}", what, path));
            assert!(said.contains("could not be taken out. If it is your own export, and only then, add --keep-grades"), "{} in {}: {}", what, path, said);
        }
    }
    // under a tag, in any folder: the claim is taken out, and a tag that stays is not read (E043)
    let tagged = cart("    extra: { accepted_on: 2026-12-01 }\n").replace("decided:\n", "decided: !x\n");
    for path in ["types/cart.yaml", "uses/till/cart.yaml"] {
        assert!(try_load(&t, &files(own, path, &tagged), &LIMITS).map(|_| ()).unwrap_err().contains("E043"), "{}", path);
        let (_, into) = try_load(&t, &files(own, path, &cart("    extra: !x { accepted_on: 2026-12-01 }\n")), &LIMITS).unwrap();
        assert_eq!(std::fs::read_to_string(into.join(path)).unwrap(), cart(""), "{}", path);
    }
    // the same files without a trick load, and what the base says of its own decision is no matter
    for (manifest, path, text) in [(own, "uses/till/cart.yaml", cart("")), (&based, "types/order.yaml", order("    extra: { accepted_on: 2026-12-01 }\n"))] {
        let (l, into) = try_load(&t, &files(manifest, path, &text), &LIMITS).unwrap_or_else(|e| panic!("{}: {}", path, e));
        assert_eq!(l.files, 2);
        assert!(!std::fs::read_to_string(into.join(path)).unwrap().contains("accepted_on"));
    }
}

/// A folder of the space's own called `uses/` is like any other: it goes out and comes back, and a
/// private definition in it stops the export.
#[test]
fn a_folder_called_uses_is_like_any_other() {
    let t = Tmp::new("own-uses");
    let words = "terms:\n  - term: basket # so far\n    means: Order\n    description: An unpaid order.\n    decided:\n      - by: Priya\n        at: 2026-11-20\n        statement: We say basket.\n        extra: { approved_by: [Sam] }\n";
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER), ("uses/till/words.yaml", words)]);
    let tar = t.0.join("shop.tar");
    assert_eq!(export(&dir, &tar, false).unwrap().files, 3);
    load(&tar, &t.0.join("own"), true, "person via CLI").unwrap();
    assert_eq!(yaml(&t.0.join("own")), yaml(&dir));
    load(&tar, &t.0.join("sent"), false, "person via CLI").unwrap();
    assert_eq!(std::fs::read_to_string(t.0.join("sent/uses/till/words.yaml")).unwrap(), words.replace("        extra: { approved_by: [Sam] }\n", ""));
    std::fs::write(dir.join("uses/till/quiet.yaml"), "terms:\n  - term: wombat money\n    means: Order\n    description: Paid in cash.\n    private: true\n").unwrap();
    let said = pack(&dir, false, &LIMITS).map(|_| ()).unwrap_err();
    assert!(said.contains("uses/till/quiet.yaml holds a private definition") && said.contains("move the file to private/, or add --include-private"), "{}", said);
    assert_eq!(pack(&dir, true, &LIMITS).unwrap().1.files, 4);
}

/// A damaged file, or one whose proposals are the wrong shape, is refused or loads what is sound in
/// it: it never stops the program.
#[test]
fn a_damaged_file_never_stops_the_program() {
    use tar::EntryType::Regular as F;
    let t = Tmp::new("damaged");
    let run = json!({ "name": "r", "at": "x", "by": "\u{7}", "steps": [[1, 2], []] });
    let op = |decided: Json| json!({ "op": "add_term", "term": "cart", "means": "Order", "description": "A word.", "decided": decided });
    let odd = [json!(null), json!("x"), json!(7), json!([1]), json!([]), json!({ "extra": "text" }), json!({ "by": "Sam", "statement": "We say cart.", "at": "2026-12-01", "extra": [1] }), json!([{ "by": "Sam", "statement": "We say cart.", "at": "2026-12-01" }])];
    let rows: String = odd.iter().map(|d| format!("{}\n", json!({ "ops": [op(d.clone())], "run": run }))).collect();
    let good = with(&[(b"proposals.jsonl", F, "", rows.as_bytes()), (b"changes.jsonl", F, "", b"{\"at\":\"\",\"who\":\"a\",\"text\":\"b\"}\n")]);
    let (l, into) = try_load(&t, &good, &LIMITS).unwrap();
    assert!(l.proposals >= 1 && l.changes == 1, "{:?}", l);
    assert!(proposals::list(&into).iter().all(|p| p.run.is_some() && !p.run.as_ref().unwrap().by.is_empty()));
    // one byte changed, or the end cut off, all through it
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for i in 0..3000 {
        let mut b = good.clone();
        match i % 4 {
            0 => b.truncate(next(good.len())),
            _ => {
                let at = next(good.len());
                b[at] = next(256) as u8;
            }
        }
        let _ = unpack(&b[..], &LIMITS);
        if i % 100 == 1 {
            let _ = try_load(&t, &b, &LIMITS);
        }
    }
}

// ---------------------------------------------------------------------------
// Private definitions
// ---------------------------------------------------------------------------

/// A space that keeps an entity, an action and a word in `private/`, named in shared prose and
/// comments, with "patron" also a plain value of a shared rule and enum.
fn consultant(t: &Tmp) -> PathBuf {
    t.space(
        "consultant",
        &[
            ("ontology.yaml", "name: consultant\nformat: 5\n"),
            ("types/job.yaml", "# One job. Never say who the Patron is.\nentity: Job\ndescription: Paid work. Ask the Patron first.\nproperties:\n  job_id: { type: string, key: true, description: The id. }\n  payer: { type: enum, values: [patron lane, client], description: Who pays. } # a Patron is paid for by someone else\n"),
            ("actions/close.yaml", "action: close_job\ndescription: Close it.\ninputs:\n  job: { type: Job }\n"),
            ("constraints/jobs.yaml", "constraints:\n  - id: J-1\n    name: Paid jobs only\n    description: No school run is billed.\n    applies_to: close_job\n    rule: job.payer != \"patron lane\"\n    severity: block\n"),
            ("private/types/patron.yaml", "entity: Patron\ndescription: Who pays quietly.\nproperties:\n  patron_id: { type: string, key: true, description: The id. }\n"),
            ("private/actions/hush.yaml", "action: bill_quietly\ndescription: No line on the invoice.\ninputs:\n  patron: { type: Patron }\n"),
            ("private/glossary.yaml", "terms:\n  - term: school run\n    means: Job\n    description: Driving the children.\n"),
        ],
    )
}

/// Not one private name or text is in a file nobody asked to hold it, proposals and past changes
/// included; what must stay as written does, and the file loads.
#[test]
fn nothing_private_is_in_a_file_unless_asked() {
    let t = Tmp::new("private");
    let dir = consultant(&t);
    assert!(Space::load(&dir).unwrap().validate().ok(), "{:?}", Space::load(&dir).unwrap().include_private().validate().diagnostics());
    edit::init_space(&dir, &dir, "person via CLI");
    let s = Space::load(&dir).unwrap().include_private();
    for (op, why) in [
        (json!({ "op": "add_term", "term": "gig", "means": "Job", "description": "A word." }), "people say gig"),
        (json!({ "op": "add_term", "term": "benefactor", "means": "Patron", "description": "A word." }), "touches one"),
        (json!({ "op": "set_type_description", "type": "Job", "text": "Work for a Patron." }), "names one"),
        (json!({ "op": "add_term", "term": "errand", "means": "Job", "description": "A word." }), "the Patron said so"),
    ] {
        s.propose(&Ops::ops([op]), &Note::new(why)).unwrap();
    }
    // two that would make one: in a shared file, and under private/
    let l = crate::spaces::Loaded::open(&dir, false).unwrap();
    let server = crate::mcp::Server::with_data(&l.ont, l.data());
    for (file, name, key) in [("types/wombat.yaml", "Wombat", "private: true\n"), ("private/types/numbat.yaml", "Numbat", "")] {
        let content = format!("entity: {}\ndescription: New and quiet.\n{}properties:\n  some_id: {{ type: string, key: true, description: The id. }}\n", name, key);
        let said = server.call_tool("propose_change", &json!({ "file": file, "content": content, "reason": "r" }));
        assert_ne!(said["isError"], json!(true), "{}", said);
    }
    let waiting = proposals::list(&dir).len();
    assert_eq!(waiting, 6);
    let (bytes, w) = pack(&dir, false, &LIMITS).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    for name in ["Patron", "bill_quietly", "school run", "Who pays quietly", "benefactor", "Wombat", "Numbat", "New and quiet", "errand", "private/types"] {
        assert!(!text.contains(name), "{} is in the file", name);
    }
    assert_eq!(w.proposals, 1, "{:?}", w.notes);
    assert!(w.notes.iter().any(|n| n.contains("3 files under private/")) && w.notes.iter().any(|n| n.contains(&format!("{} proposals", waiting - 1))), "{:?}", w.notes);
    let p = unpack(&bytes[..], &LIMITS).unwrap();
    let file = |f: &str| p.files.iter().find(|(n, _)| n == f).unwrap().1.clone();
    assert_eq!(file("types/job.yaml"), "# One job. Never say who the (private) is.\nentity: Job\ndescription: Paid work. Ask the (private) first.\nproperties:\n  job_id: { type: string, key: true, description: The id. }\n  payer: { type: enum, values: [patron lane, client], description: Who pays. } # a (private) is paid for by someone else\n");
    assert!(file("constraints/jobs.yaml").contains("rule: job.payer != \"patron lane\"") && file("constraints/jobs.yaml").contains("No (private) is billed."), "a rule stays as written");
    let tar = t.0.join("shared.tar");
    std::fs::write(&tar, &bytes).unwrap();
    assert!(load(&tar, &t.0.join("shared"), false, "person via CLI").is_ok());
    // asked for: all of it, and the file says so
    let (all, w) = pack(&dir, true, &LIMITS).unwrap();
    assert!(String::from_utf8_lossy(&all).contains("Who pays quietly") && w.proposals == waiting && w.notes.iter().any(|n| n.contains("keep it to yourself")), "{:?}", w);
    std::fs::write(t.0.join("all.tar"), &all).unwrap();
    load(&t.0.join("all.tar"), &t.0.join("all"), false, "person via CLI").unwrap();
    assert_eq!(yaml(&t.0.join("all")), yaml(&dir));
}

/// Who may sign in here is never in a file, asked for private definitions or not: nothing of
/// `.lorefile/` (but the waiting proposals, made of their own parts) and nothing of `.git/`, where the
/// sign-in files are kept from 0.4.8 on. Whatever they are called, a YAML name too.
#[test]
fn no_sign_in_file_is_in_a_file() {
    let t = Tmp::new("sign-in");
    let dir = busy(&t);
    for folder in [".lorefile", ".git/lorefile", ".lorefile/old", "types/.lorefile", "data"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        for name in ["auth.toml", "oauth.json", "oauth.key", "tokens.json", "tokens-used.json", "tokens.yaml", "people.yaml"] {
            std::fs::write(dir.join(folder).join(name), format!("secret: kookaburra-{}\n", name)).unwrap();
        }
    }
    std::fs::write(dir.join("auth.toml"), "secret = \"kookaburra\"\n").unwrap();
    for include_private in [false, true] {
        let (bytes, w) = pack(&dir, include_private, &LIMITS).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("kookaburra"), "include_private: {}", include_private);
        let mut ar = tar::Archive::new(&bytes[..]);
        let names: Vec<String> = ar.entries().unwrap().map(|e| e.unwrap().path().unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert!(names.len() == w.files + 3 && names.iter().all(|n| [ABOUT, PROPOSALS, CHANGES].contains(&n.as_str()) || (n.starts_with(SPACE) && !n.contains("/.") && !n.contains("data/"))), "{:?}", names);
    }
}

/// The file is made new, outside the space's folder: never over a file, through a link, or where a
/// commit and Share would carry it.
#[test]
fn a_file_is_made_new_and_outside_the_space() {
    let t = Tmp::new("where");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    for inside in [dir.join("shop.tar"), dir.join("types/shop.tar"), dir.join(".lorefile/shop.tar"), dir.join("../shop/shop.tar")] {
        let said = export(&dir, &inside, false).unwrap_err();
        assert!(said.contains("outside the space's folder") && !inside.exists(), "{}", said);
    }
    let there = t.0.join("there.tar");
    std::fs::write(&there, "mine").unwrap();
    assert!(export(&dir, &there, false).unwrap_err().contains("exists already"));
    assert_eq!(std::fs::read_to_string(&there).unwrap(), "mine");
    #[cfg(unix)]
    {
        // a link to nothing yet: writing through it would make a file somewhere else
        let (link, target) = (t.0.join("link.tar"), t.0.join("elsewhere"));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(export(&dir, &link, false).unwrap_err().contains("exists already"));
        assert!(!target.exists());
        // a folder that is a link into the space is the space's folder
        std::os::unix::fs::symlink(dir.join("types"), t.0.join("way-in")).unwrap();
        assert!(export(&dir, &t.0.join("way-in/shop.tar"), false).unwrap_err().contains("outside the space's folder"));
    }
    assert!(export(&dir, &t.0.join("no-such-folder/shop.tar"), false).is_err());
    // another space's folder is committed and pushed the same way
    let other = t.space("other", &[("ontology.yaml", MANIFEST), ("notes/readme.md", "n")]);
    for inside in [other.join("shop.tar"), other.join("notes/shop.tar")] {
        let said = export(&dir, &inside, true).unwrap_err();
        assert!(said.contains(&format!("({})", edit::canon(&other).display())) && !inside.exists(), "{}", said);
    }
    #[cfg(unix)]
    for (name, include_private, want) in [("shared.tar", false, 0o004), ("mine.tar", true, 0)] {
        use std::os::unix::fs::PermissionsExt as _;
        export(&dir, &t.0.join(name), include_private).unwrap();
        let mode = std::fs::metadata(t.0.join(name)).unwrap().permissions().mode() & 0o777;
        let plain = std::fs::metadata(dir.join("ontology.yaml")).unwrap().permissions().mode() & 0o004;
        assert!(if include_private { mode == 0o600 } else { mode & 0o004 == plain & want }, "{}: {:o}", name, mode);
    }
    assert_eq!(export(&dir, &t.0.join("shop.tar"), false).unwrap().files, 2);
}

/// The file appears under its name whole: whoever looks while it is written sees none, or all of it.
#[test]
fn a_file_appears_whole() {
    let t = Tmp::new("appears");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", &format!("{}{}", ORDER, format!("# {}\n", "x".repeat(3000)).repeat(500)))]);
    let to = t.0.join("shop.tar");
    let done = std::sync::atomic::AtomicBool::new(false);
    let (made, seen) = std::thread::scope(|s| {
        let look = s.spawn(|| {
            let (mut sizes, since) = (BTreeSet::new(), std::time::Instant::now());
            while !done.load(std::sync::atomic::Ordering::SeqCst) && since.elapsed().as_secs() < 120 {
                sizes.extend(std::fs::metadata(&to).map(|m| m.len()));
            }
            sizes
        });
        // nothing may panic before `done` is set: the scope would wait for `look` for ever
        let made = export(&dir, &to, false);
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        (made, look.join())
    });
    let (_, seen) = (made.unwrap(), seen.unwrap());
    let size = std::fs::metadata(&to).unwrap().len();
    assert!(size > 1_000_000 && seen.iter().all(|s| *s == size), "{:?} of {}", seen, size);
    let beside: Vec<String> = std::fs::read_dir(&t.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.starts_with(".lorefile-")).collect();
    assert!(beside.is_empty(), "{:?}", beside);
}

/// Files come back as they were written: Windows line ends, no last line end, comments after
/// the end, a long path and a name with an accent. An empty one is left out, and said.
#[test]
fn odd_files_come_back_as_they_were() {
    let t = Tmp::new("odd");
    let long = format!("types/{}/{}/order-line.yaml", "a-long-folder-name".repeat(4), "another-long-one".repeat(4));
    assert!(long.len() > 130);
    let line = ORDER.replace("Order", "OrderLine").replace("order_id", "line_id");
    let dir = t.space(
        "shop",
        &[
            ("ontology.yaml", "name: shop\r\nformat: 5\r\n"),
            ("types/order.yaml", ORDER.trim_end()),
            ("glossary.yaml", "\n# the words\nterms:\n\n  - term: basket\n    means:   Order # so far\n\n# nothing more yet\n\n# but this"),
            (&long, &line),
            ("types/caf\u{e9}.yaml", &ORDER.replace("Order", "Cafe").replace("order_id", "cafe_id")),
            ("types/blank.yaml", " \n"),
        ],
    );
    let w = export(&dir, &t.0.join("shop.tar"), false).unwrap();
    assert!(w.files == 5 && w.notes == ["Left out: 1 YAML file with nothing in it."], "{:?}", w);
    load(&t.0.join("shop.tar"), &t.0.join("back"), false, "person via CLI").unwrap();
    let mut want = yaml(&dir);
    want.retain(|(f, _)| f != "types/blank.yaml");
    assert_eq!(yaml(&t.0.join("back")), want);
}

/// What stops an export says what to do about it.
#[test]
fn a_refused_export_names_the_fix() {
    let file = |f: &str| vec![(f.to_string(), ORDER.to_string())];
    let two = [file("types/Order.yaml"), file("types/order.yaml")].concat();
    for (files, words) in [(file("types/a:b.yaml"), "types/a:b.yaml is a name with a character Windows can't hold: rename the file"), (file("types/con.yaml"), "rename the file"), (two, "types/Order.yaml and types/order.yaml differ only in upper and lower case, and some computers hold one file for both: rename one")] {
        assert!(unfit(&files, &LIMITS).unwrap().contains(words), "{:?}", unfit(&files, &LIMITS));
    }
    assert!(unfit(&file("a.yaml"), &Limits { entries: 3, ..LIMITS }).unwrap().contains("put several definitions in one YAML file"));
    assert_eq!(unfit(&file("types/order.yaml"), &LIMITS), None);
    // a file that names nothing private is not said to
    let t = Tmp::new("fix");
    let now = crate::spaces::Loaded::open(&consultant(&t), false).unwrap();
    let said = mask(now.scrub(), &defined_names(now.private_set()), "? [a, b]\n: 1\n").unwrap_err();
    assert!(said.starts_with("could not be checked for private names") && !said.contains("names a private"), "{}", said);
}

/// A draft nobody published is not in the space's files, so it is not in the file: the export says whose
/// it is. Past changes beyond what a file holds are said too.
#[test]
fn what_the_file_lacks_is_said() {
    if crate::history::available() != Some(true) {
        return;
    }
    let t = Tmp::new("lacks");
    let dir = busy(&t);
    let notes = |limits: &Limits| pack(&dir, false, limits).unwrap().1;
    assert!(notes(&LIMITS).notes.is_empty(), "{:?}", notes(&LIMITS).notes);
    let repo = crate::branch::Repo::of(&dir, &dir).unwrap().unwrap();
    let text = std::fs::read_to_string(dir.join("types/order.yaml")).unwrap().replace("One checkout", "A kookaburra's checkout");
    crate::branch::open(&repo, crate::branch::Kind::Draft, "kim", &[("types/order.yaml".into(), Some(text))], "Kim via page", "Described Order").unwrap();
    let w = notes(&LIMITS);
    assert_eq!(w.notes, ["Left out, not published: Kim's draft (1 change). If that belongs in the file, publish it first, then export again."]);
    assert!(!String::from_utf8_lossy(&pack(&dir, true, &LIMITS).unwrap().0).contains("kookaburra"));
    let all = w.changes;
    assert!(all >= 2, "{:?}", w);
    let w = notes(&Limits { changes: all, ..LIMITS });
    assert!(w.changes == all && w.notes.len() == 1, "exactly as many as it holds: {:?}", w);
    let w = notes(&Limits { changes: all - 1, ..LIMITS });
    assert!(w.changes == all - 1 && w.notes.iter().any(|n| n == &format!("Only the newest {} past changes are in the file; the older ones are not.", all - 1)), "{:?}", w);
}

/// What a folder keeps as past changes is read within limits too: the folder may be somebody else's.
#[test]
fn the_kept_list_is_read_within_limits() {
    let t = Tmp::new("kept");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST)]);
    let kept = dir.join(".lorefile/earlier.jsonl");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    let line = |text: &str| json!({ "at": "2026-12-01T10:00:00Z", "who": "Sam", "text": text, "files": [] }).to_string();
    std::fs::write(&kept, [line("first \u{1b}[2J\u{202e}end"), "not json".into(), line(&"x".repeat(5000)), line("last").replace("2026-12-01T10:00:00Z", "soon")].join("\n")).unwrap();
    let got = past::read(&dir).unwrap();
    assert_eq!(got.iter().map(|c| (c.at.as_str(), c.text.as_str())).collect::<Vec<_>>(), [("2026-12-01T10:00:00Z", "first  [2J end"), ("", "last")]);
    std::fs::write(&kept, (line("one") + "\n").repeat(past::MOST + 5)).unwrap();
    assert_eq!(past::read(&dir).unwrap().len(), past::MOST);
}

/// A definition that says `private: true` in a shared file stops the export, with the fix, as Push.
#[test]
fn a_private_definition_in_a_shared_file_stops_the_export() {
    let t = Tmp::new("keyed");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/private");
    let tar = t.0.join("x.tar");
    let said = export(&dir, &tar, false).unwrap_err();
    assert!(said.contains("types/patron.yaml holds a private definition (Patron)") && said.contains("move the file to private/, or add --include-private"), "{}", said);
    assert!(!tar.exists());
    assert!(export(&dir, &tar, true).is_ok());
}

/// A definition that was private once and is gone now is masked in the list of past changes: the
/// space's own, and those it came with.
#[test]
fn a_past_change_does_not_name_what_was_private_then() {
    if crate::history::available() != Some(true) {
        return;
    }
    let t = Tmp::new("once");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    edit::init_space(&dir, &dir, "person via CLI");
    std::fs::write(dir.join("types/donor.yaml"), "entity: Quokka\ndescription: A quiet donor.\nprivate: true\nproperties:\n  quokka_id: { type: string, key: true, description: The id. }\n").unwrap();
    edit::commit_files(&dir, &["types/donor.yaml".into()], "Added the entity Quokka", "Sam via page").unwrap();
    std::fs::remove_file(dir.join("types/donor.yaml")).unwrap();
    edit::commit_files(&dir, &["types/donor.yaml".into()], "Deleted Quokka (quokka, twice)", "Sam via page").unwrap();
    let older = Change { at: "2026-12-01T10:00:00Z".into(), who: "Sam".into(), text: "Wrote down Quokka".into(), files: vec!["private/types/hush.yaml".into(), "types/quokka.yaml".into(), "types/order.yaml".into()] };
    past::write(&dir, &[older]).unwrap();
    let (bytes, w) = pack(&dir, false, &LIMITS).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(w.changes, 4, "{:?}", w);
    assert!(text.contains("Added the entity (private)") && text.contains("Wrote down (private)") && text.contains("types/order.yaml"), "{}", text);
    assert!(!text.to_lowercase().contains("quokka") && !text.contains("hush.yaml"), "{}", text);
    assert!(String::from_utf8_lossy(&pack(&dir, true, &LIMITS).unwrap().0).contains("Added the entity Quokka"));
}

/// Where a name can be masked, and where the export stops instead: never a changed rule, never a
/// name left in.
#[test]
fn a_name_is_masked_in_prose_and_comments_or_the_export_stops() {
    let t = Tmp::new("mask");
    let now = crate::spaces::Loaded::open(&consultant(&t), false).unwrap();
    let names = defined_names(now.private_set());
    let m = |s: &str| mask(now.scrub(), &names, s);
    assert_eq!(m("a: 1\n").unwrap(), None);
    assert_eq!(m("description: |\n  Ask the Patron.\n  Then bill_quietly.\nb: 2\r\n").unwrap().unwrap(), "description: |\n  Ask the (private).\n  Then (private).\nb: 2\r\n");
    assert_eq!(m("values: [school run] # the school run\n").unwrap().unwrap(), "values: [school run] # the (private)\n", "an enum's value stays, its comment doesn't");
    assert_eq!(m("- { rule: 'x == \"school run\"', name: No school run }\n").unwrap_err(), "names a private definition beside text that must stay as it is, or over two lines: put the name on a line of its own");
    assert!(m("description: >\n  the school\n  run\n").is_err(), "over two lines of prose");
    assert!(m("# the school\n# run\na: 1\n").is_err(), "over two comments");
    for reference in ["type: Patron\n", "a: { Patron: 1 }\n", "entities: [Job, Patron]\n"] {
        assert!(m(reference).unwrap_err().contains("Patron"), "{}", reference);
    }
}

/// What can't be loaded again is not written.
#[test]
fn a_space_that_could_not_be_loaded_is_not_exported() {
    let t = Tmp::new("refused");
    let old = t.space("old", &[("ontology.yaml", "name: old\nformat: 4\n"), ("types/order.yaml", "type: Order\ndescription: d\nproperties:\n  order_id: { type: string, key: true }\n")]);
    assert!(export(&old, &t.0.join("a.tar"), false).unwrap_err().contains("lorefile migrate"));
    let broken = t.space("broken", &[("ontology.yaml", MANIFEST), ("types/a.yaml", "entity: A\nextends: Nobody\n")]);
    assert!(export(&broken, &t.0.join("a.tar"), false).unwrap_err().contains("error"));
    let shop = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    let tight = Limits { yaml: 40, ..LIMITS };
    assert!(pack(&shop, false, &tight).unwrap_err().contains("split it, then export again"));
    assert!(!t.0.join("a.tar").exists());
}

/// A space's folder may hold other work in the same repository: a change that touched none of the
/// space's YAML is not in the file, and of the others only those files are named.
#[test]
fn only_changes_to_the_space_s_yaml_are_listed() {
    if crate::history::available() != Some(true) {
        return;
    }
    let t = Tmp::new("other-work");
    let dir = t.space("shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    edit::init_space(&dir, &dir, "person via CLI");
    let commit = |files: &[&str], text: &str, message: &str| {
        for f in files {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), text).unwrap();
        }
        edit::commit_files(&dir, &files.iter().map(|f| f.to_string()).collect::<Vec<_>>(), message, "Sam via page").unwrap();
    };
    commit(&["types/order.yaml", "scripts/load.sh"], &format!("{}# 2\n", ORDER), "Described Order");
    for n in 0..9 {
        commit(&["notes/kookaburra-renewal.md", "target/kookaburra.yaml"], &format!("# {}\n", n), "Pricing for the kookaburra renewal");
    }
    let list = |most: usize| own_changes(&dir, most).unwrap();
    // also when the newest ones are all other work
    for most in [2, 100] {
        let got: Vec<(String, Vec<String>)> = list(most).into_iter().map(|c| (c.text, c.files)).collect();
        assert_eq!(got, [("Described Order".to_string(), vec!["types/order.yaml".to_string()]), ("Start the space".to_string(), vec!["ontology.yaml".to_string(), "types/order.yaml".to_string()])], "{}", most);
    }
    assert!(!String::from_utf8_lossy(&pack(&dir, true, &LIMITS).unwrap().0).contains("kookaburra"));
}

/// In a folder of spaces with one history, only this space's changes are listed, and one that
/// touched another space too says nothing of it. Inside another project's repository, none are. And
/// a list that came with a file is masked again when it leaves here.
#[test]
fn past_changes_are_this_space_s_own() {
    if crate::history::available() != Some(true) {
        return;
    }
    let t = Tmp::new("shared-repo");
    let top = t.0.join("spaces");
    let shop = t.space("spaces/shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    let me = t.space("spaces/me", &[("ontology.yaml", "name: me\nformat: 5\n"), ("private/glossary.yaml", "terms: []\n")]);
    edit::init_space(&top, &top, "person via CLI");
    let commit = |files: &[(&Path, &str, &str)], said: &str| {
        for (d, f, text) in files {
            std::fs::write(d.join(f), text).unwrap();
        }
        let rels: Vec<String> = files.iter().map(|(d, f, _)| format!("{}/{}", d.file_name().unwrap().to_string_lossy(), f)).collect();
        edit::commit_files(&top, &rels, said, "Sam via page").unwrap().unwrap();
    };
    commit(&[(&shop, "ontology.yaml", "name: shop\nformat: 5\ndescription: Ours.\n")], "Described the shop");
    commit(&[(&me, "ontology.yaml", "name: me\nformat: 5\ndescription: Mine.\n")], "Wrote about my numbat");
    commit(&[(&shop, "ontology.yaml", MANIFEST), (&me, "ontology.yaml", "name: me\nformat: 5\n")], "Moved the numbat out of the shop");
    let (bytes, w) = pack(&shop, false, &LIMITS).unwrap();
    let list = unpack(&bytes[..], &LIMITS).unwrap().changes;
    assert!(!String::from_utf8_lossy(&bytes).contains("numbat"));
    assert!(list.iter().any(|c| c.text == "Described the shop") && list.iter().any(|c| c.text == "Changed 1 file here, and other spaces"), "{:?} {:?}", list, w.notes);
    assert!(list.iter().all(|c| c.files.iter().all(|f| !f.contains("me/") && !f.starts_with("shop/"))), "{:?}", list);
    // deeper inside a project: that history is the project's
    let deep = t.space("spaces/app/lore/shop", &[("ontology.yaml", MANIFEST), ("types/order.yaml", ORDER)]);
    let w = pack(&deep, false, &LIMITS).unwrap().1;
    assert!(w.changes == 0 && w.notes.iter().any(|n| n.contains("another project's repository")), "{:?}", w);
    // loaded, then a word of the old list becomes private here
    let (tar, into) = (t.0.join("shop.tar"), t.0.join("loaded"));
    std::fs::write(&tar, &bytes).unwrap();
    load(&tar, &into, false, "person via CLI").unwrap();
    std::fs::create_dir_all(into.join("private")).unwrap();
    std::fs::write(into.join("private/glossary.yaml"), "terms:\n  - term: the shop\n    means: Order\n    description: What we call it.\n").unwrap();
    let again = unpack(&pack(&into, false, &LIMITS).unwrap().0[..], &LIMITS).unwrap().changes;
    assert!(again.iter().any(|c| c.text == "Described (private)") && !again.iter().any(|c| c.text == "Described the shop"), "{:?}", again);
}
