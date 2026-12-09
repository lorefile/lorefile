//! A space kept in a store other than a folder (#72): `Space::open` answers as `Space::load` does
//! for a folder holding the same files, a save hands the store one commit made by the save gate
//! (refused, with nothing written, when the store moved), and a proposal lives in the store's
//! state, never in a file. Library only: no program, no git host, no network.

#[path = "support/library_common.rs"]
mod common;
#[path = "support/stores.rs"]
mod stores;

use common::{root, Scratch};
use lorefile::{Change, Decider, Error, Event, FolderStore, HistoryEntry, MemoryStore, Note, Space, StateStore, Store, SummaryAsk};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use stores::{Broken, Db, Wrapped, DROPPED};

/// The spaces the parity test reads: every shipped example, and the fixtures that hold every kind
/// of file format 5 has, private definitions, older formats read in memory (4, 3 and 2), websites,
/// and a space built on a pack with params.
const SPACES: [&str; 13] = [
    "examples/ecommerce",
    "examples/b2b-sales",
    "examples/saas-pricing",
    "examples/supply-chain",
    "examples/supply-chain-parquet",
    "tests/fixtures/format5-everything",
    "tests/fixtures/format4-everything",
    "tests/fixtures/format3",
    "tests/fixtures/format2",
    "tests/fixtures/private",
    "tests/fixtures/website-0-3-5",
    "tests/fixtures/verdicts/spaces/agency-client",
    "tests/fixtures/verdicts/spaces/divisor",
];

/// Every file under a folder (`.lorefile/` and `.git/` too), by its path with `/`, with its bytes.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for e in walk(dir) {
        let rel = e.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
        out.push((rel, std::fs::read(&e).unwrap()));
    }
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// The entities a space's own files define (`entity: X`, `- entity: X`), read from its text.
fn entities(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for (path, text) in tree(dir) {
        if !(path.ends_with(".yaml") || path.ends_with(".yml")) || path.starts_with("data/") {
            continue;
        }
        for line in String::from_utf8_lossy(&text).lines() {
            let l = line.trim_start().trim_start_matches("- ").trim();
            if let Some(n) = l.strip_prefix("entity:") {
                let n = n.trim().trim_matches(['"', '\'']).to_string();
                if !n.is_empty() && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// Everything a reader asks of a space, as JSON: what validate says, the summary (whole, for each
/// entity's task), where each entity's rows live, and a plan of a new word.
fn answers(space: &Space, names: &[String]) -> Json {
    let report = serde_json::to_value(space.validate()).unwrap();
    let summary = space.summary(&SummaryAsk::new()).map_err(|e| e.to_string());
    let tasks: Vec<Json> = names.iter().map(|n| json!(space.summary(&SummaryAsk::new().task(&format!("change a {}", n))).map_err(|e| e.to_string()))).collect();
    let wheres: Vec<Json> = names.iter().map(|n| json!(space.where_is(n).map(|w| serde_json::to_value(w).unwrap()).map_err(|e| e.to_string()))).collect();
    let target = names.first().cloned().unwrap_or_else(|| "Order".into());
    let plan = space.plan(&Change::ops([json!({ "op": "add_term", "term": "zebra crossing", "means": target, "description": "A word for the parity test." })])).map(|p| serde_json::to_value(p).unwrap()).map_err(|e| e.to_string());
    json!({ "validate": report, "summary": summary, "tasks": tasks, "where": wheres, "plan": plan })
}

/// The first place two JSON values differ, for a readable failure.
fn first_difference(a: &Json, b: &Json, at: &str) -> Option<String> {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                if let Some(d) = first_difference(x.get(k).unwrap_or(&Json::Null), y.get(k).unwrap_or(&Json::Null), &format!("{}.{}", at, k)) {
                    return Some(d);
                }
            }
            None
        }
        (Json::Array(x), Json::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (p, q))| first_difference(p, q, &format!("{}[{}]", at, i))),
        _ if a == b => None,
        _ => Some(format!("{}:\n  folder {}\n  store  {}", at, a, b)),
    }
}

/// A space of `SPACES` as a folder to compare with: the folder itself, or, for one that uses a
/// space beside it (format5-everything and format4-everything), a copy without that one `uses:
/// {space: ..}` entry: a store has no folder beside it, and the copy has none either, so both read
/// the same files.
fn as_folder(rel: &str) -> (Option<Scratch>, PathBuf) {
    let manifest = std::fs::read_to_string(root().join(rel).join("ontology.yaml")).unwrap();
    let uses_space = |l: &str| l.contains("{ space: ") || l.trim_start().starts_with("- space:");
    if !manifest.lines().any(uses_space) {
        return (None, root().join(rel));
    }
    let (s, dir) = Scratch::copy("store-parity", rel, Path::new(rel).file_name().unwrap().to_str().unwrap());
    let without: String = manifest.lines().filter(|l| !uses_space(l)).map(|l| format!("{}\n", l)).collect();
    assert_ne!(without, manifest);
    std::fs::write(dir.join("ontology.yaml"), without).unwrap();
    (Some(s), dir)
}

/// The main test of #72: on every shipped example and fixture, a space read from a store answers
/// as the folder does, value for value, with and without private definitions: a `MemoryStore` (its
/// rows read from the folder), and the folder wrapped as a store of another type, so it goes the
/// store's way. Reading changes nothing in the folder.
#[test]
fn a_store_answers_as_the_folder_on_every_shipped_example() {
    for rel in SPACES {
        let (_scratch, dir) = as_folder(rel);
        let before = tree(&dir);
        let names = entities(&dir);
        let folder = Space::load(&dir).unwrap();
        let mem = Space::open(Arc::new(MemoryStore::from_folder(&dir).unwrap())).unwrap();
        let wrapped = Space::open(Arc::new(Wrapped::new(&dir))).unwrap();
        assert_ne!(mem.dir(), folder.dir(), "{}: a store's space is named, never its folder", rel);
        for private in [false, true] {
            let pick = |s: &Space| if private { s.include_private() } else { s.clone() };
            let want = answers(&pick(&folder), &names);
            for (how, store) in [("MemoryStore", &mem), ("a wrapped FolderStore", &wrapped)] {
                let got = answers(&pick(store), &names);
                if let Some(d) = first_difference(&want, &got, rel) {
                    panic!("{} through {} (private: {}) answers differently at {}", rel, how, private, d);
                }
            }
        }
        assert!(!folder.is_stale() && !mem.is_stale() && !wrapped.is_stale(), "{}", rel);
        assert_eq!(tree(&dir), before, "{}: reading through a store wrote nothing", rel);
    }
}

/// `Space::open` on a `FolderStore` is `Space::load` on its folder: the same code, the same folder.
#[test]
fn a_folder_store_opens_as_the_folder_loads() {
    let dir = root().join("examples/ecommerce");
    let opened = Space::open(Arc::new(FolderStore::new(&dir).unwrap())).unwrap();
    assert_eq!(opened.dir(), Space::load(&dir).unwrap().dir());
    assert!(FolderStore::new(dir.join("ontology.yaml")).is_err(), "a file is no folder");
}

fn shop() -> Vec<(&'static str, &'static str)> {
    vec![
        ("ontology.yaml", "name: Acme Shop\nformat: 5\n"),
        ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n"),
    ]
}

fn mem_shop() -> MemoryStore {
    shop().into_iter().fold(MemoryStore::new(), |m, (p, t)| m.with_file(p, t))
}

fn purchase() -> Change {
    Change::ops([json!({ "op": "add_term", "term": "purchase", "means": "Order", "description": "What Support calls an order." })])
}

/// Propose, list, accept and set aside on a space in a `MemoryStore`: the proposal and the
/// activity live in the store's state, the accept is one commit through the save gate (the agent
/// as author, the person as accepter), the store's history keeps it, and the space sees it after
/// a refresh. Nothing is written anywhere else.
#[test]
fn propose_and_accept_go_through_the_store() {
    let store = Arc::new(mem_shop());
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let seen = events.clone();
    let space = Space::open(store.clone()).unwrap().on_event(Arc::new(move |e: &Event| seen.lock().unwrap().push(e.clone())));
    let queued = space.propose(&purchase(), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
    assert_eq!(store.proposals().unwrap().len(), 1, "the proposal is in the store's state");
    assert!(!queued.path.exists(), "and no file: {}", queued.path.display());
    assert_eq!(store.files().len(), 2, "no space file was written by a proposal");
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].acceptable, "{:?}", waiting[0].blocked);
    assert!(Space::open(store.clone()).unwrap().accept(&waiting[0], &Decider::person("assistant")).is_err(), "a stand-in's name decides nothing");
    let accepted = space.accept(&waiting[0], &Decider::person("Sam")).unwrap();
    assert!(accepted.written, "{:?}", accepted);
    assert_eq!(accepted.files, ["glossary.yaml"]);
    assert_eq!(accepted.commit.as_deref(), Some("1"), "the store's new version");
    assert!(store.files()["glossary.yaml"].contains("purchase"));
    let history = store.history(None, 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].files, ["trust.yaml", "glossary.yaml"], "the word, and the grade the accept stamps on it, as in a folder");
    assert!(history[0].author.contains("agent via library (shop-assistant)") && history[0].author.contains("Sam via library"), "{}", history[0].author);
    assert_eq!(space.history(10).unwrap(), history, "the space's history is the store's");
    assert!(space.is_stale(), "the store moved");
    let fresh = space.refresh().unwrap();
    assert!(!fresh.is_stale());
    assert!(fresh.summary(&SummaryAsk::new()).unwrap().contains("purchase"));
    assert!(fresh.proposals().unwrap().is_empty(), "accepted: nothing waits");
    let activity = store.activity(10).unwrap();
    assert_eq!(activity.len(), 2, "{:?}", activity);
    assert!(activity[0].contains("proposed") && activity[1].contains("Sam accepted"), "{:?}", activity);
    // the events name the space by its `name:`, as a folder's are named by the folder
    let kinds: Vec<(&str, Option<String>)> = events.lock().unwrap().iter().map(|e| (e.kind(), e.space().map(str::to_string))).collect();
    assert!(kinds.contains(&("proposal_created", Some("acme-shop".into()))), "{:?}", kinds);
    assert!(kinds.contains(&("proposal_accepted", Some("acme-shop".into()))), "{:?}", kinds);
    assert!(kinds.iter().any(|(k, _)| *k == "space_changed"), "{:?}", kinds);
    // set aside: the state changes, no file does
    fresh.propose(&Change::ops([json!({ "op": "add_term", "term": "basket", "means": "Order", "description": "A cart." })]), &Note::new("cart words")).unwrap();
    let w = fresh.proposals().unwrap().remove(0);
    fresh.dismiss(&w, &Decider::person("Sam").reason("not our word")).unwrap();
    assert!(fresh.proposals().unwrap().is_empty());
    assert_eq!(store.history(None, 10).unwrap().len(), 1, "a dismissal commits nothing");
}

/// One accept is one `commit`, with every file of the change in it and the note's words: here a
/// change of two files, laid out as a folder's commit would say it.
#[test]
fn an_accept_is_one_commit_with_every_file() {
    let db = Arc::new(Db::with_files(&shop()));
    let space = Space::open(db.clone()).unwrap();
    let change = Change::ops([
        json!({ "op": "add_type", "name": "Customer", "description": "Someone who buys.", "properties": { "customer_id": { "type": "string", "key": true, "description": "The customer's number." } } }),
        json!({ "op": "add_term", "term": "buyer", "means": "Customer", "description": "What Sales says." }),
    ]);
    space.propose(&change, &Note::new("Sales words").from_agent("crm-agent")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let accepted = space.accept(&w, &Decider::person("Priya").app("crm")).unwrap();
    let commits = db.commits();
    assert_eq!(commits.len(), 1, "one change, one commit");
    let c = &commits[0];
    let mut files: Vec<&str> = c.files().iter().map(|(f, _)| f.as_str()).collect();
    files.sort();
    assert_eq!(files, ["glossary.yaml", "trust.yaml", "types/customer.yaml"], "the files, and the grades the accept stamps");
    assert!(c.files().iter().all(|(_, t)| t.is_some()));
    assert_eq!(c.expect().as_str(), "v0", "compiled on the version the accept read");
    assert_eq!(c.author(), "agent via library (crm-agent)");
    assert_eq!(c.accepted_by(), Some("Priya via library (crm)"));
    assert!(c.message().starts_with(c.summary()) && c.message().contains("Sales words"), "{}", c.message());
    assert_eq!(accepted.commit.as_deref(), Some("v1"));
    assert_eq!(db.files()["types/customer.yaml"], c.files().iter().find(|(f, _)| f == "types/customer.yaml").unwrap().1.clone().unwrap());
}

/// Decision 2, compare and swap: another writer lands between the gate's compile and the commit,
/// so the store refuses the commit; the accept is refused in the page's words, nothing of it is
/// written, the other writer's change stays, and the proposal still waits.
#[test]
fn a_store_that_moved_refuses_the_accept_and_nothing_is_written() {
    let db = Arc::new(Db::with_files(&shop()));
    let space = Space::open(db.clone()).unwrap();
    space.propose(&purchase(), &Note::new("Support says purchase")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    let other = "entity: Order\ndescription: One checkout, as the app now says it.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n";
    db.land_before_commit("types/order.yaml", other);
    match space.accept(&w, &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.contains("changed while you were looking"), "{}", message),
        other => panic!("not refused: {:?}", other),
    }
    assert!(db.commits().is_empty());
    assert!(!db.files().contains_key("glossary.yaml"), "nothing of the accept was written");
    assert_eq!(db.files()["types/order.yaml"], other, "the other writer's change stays");
    assert_eq!(space.proposals().unwrap().len(), 1, "the proposal still waits");
    // looked at again, it goes in on top of the other change
    let w = space.proposals().unwrap().remove(0);
    assert!(space.accept(&w, &Decider::person("Sam")).unwrap().written);
    assert_eq!(db.files()["types/order.yaml"], other);
}

/// An app's own change to its store between the listing and the accept, in a file the proposal
/// writes: the accept sees today's files and refuses what the person was not shown.
#[test]
fn a_change_from_outside_is_seen_before_an_accept() {
    let db = Arc::new(Db::with_files(&shop()));
    let space = Space::open(db.clone()).unwrap();
    space.propose(&Change::ops([json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, paid." })]), &Note::new("say paid")).unwrap();
    let w = space.proposals().unwrap().remove(0);
    assert!(!space.is_stale());
    db.poke("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n  paid_at: { type: datetime, description: When it was paid. }\n");
    assert!(space.is_stale(), "the store's version moved");
    let refused = space.accept(&w, &Decider::person("Sam")).unwrap_err();
    assert!(matches!(refused, Error::Refused { .. }), "{:?}", refused);
    assert!(db.commits().is_empty());
}

/// Two accepts at once on one store: the store's decide lock and the commit's compare and swap
/// keep them apart, and both changes end up in the files, one commit each; the same proposal
/// accepted twice at once is written once.
#[test]
fn two_accepts_at_once_both_land_whole() {
    let store = Arc::new(mem_shop());
    let space = Space::open(store.clone()).unwrap();
    for term in ["purchase", "basket"] {
        space.propose(&Change::ops([json!({ "op": "add_term", "term": term, "means": "Order", "description": "A word." })]), &Note::new(term)).unwrap();
    }
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 2);
    let runs: Vec<_> = waiting
        .into_iter()
        .map(|w| {
            let s = space.clone();
            std::thread::spawn(move || {
                // a refusal for a stale listing is fine: the second looks again and accepts
                for _ in 0..5 {
                    match s.accept(&w, &Decider::person("Sam")) {
                        Ok(a) => return a,
                        Err(_) => {
                            let again = s.proposals().unwrap().into_iter().find(|x| x.id == w.id).expect("still waiting");
                            if let Ok(a) = s.accept(&again, &Decider::person("Sam")) {
                                return a;
                            }
                        }
                    }
                }
                panic!("never accepted")
            })
        })
        .collect();
    for r in runs {
        assert!(r.join().unwrap().written);
    }
    let glossary = &store.files()["glossary.yaml"];
    assert!(glossary.contains("purchase") && glossary.contains("basket"), "{}", glossary);
    assert_eq!(store.history(None, 10).unwrap().len(), 2);
    // the same proposal twice at once: one writes, the other is refused as decided
    space.propose(&Change::ops([json!({ "op": "add_term", "term": "receipt", "means": "Order", "description": "A word." })]), &Note::new("receipt")).unwrap();
    let w = space.proposals().unwrap().into_iter().find(|w| w.summary.contains("receipt")).unwrap();
    let both: Vec<_> = (0..2).map(|_| (space.clone(), w.clone())).map(|(s, w)| std::thread::spawn(move || s.accept(&w, &Decider::person("Sam")).is_ok())).collect();
    let oks = both.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count();
    assert_eq!(oks, 1);
    assert_eq!(store.history(None, 10).unwrap().len(), 3);
}

/// A folder wrapped as a store takes the store's way and ends where the folder's own save ends:
/// the same file text, the proposal under `.lorefile/proposals/`.
#[test]
fn a_wrapped_folder_writes_what_the_folder_writes() {
    let (_a, one) = Scratch::copy("store-wrapped-a", "examples/ecommerce", "shop");
    let (_b, two) = Scratch::copy("store-wrapped-b", "examples/ecommerce", "shop");
    for (dir, space) in [(&one, Space::load(&one).unwrap()), (&two, Space::open(Arc::new(Wrapped::new(&two))).unwrap())] {
        space.propose(&purchase(), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
        assert_eq!(std::fs::read_dir(dir.join(".lorefile/proposals")).unwrap().count(), 1);
        let w = space.proposals().unwrap().remove(0);
        assert!(space.accept(&w, &Decider::person("Sam")).unwrap().written);
    }
    assert_eq!(std::fs::read_to_string(one.join("glossary.yaml")).unwrap(), std::fs::read_to_string(two.join("glossary.yaml")).unwrap());
    let yaml = |d: &PathBuf| tree(d).into_iter().filter(|(p, _)| !p.starts_with(".lorefile")).collect::<Vec<_>>();
    assert_eq!(yaml(&one), yaml(&two), "the same files, byte for byte");
}

/// `uses: {space: ..}` reads a folder beside the space: a space in a store uses packs only, and is
/// told so in a sentence; a pack works.
#[test]
fn a_store_uses_packs_and_says_why_not_a_space() {
    let store = MemoryStore::new().with_file("ontology.yaml", "name: client\nformat: 5\nuses:\n  - space: base\n").with_file("types/x.yaml", "entity: X\ndescription: An x.\nproperties:\n  x_id: { type: string, key: true, description: The id. }\n");
    let space = Space::open(Arc::new(store)).unwrap();
    let said: Vec<String> = space.validate().errors().map(|d| d.message.clone()).collect();
    assert!(said.iter().any(|m| m.contains("a space in a store uses packs only")), "{:?}", said);
    let packed = MemoryStore::new().with_file("ontology.yaml", "name: payments\nformat: 5\nuses:\n  - pack: stripe\n");
    let space = Space::open(Arc::new(packed)).unwrap();
    assert!(space.validate().ok(), "{:?}", space.validate().diagnostics());
}

/// A store with no `ontology.yaml` holds no space; a store that can't be read says so in its words.
#[test]
fn a_store_without_a_space_or_that_fails_says_so() {
    assert!(matches!(Space::open(Arc::new(MemoryStore::new())), Err(Error::NotFound { .. })));
    let err = Space::open(Arc::new(Broken)).unwrap_err();
    assert!(matches!(&err, Error::Io { message } if message == "the database is down"), "{:?}", err);
}

/// A store with no rows folder reads the rows its inputs carry and no file: a check that needs
/// one answers unknown, never a pass; with the rows folder it answers as the folder.
#[test]
fn rows_come_from_the_store_rows_folder_only() {
    let dir = root().join("examples/b2b-sales");
    let mut files = MemoryStore::new();
    for (p, t) in MemoryStore::from_folder(&dir).unwrap().files() {
        files = files.with_file(&p, &t);
    }
    let bare = Space::open(Arc::new(files)).unwrap();
    let with_rows = Space::open(Arc::new(MemoryStore::from_folder(&dir).unwrap())).unwrap();
    let folder = Space::load(&dir).unwrap();
    let names = entities(&dir);
    let w = |s: &Space| names.iter().map(|n| s.where_is(n).map(|w| w.readable_here)).collect::<Vec<_>>();
    assert_eq!(w(&with_rows).iter().map(|r| r.as_ref().ok().cloned()).collect::<Vec<_>>(), w(&folder).iter().map(|r| r.as_ref().ok().cloned()).collect::<Vec<_>>());
    let said: Vec<String> = bare.validate().warnings().filter(|d| d.code == "W106").map(|d| d.message.clone()).collect();
    assert!(!said.is_empty() && said.iter().all(|m| m.contains("not found at data/") && m.contains("names no folder for its rows") && !m.contains("/dev/null")), "{:?}", said);
}

/// A copy into an empty store goes through the save gate as one commit: the files byte for byte,
/// the waiting proposals under their ids; a store that holds a file is refused, and so is a space
/// with private definitions copied without asking for them.
#[test]
fn a_copy_moves_a_space_between_stores() {
    let (_s, dir) = Scratch::copy("store-copy", "examples/ecommerce", "shop");
    let folder = Space::load(&dir).unwrap();
    folder.propose(&purchase(), &Note::new("Support says purchase").from_agent("shop-assistant")).unwrap();
    let db = Arc::new(Db::empty(&dir));
    let copy = folder.copy_to(db.clone(), &Decider::person("Sam")).unwrap();
    assert_eq!(db.commits().len(), 1, "one change");
    assert_eq!(db.commits()[0].author(), "Sam via library");
    let want: std::collections::BTreeMap<String, String> = MemoryStore::from_folder(&dir).unwrap().files();
    assert_eq!(db.files(), want, "every YAML file, byte for byte");
    assert_eq!(copy.proposals().unwrap().len(), 1, "the waiting proposal came along");
    assert_eq!(serde_json::to_value(copy.validate()).unwrap(), serde_json::to_value(folder.validate()).unwrap());
    // and back into an empty folder, which is its own store
    let target = Scratch::new("store-copy-back");
    let empty = target.0.join("shop");
    std::fs::create_dir_all(&empty).unwrap();
    let again = copy.copy_to(Arc::new(FolderStore::new(&empty).unwrap()), &Decider::person("Sam")).unwrap();
    assert_eq!(again.dir(), empty.as_path());
    let yaml = |d: &Path| tree(d).into_iter().filter(|(p, _)| !p.starts_with(".lorefile") && (p.ends_with(".yaml") || p.ends_with(".yml"))).collect::<Vec<_>>();
    assert_eq!(yaml(&empty), yaml(&dir));
    // refused: a store with files in it; a space with private definitions, unless asked for
    assert!(matches!(folder.copy_to(db.clone(), &Decider::person("Sam")), Err(Error::Refused { .. })));
    let private = Space::load(root().join("tests/fixtures/private")).unwrap();
    assert!(matches!(private.copy_to(Arc::new(MemoryStore::new()), &Decider::person("Sam")), Err(Error::Refused { .. })));
    let mem = Arc::new(MemoryStore::new());
    private.include_private().copy_to(mem.clone(), &Decider::person("Sam")).unwrap();
    assert!(mem.files().keys().any(|k| k.starts_with("private/")));
}

/// The other ways in work on a space in a store as on a folder: a run's claims (`learn_run`) and
/// notes from a notes app (`import_markdown`) wait as proposals in the store's state, and the notes
/// are written from the store's files (`export_markdown`), outside it.
#[test]
fn learn_run_and_markdown_work_on_a_store() {
    let store = Arc::new(mem_shop());
    let space = Space::open(store.clone()).unwrap();
    let run = lorefile::Run::new("weekly orders, 4 Dec", "2026-12-04")
        .step(2, "open the orders list", "orders show their checkout number")
        .claim(json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, listed by its number.", "evidence_step": 2 }))
        .from_agent("shop-assistant");
    let learned = space.learn_run(&run.answers("Sam", [])).unwrap();
    assert!(learned.saved, "{:?}", learned);
    assert_eq!(store.proposals().unwrap().len(), 1);
    let scratch = Scratch::new("store-markdown");
    let vault = scratch.0.join("vault");
    let done = space.export_markdown(&vault, &lorefile::MarkdownOptions::new()).unwrap();
    assert!(done.written.contains(&PathBuf::from("entities/Order.md")), "{:?}", done.written);
    let note = std::fs::read_to_string(vault.join("entities/Order.md")).unwrap();
    std::fs::write(vault.join("entities/Order.md"), note.replace("One checkout.", "One checkout, as Support writes it.")).unwrap();
    let queued = space.import_markdown(&vault, &lorefile::Import::by("Sam")).unwrap();
    assert!(!queued.id.is_empty());
    assert_eq!(store.proposals().unwrap().len(), 2, "the import waits in the store's state");
    assert_eq!(store.files().len(), 2, "and no space file was written");
    let w = space.proposals().unwrap().into_iter().find(|w| w.id == queued.id).unwrap();
    assert!(w.acceptable, "{:?}", w.blocked);
    assert!(space.accept(&w, &Decider::person("Sam")).unwrap().written);
    assert!(store.files()["types/order.yaml"].contains("as Support writes it"));
}

/// Push, Pull and the Share address are a folder's git history: a space in a store says so.
#[cfg(feature = "git-builtin")]
#[test]
fn a_store_has_no_share() {
    let space = Space::open(Arc::new(mem_shop())).unwrap();
    let refused = space.push(&lorefile::PushOptions::new()).unwrap_err().to_string();
    assert!(refused.contains("kept in a store"), "{}", refused);
    assert!(space.pull(&lorefile::PullOptions::new()).is_err());
    assert!(space.set_share_address("https://example.com/x.git").is_err());
    assert_eq!(space.share_address(), None);
}

/// A shop with an older word and its grade: what a save that misread a file would lose.
fn graded_shop() -> Db {
    let mut files = shop();
    files.push(("glossary.yaml", "terms:\n  - term: basket\n    means: Order\n    description: An unpaid order.\n"));
    files.push(("trust.yaml", "trust:\n  entities:\n    Order: { grade: accepted, by: Priya, at: \"2026-12-01\", of: \"000000000000\" }\n"));
    Db::with_files(&files)
}

/// A call to the store that fails (a database drops one connection) is never read as "no such
/// file": whichever one call of an accept fails, the accept is refused with nothing written, or
/// every file is as the accept that had no failure leaves it. Older words and grades are never lost.
#[test]
fn a_store_call_that_fails_never_loses_a_file_or_a_grade() {
    let ready = || {
        let db = Arc::new(graded_shop());
        let space = Space::open(db.clone()).unwrap();
        assert!(space.validate().ok(), "{:?}", space.validate().diagnostics());
        space.propose(&purchase(), &Note::new("Support says purchase")).unwrap();
        let w = space.proposals().unwrap().remove(0);
        db.fail_call(None);
        (db, space, w)
    };
    let (db, space, w) = ready();
    let before = db.files();
    assert!(space.accept(&w, &Decider::person("Sam")).unwrap().written);
    let (want, calls) = (db.files(), db.calls());
    assert!(want["trust.yaml"].contains("Priya") && want["glossary.yaml"].contains("basket") && want["glossary.yaml"].contains("purchase"), "{:?}", want);
    let (mut refused, mut wrong) = (0, Vec::new());
    for n in 0..calls {
        let (db, space, w) = ready();
        db.fail_call(Some(n));
        let done = space.accept(&w, &Decider::person("Sam"));
        db.fail_call(None);
        match done {
            Err(e) => {
                refused += 1;
                if db.files() != before || !db.commits().is_empty() {
                    wrong.push(format!("call {}: refused ({}), but the store was written", n, e));
                }
                if !e.to_string().contains(DROPPED) {
                    wrong.push(format!("call {}: refused without the store's words: {}", n, e));
                }
            }
            Ok(a) => {
                if db.files() != want {
                    wrong.push(format!("call {}: accepted, and the files are not what the change makes:\n{}\n{}", n, db.files().get("trust.yaml").cloned().unwrap_or_default(), db.files().get("glossary.yaml").cloned().unwrap_or_default()));
                }
                // written, and the record of it was lost: said, since the proposal still waits
                if space.proposals().unwrap().iter().any(|x| x.id == w.id) && a.notes.is_empty() {
                    wrong.push(format!("call {}: accepted, the proposal still waits, and nothing says so", n));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {} calls:\n{}", wrong.len(), calls, wrong.join("\n"));
    assert!(refused > 5, "only {} of {} calls refused the accept", refused, calls);
}

/// The same for what only reads or proposes: whichever one call fails, the answer is the store's
/// error or the whole right answer, never one with a file or a proposal missing.
#[test]
fn a_store_call_that_fails_fails_the_call_never_shortens_the_answer() {
    type Ask = fn(&Db, &Space) -> Result<Json, Error>;
    let asks: [(&str, Ask); 5] = [
        ("refresh", |db, s| {
            db.poke("types/order.yaml", "entity: Order\ndescription: One checkout, again.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\n");
            let fresh = s.refresh()?;
            Ok(json!([serde_json::to_value(fresh.validate()).unwrap(), fresh.plan(&purchase())?.files.len()]))
        }),
        ("summary", |_, s| s.summary(&SummaryAsk::new()).map(|t| json!(t))),
        ("plan", |_, s| s.plan(&purchase()).map(|p| serde_json::to_value(p).unwrap())),
        ("proposals", |_, s| s.proposals().map(|ws| json!(ws.iter().map(|w| json!([w.summary, w.acceptable, w.files.iter().map(|f| json!([f.path, f.before, f.after])).collect::<Vec<_>>()])).collect::<Vec<_>>()))),
        ("propose", |db, s| {
            let q = s.propose(&Change::ops([json!({ "op": "add_term", "term": "receipt", "means": "Order", "description": "A word." })]), &Note::new("receipt"))?;
            db.fail_call(None);
            let Some(w) = s.proposals().unwrap().into_iter().find(|w| w.id == q.id) else { return Ok(json!("queued, and nothing waits")) };
            Ok(json!(w.files.iter().map(|f| json!([f.path, f.before, f.after])).collect::<Vec<_>>()))
        }),
    ];
    let mut wrong = Vec::new();
    for (name, ask) in asks {
        let ready = || {
            let db = graded_shop();
            let db = Arc::new(db);
            let space = Space::open(db.clone()).unwrap();
            space.propose(&purchase(), &Note::new("Support says purchase")).unwrap();
            db.fail_call(None);
            (db, space)
        };
        let (db, space) = ready();
        let want = ask(&db, &space).unwrap();
        let calls = db.calls().max(12);
        for n in 0..calls {
            let (db, space) = ready();
            db.fail_call(Some(n));
            match ask(&db, &space) {
                Err(e) if e.to_string().contains(DROPPED) => {}
                Err(e) => wrong.push(format!("{} call {}: without the store's words: {}", name, n, e)),
                Ok(got) if got == want => {}
                Ok(got) => wrong.push(format!("{} call {}: {}", name, n, first_difference(&want, &got, "").unwrap_or_default().chars().take(300).collect::<String>())),
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

// --- the reviews of ed9636c ---

/// Two past changes a space came with, newest first.
fn past() -> Vec<HistoryEntry> {
    vec![HistoryEntry::new("", "2026-12-02T10:00:00+00:00", "Priya via page", "Added the word basket", vec!["glossary.yaml".into()]), HistoryEntry::new("", "2026-12-01T10:00:00+00:00", "Sam", "Start the space", vec![])]
}

fn listed(to: &dyn StateStore) -> bool {
    to.earlier().unwrap() == past()
}

/// The list of past changes a space came with goes on with it (#99): from a folder that was loaded from
/// a file into an app's store, and from there into a folder. It stays apart from the history and from
/// the activity log. A space that came with none brings none, its own history included.
#[test]
fn a_copy_carries_the_past_changes_the_space_came_with() {
    let (_s, dir) = Scratch::copy("store-earlier", "examples/ecommerce", "shop");
    let none = Arc::new(MemoryStore::new());
    let sam = Decider::person("Sam");
    Space::load(&dir).unwrap().copy_to(none.clone(), &sam).unwrap();
    assert!(none.earlier().unwrap().is_empty());
    assert!(!dir.join(".lorefile/earlier.jsonl").exists());
    FolderStore::new(&dir).unwrap().put_earlier(&past()).unwrap();
    let db = Arc::new(Db::empty(&dir));
    let copy = Space::load(&dir).unwrap().copy_to(db.clone(), &sam).unwrap();
    assert!(listed(db.as_ref()));
    assert!(copy.history(50).unwrap().iter().all(|e| !e.summary.contains("basket")));
    assert!(db.activity(50).unwrap().iter().all(|l| !l.contains("basket")));
    let target = Scratch::new("store-earlier-back");
    let store = Arc::new(FolderStore::new(&target.0).unwrap());
    copy.copy_to(store.clone(), &sam).unwrap();
    assert!(listed(store.as_ref()));
}

/// Without asking for private definitions, the list goes on as an export masks it (#99's security
/// review, M1): no path under `private/`, and no name that was private here once.
#[cfg(feature = "git-builtin")]
#[test]
fn a_copy_masks_what_was_private_once_in_the_list() {
    let scratch = Scratch::new("store-earlier-masked");
    let dir = scratch.0.join("shop");
    for (f, t) in shop() {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), t).unwrap();
    }
    let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"]).args(args).output().is_ok_and(|o| o.status.success());
    if !git(&["init", "-q", "-b", "main"]) {
        return;
    }
    let quiet = dir.join("types/quokka.yaml");
    std::fs::write(&quiet, "entity: Quokka\ndescription: A quiet donor.\nprivate: true\nproperties:\n  quokka_id: { type: string, key: true, description: The id. }\n").unwrap();
    assert!(git(&["add", "-A"]) && git(&["commit", "-q", "-m", "Start"]));
    std::fs::remove_file(&quiet).unwrap();
    assert!(git(&["add", "-A"]) && git(&["commit", "-q", "-m", "Gone"]));
    let list = vec![HistoryEntry::new("", "2026-12-01T10:00:00+00:00", "Sam", "Wrote down Quokka", vec!["private/types/hush.yaml".into(), "types/order.yaml".into()])];
    FolderStore::new(&dir).unwrap().put_earlier(&list).unwrap();
    let sam = Decider::person("Sam");
    let (shared, all) = (Arc::new(MemoryStore::new()), Arc::new(MemoryStore::new()));
    Space::load(&dir).unwrap().copy_to(shared.clone(), &sam).unwrap();
    let got = shared.earlier().unwrap().remove(0);
    assert_eq!((got.summary.as_str(), got.files), ("Wrote down (private)", vec!["types/order.yaml".to_string()]));
    Space::load(&dir).unwrap().include_private().copy_to(all.clone(), &sam).unwrap();
    assert_eq!(all.earlier().unwrap(), list);
}

/// A copy moves all of it or says what it left: whichever one call to either store fails, the copy
/// is whole, or nothing was written, or the error names each proposal that did not come along, and
/// the list of past changes when that did not (#99).
#[test]
fn a_copy_never_leaves_a_proposal_behind_without_a_word() {
    let source = || {
        let db = Arc::new(graded_shop());
        let s = Space::open(db.clone()).unwrap();
        for t in ["purchase", "receipt", "cart"] {
            s.propose(&Change::ops([json!({ "op": "add_term", "term": t, "means": "Order", "description": "A word." })]), &Note::new(t)).unwrap();
        }
        db.put_earlier(&past()).unwrap();
        db.fail_call(None);
        (db, s)
    };
    let (from, s) = source();
    let to = Arc::new(Db::default());
    s.copy_to(to.clone(), &Decider::person("Sam")).unwrap();
    let (reads, writes) = (from.calls(), to.calls());
    assert_eq!((to.files(), to.kept().len()), (from.files(), 3));
    let (mut wrong, mut partly) = (Vec::new(), 0);
    for (side, n) in (0..reads).map(|n| ("source", n)).chain((0..writes).map(|n| ("target", n))) {
        let (from, s) = source();
        let to = Arc::new(Db::default());
        if side == "source" { from.fail_call(Some(n)) } else { to.fail_call(Some(n)) }
        let done = s.copy_to(to.clone(), &Decider::person("Sam"));
        let (kept, ids) = (to.kept(), from.kept());
        // the one failure is used up by now, unless the copy never came to it
        from.fail_call(None);
        to.fail_call(None);
        match done {
            Ok(_) if to.files() == from.files() && kept.len() == 3 && listed(to.as_ref()) => {}
            Ok(_) => wrong.push(format!("{} call {}: Ok, with {} of 3 proposals", side, n, kept.len())),
            Err(e) if to.commits().is_empty() => {
                if !to.files().is_empty() || !kept.is_empty() || !e.to_string().contains(DROPPED) {
                    wrong.push(format!("{} call {}: refused, and the target holds something, or without the store's words: {}", side, n, e));
                }
            }
            Err(e) => {
                partly += 1;
                let said = e.to_string();
                let named: Vec<&String> = ids.keys().filter(|id| said.contains(id.as_str())).collect();
                let missing: Vec<&String> = ids.keys().filter(|id| !kept.contains_key(*id)).collect();
                if named != missing || said.contains("the past changes it came with") == listed(to.as_ref()) || !said.contains("were copied") || !said.contains(DROPPED) {
                    wrong.push(format!("{} call {}: {:?} did not come along, and the error says: {}", side, n, missing, said));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), reads + writes, wrong.join("\n"));
    assert!(partly >= 4, "each proposal's own write was made to fail, and the list's");
    // into a folder: a source that fails leaves the folder empty
    for n in 0..reads {
        let (from, s) = source();
        from.fail_call(Some(n));
        let dir = Scratch::new("copy-folder");
        if s.copy_to(Arc::new(FolderStore::new(&dir.0).unwrap()), &Decider::person("Sam")).is_err() {
            let left: Vec<String> = tree(&dir.0).into_iter().map(|(p, _)| p).filter(|p| p.ends_with(".yaml")).collect();
            assert!(left.is_empty(), "source call {}: {:?}", n, left);
        } else {
            assert_eq!(std::fs::read_dir(dir.0.join(".lorefile/proposals")).unwrap().count(), 3, "source call {}", n);
        }
    }
}

/// A store that lists a file under a name that is not a space file's path, or leaves the manifest out
/// of its list, is not read without that file (its guardrails, its policy): the load fails and says
/// which. What a folder's walk skips is skipped.
#[test]
fn a_listing_that_is_off_fails_the_load_and_names_the_path() {
    let rules = "constraints:\n  - id: R-1\n    name: Never\n    description: Never.\n    applies_to: Order\n    rule: has(self.order_id)\n    severity: block\n";
    let mut files = shop();
    files.push(("constraints/rules.yaml", rules));
    for bad in ["/constraints/rules.yaml", "constraints\\rules.yaml", "constraints//rules.yaml", "./constraints/rules.yaml", "types/../constraints/rules.yaml", " constraints/rules.yaml", "~/rules.yaml"] {
        let db = Db::with_files(&files);
        db.list_as(&["ontology.yaml", "types/order.yaml", bad]);
        match Space::open(Arc::new(db)) {
            Err(e) => assert!(e.to_string().contains(bad), "{:?}: {}", bad, e),
            Ok(_) => panic!("{:?} was left out without a word", bad),
        }
    }
    let db = Db::with_files(&files);
    db.list_as(&["types/order.yaml", "constraints/rules.yaml"]);
    match Space::open(Arc::new(db)) {
        Err(e) => assert!(e.to_string().contains("ontology.yaml") && e.to_string().contains("list"), "{}", e),
        Ok(_) => panic!("read without its manifest"),
    }
    let db = Db::with_files(&files);
    db.list_as(&["ontology.yaml", "types/order.yaml", "constraints/rules.yaml", "data/rows.yaml", "types/.draft.yaml", ".git/x.yaml", "target/y.yaml", "notes.md", "/readme.txt"]);
    assert!(Space::open(Arc::new(db)).unwrap().validate().ok());
}

/// A rule that names its own space by its `name:` answers as in a folder, also when that name is not
/// the short form Lorefile gives a store's space.
#[test]
fn a_space_in_a_store_knows_its_own_name() {
    let files = [
        ("ontology.yaml", "name: Acme_Shop\nformat: 5\n"),
        ("types/order.yaml", shop()[1].1),
        ("actions/close.yaml", "action: close_order\ndescription: Close it.\ninputs:\n  order: { type: Order }\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: R-1\n    name: Defined here\n    description: It is ours.\n    applies_to: close_order\n    rule: 'defined(\"Acme_Shop:entity:Order\")'\n    severity: block\n"),
    ];
    let t = Scratch::new("own-name");
    let dir = t.0.join("till");
    for (f, text) in files {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), text).unwrap();
    }
    let asked = |s: Space| json!([serde_json::to_value(s.validate()).unwrap(), serde_json::to_value(s.check("close_order", &lorefile::Inputs::new().set("order", json!({ "order_id": "O-1" }))).unwrap()).unwrap()]);
    let folder = asked(Space::load(&dir).unwrap());
    assert_eq!(folder[1]["verdict"], "pass", "{}", folder);
    assert_eq!(asked(Space::open(Arc::new(Db::with_files(&files))).unwrap()), folder);
}

/// A proposal is kept whole or not at all: whichever store call fails, an error means nothing new
/// waits, and what waits after an Ok holds every file, its ops and its run.
#[test]
fn nothing_waits_after_a_propose_that_failed() {
    type Send = fn(&Space) -> Result<(), Error>;
    let sends: [(&str, Send); 4] = [
        ("one file", |s| s.propose(&purchase(), &Note::new("one")).map(|_| ())),
        ("two files", |s| s.propose(&Change::ops([json!({ "op": "add_type", "name": "Customer", "description": "Buys.", "properties": { "customer_id": { "type": "string", "key": true, "description": "Id." } } }), json!({ "op": "add_term", "term": "buyer", "means": "Customer", "description": "A word." })]), &Note::new("two")).map(|_| ())),
        ("a run", |s| s.learn_run(&lorefile::Run::new("weekly", "2026-12-04").step(2, "open", "seen").claim(json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, numbered.", "evidence_step": 2 })).answers("Sam", [])).map(|l| assert!(l.saved))),
        ("a run again", |s| s.learn_run(&lorefile::Run::new("monthly", "2026-12-04").step(2, "open", "seen").claim(json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, again.", "evidence_step": 2 })).answers("Sam", [])).map(|l| assert!(l.saved))),
    ];
    // ids and times differ from one run to the next; the rest of the record must not
    let plain = |t: &str| {
        let mut j: Json = serde_json::from_str(t).unwrap();
        for k in ["id", "created_at", "resolved_at", "replaced_by"] {
            j.as_object_mut().unwrap().remove(k);
        }
        j
    };
    let mut wrong = Vec::new();
    for (name, send) in sends {
        let ready = || {
            let db = Arc::new(graded_shop());
            let s = Space::open(db.clone()).unwrap();
            // the same run waits already, with other words: the new one replaces it
            s.learn_run(&lorefile::Run::new("monthly", "2026-12-04").step(2, "open", "seen").claim(json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, first try.", "evidence_step": 2 })).answers("Sam", [])).unwrap();
            db.fail_call(None);
            (db, s)
        };
        let (db, s) = ready();
        let old: Vec<String> = db.kept().into_keys().collect();
        send(&s).unwrap();
        let calls = db.calls();
        let new = |db: &Db, old: &[String]| db.kept().into_iter().filter(|(id, _)| !old.contains(id)).map(|(_, t)| plain(&t)).collect::<Vec<_>>();
        let want = new(&db, &old);
        assert_eq!(want.len(), 1, "{}", name);
        for n in 0..calls {
            let (db, s) = ready();
            let (old, before): (Vec<String>, _) = (db.kept().into_keys().collect(), db.kept());
            db.fail_call(Some(n));
            let done = send(&s);
            db.fail_call(None);
            match done {
                Err(e) if db.kept() != before => wrong.push(format!("{}, call {}: an error ({}), and something new waits", name, n, e)),
                Err(_) => {}
                Ok(()) if new(&db, &old) != want => wrong.push(format!("{}, call {}: Ok, and what waits is not the whole proposal", name, n)),
                Ok(()) => {}
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// The store took the change and its answer was lost: the accept doesn't say nothing was written,
/// and looking again and accepting again writes nothing twice.
#[test]
fn a_commit_whose_answer_was_lost_is_not_written_twice() {
    for change in [purchase(), Change::ops([json!({ "op": "set_type_description", "type": "Order", "text": "One checkout, paid." })])] {
        let db = Arc::new(graded_shop());
        let space = Space::open(db.clone()).unwrap();
        space.propose(&change, &Note::new("say it")).unwrap();
        let w = space.proposals().unwrap().remove(0);
        db.lose_answer();
        let said = space.accept(&w, &Decider::person("Sam")).unwrap_err().to_string();
        assert!(said.contains("did not confirm") && !said.contains("nothing was written"), "{}", said);
        let once = db.files();
        assert_eq!(db.commits().len(), 1);
        // the same listing again, and a fresh one
        let _ = space.accept(&w, &Decider::person("Sam"));
        for w in space.proposals().unwrap() {
            let _ = space.accept(&w, &Decider::person("Sam"));
        }
        assert_eq!(db.files()["glossary.yaml"], once["glossary.yaml"]);
        assert_eq!(db.files()["types/order.yaml"], once["types/order.yaml"]);
    }
}

/// A report of a check, accepted on a space in a store: one commit of the grades, the metric's grade
/// says checked and by whom, and a call that fails never loses another grade.
#[test]
fn accepting_a_check_goes_through_the_store() {
    let t = Scratch::new("check");
    let dir = t.0.join("shop");
    for (f, text) in shop().into_iter().chain([("sources/shop.yaml", "connection: shop\nkind: bigquery\ndescription: The shop's tables.\n")]) {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), text).unwrap();
    }
    let s = Space::load(&dir).unwrap();
    s.propose(&Change::ops([json!({ "op": "add_metric", "metric": "orders", "description": "How many orders.", "owner": "Sales", "sql": "select count(*) from orders" })]), &Note::new("count them")).unwrap();
    s.accept(&s.proposals().unwrap()[0], &Decider::person("Priya")).unwrap();
    // an agent reports a check over MCP, as it does on any folder
    let mut mcp = lorefile::McpSession::open(&dir, &lorefile::McpOptions::new()).unwrap();
    mcp.handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "till", "version": "1" } } }).to_string());
    let said = mcp.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "record_check", "kind": "metric", "name": "orders", "against": "shop", "note": "matched the till" } } }).to_string()).unwrap();
    assert!(said.contains("queued as"), "{}", said);
    let ready = || {
        let db = Arc::new(Db::default());
        let s = Space::load(&dir).unwrap().copy_to(db.clone(), &Decider::person("Sam")).unwrap();
        let w = s.proposals().unwrap().remove(0);
        db.fail_call(None);
        (db, s, w)
    };
    let (db, s, w) = ready();
    let before = db.files();
    assert!(s.accept(&w, &Decider::person("Ann")).unwrap().written);
    let (want, calls, commits) = (db.files(), db.calls(), db.commits());
    assert_eq!(commits.len(), 2, "the copy, and the check");
    assert_eq!(commits[1].files().iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(), ["trust.yaml"]);
    let line = want["trust.yaml"].lines().find(|l| l.trim_start().starts_with("orders:")).unwrap().to_string();
    assert!(line.contains("grade: checked") && line.contains("Ann") && line.contains("matched the till"), "{}", line);
    for n in 0..calls {
        let (db, s, w) = ready();
        db.fail_call(Some(n));
        match s.accept(&w, &Decider::person("Ann")) {
            Ok(_) => assert_eq!(db.files(), want, "call {}", n),
            Err(_) => assert_eq!(db.files(), before, "call {}", n),
        }
    }
}

/// Two apps open the same store, and its lock keeps nobody out: the version alone keeps them apart.
/// The one whose commit finds the other's is refused, and nothing of either is lost.
#[test]
fn compare_and_swap_alone_keeps_two_spaces_apart() {
    let db = Arc::new(graded_shop());
    db.loose_lock();
    let (a, b) = (Space::open(db.clone()).unwrap(), Space::open(db.clone()).unwrap());
    assert_ne!(a.dir(), b.dir(), "opened apart");
    for t in ["purchase", "receipt"] {
        a.propose(&Change::ops([json!({ "op": "add_term", "term": t, "means": "Order", "description": "A word." })]), &Note::new(t)).unwrap();
    }
    let mut ws = a.proposals().unwrap();
    let (second, first) = (ws.remove(1), ws.remove(0));
    let other = std::thread::spawn({
        let (b, second) = (b.clone(), second.clone());
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (done, ended) = std::sync::mpsc::channel::<()>();
        // B accepts while A's commit is on its way
        db.during_commit(move || {
            go.send(()).unwrap();
            ended.recv().unwrap();
        });
        move || {
            wait.recv().unwrap();
            let r = b.accept(&second, &Decider::person("Ann"));
            done.send(()).unwrap();
            r
        }
    });
    let refused = a.accept(&first, &Decider::person("Sam")).unwrap_err().to_string();
    assert!(other.join().unwrap().unwrap().written);
    assert!(refused.contains("changed while you were looking"), "{}", refused);
    let g = &db.files()["glossary.yaml"];
    assert!(g.contains("basket") && g.contains("receipt") && !g.contains("purchase"), "{}", g);
    let again = a.proposals().unwrap().into_iter().find(|w| w.id == first.id).unwrap();
    assert!(a.accept(&again, &Decider::person("Sam")).unwrap().written);
    let g = &db.files()["glossary.yaml"];
    assert!(g.contains("basket") && g.contains("receipt") && g.contains("purchase"), "{}", g);
    assert!(db.files()["trust.yaml"].contains("Priya"));
}

/// What is private is worked out from the files as they were loaded: a store call that fails later
/// changes no answer after it, and `validate` asks the store nothing.
#[test]
fn a_failed_read_never_decides_what_is_private() {
    let files = [("ontology.yaml", "name: client\nformat: 5\nuses:\n  - { pack: crm, private: true }\nareas:\n  - name: Pipeline\n    description: Our own pipeline.\n    entities: [Lead]\n"), ("types/lead.yaml", "entity: Lead\ndescription: Someone who may buy.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n")];
    let answers = |s: &Space| json!([serde_json::to_value(s.validate()).unwrap(), s.summary(&SummaryAsk::new().area("Pipeline")).map_err(|e| e.to_string())]);
    let want = answers(&Space::open(Arc::new(Db::with_files(&files))).unwrap());
    assert!(want[1]["Ok"].as_str().is_some_and(|t| t.contains("Our own pipeline")), "{}", want);
    for n in 0..8 {
        let db = Arc::new(Db::with_files(&files));
        let s = Space::open(db.clone()).unwrap();
        db.fail_call(Some(n));
        s.validate();
        assert_eq!(db.calls(), 0, "validate asked the store");
        let _ = s.summary(&SummaryAsk::new().area("Pipeline"));
        db.fail_call(None);
        assert_eq!(answers(&s), want, "after call {} failed", n);
    }
}

/// A waiting proposal that would add a private definition is no more copied unasked than one in the
/// files: under `private/`, or marked in a shared file.
#[test]
fn a_copy_refuses_a_proposal_that_would_add_a_private_definition() {
    let store = Arc::new(mem_shop());
    let s = Space::open(store.clone()).unwrap();
    s.propose(&Change::ops([json!({ "op": "set_private", "kind": "entity", "name": "Order", "on": true })]), &Note::new("hide it")).unwrap();
    let id = s.proposals().unwrap()[0].id.clone();
    let to = Arc::new(MemoryStore::new());
    match s.copy_to(to.clone(), &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.contains(&id) && message.contains("include_private"), "{}", message),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(to.files().is_empty() && to.proposals().unwrap().is_empty());
    s.include_private().copy_to(to.clone(), &Decider::person("Sam")).unwrap();
    assert_eq!(to.proposals().unwrap().len(), 1);
}

/// A proposal id is a file name in a folder, on every system.
#[test]
fn a_folder_store_takes_no_id_that_leaves_its_folder() {
    let t = Scratch::new("ids");
    let f = FolderStore::new(&t.0).unwrap();
    for id in ["C:evil", "../evil", "a/b", "a\\b", ".evil", "", "a\0b"] {
        assert!(f.put_proposal(id, "{}", true).is_err() && f.proposal(id).is_err(), "{:?}", id);
    }
    f.put_proposal("p-20261209-100000-1", "{}", true).unwrap();
}
