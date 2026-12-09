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
    let cfg = edit::EditConfig { allow: true, commit: false, policy: edit::CommitPolicy::Auto, git_silent: false, own: false }.for_space(&dir, &dir);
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
    assert!(bare.proposals == 3 && bare.notes.iter().any(|n| n == "Left out: 1 proposal that does not apply to this space."), "{:?}", bare);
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

fn about(version: u64, format: u32) -> Vec<u8> {
    json!({ "lorefile_file": version, "format": format, "written_by": "0", "space": "shop", "files": 2, "proposals": 0, "changes": 0 }).to_string().into_bytes()
}

/// A good file's entries, and these after them.
fn with(more: &[Entry]) -> Vec<u8> {
    use tar::EntryType::Regular as F;
    let a = about(1, 5);
    let mut all: Vec<Entry> = vec![(b"lorefile.json", F, "", &a), (b"space/ontology.yaml", F, "", MANIFEST.as_bytes()), (b"space/types/order.yaml", F, "", ORDER.as_bytes())];
    all.extend_from_slice(more);
    archive(&all)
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
        ("newer file", archive(&[(b"lorefile.json", F, "", &about(2, 5))]), "a newer Lorefile"),
        ("newer format", archive(&[(b"lorefile.json", F, "", &about(1, 6))]), "needs a newer Lorefile"),
        ("no space", archive(&[(b"lorefile.json", F, "", &about(1, 5))]), "no ontology.yaml"),
        ("not a tar", b"PK\x03\x04 this is a zip, or says so".repeat(40).to_vec(), "is not a file `lorefile export --to` wrote"),
        ("nothing", Vec::new(), "it is empty"),
        ("a space with an error", with(&[(b"space/types/a.yaml", F, "", b"entity: A\nextends: Nobody\n")]), "so it was not loaded"),
        ("a base that is not here", archive(&[(b"lorefile.json", F, "", &about(1, 5)), (b"space/ontology.yaml", F, "", b"name: shop\nformat: 5\nuses:\n  - space: base\n")]), "there is no space `base` beside this one"),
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
    let whole = with(&[(b"space/types/a.yaml", F, "", &[b'#'; 4000])]);
    assert!(try_load(&t, &whole[..whole.len() - 4000], &LIMITS).is_err());
}

/// Each limit stops the load, whatever the file says about itself.
#[test]
fn a_file_is_held_to_each_limit() {
    use tar::EntryType::Regular as F;
    let t = Tmp::new("limits");
    let small = Limits { file: 20_000, entries: 4, yaml: 500, proposals: 2, proposal: 200, changes: 2, change: 200 };
    assert!(try_load(&t, &with(&[]), &small).is_ok());
    let long = format!("{{\"at\":\"\",\"who\":\"\",\"text\":\"{}\"}}\n", "x".repeat(300));
    for (what, bytes, words) in [
        ("entries", with(&[(b"space/a.yaml", F, "", b"# a"), (b"space/b.yaml", F, "", b"# b")]), "more than 4 files"),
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
    assert!(l.notes.iter().any(|n| n.contains("8 proposals")), "{:?}", l.notes);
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
    assert_eq!(export(&dir, &t.0.join("shop.tar"), false).unwrap().files, 2);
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
    assert_eq!(m("- { rule: 'x == \"school run\"', name: No school run }\n").unwrap_err(), "beside text that must stay as it is, or over two lines");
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
    assert!(pack(&shop, false, &tight).unwrap_err().contains("can't go into one file"));
    assert!(!t.0.join("a.tar").exists());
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
