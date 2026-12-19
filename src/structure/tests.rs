//! The record's shape and the rules that need no git: who sees a space on a branch, the per-space guard, who may
//! accept, and the order of Publish.

use super::records::{Folder, Records};
use super::*;

fn folder(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("lorefile-structure-unit-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn priyas() -> Record {
    let mut r = Record::new("priya", "Priya");
    r.spaces.push(NewSpace { id: "globex-eu".into(), name: "globex-eu".into(), open: vec![Open { name: "Lee".into(), role: Role::Owner }], live: false });
    r.moves.push(Move { id: "m-1".into(), kind: "entity".into(), name: "Order".into(), from: "client-globex".into(), to: "globex-eu".into(), file: "types/order.yaml".into(), to_file: "types/order.yaml".into(), stub: true, by: "Priya via page".into(), at: "now".into(), ..Default::default() });
    r
}

#[test]
fn a_space_on_a_branch_is_seen_by_its_person_the_owner_and_who_could_accept_it() {
    let root = folder("hidden");
    let recs = Folder::new(&root);
    change(&recs, "priya", "Priya", |r| {
        *r = priyas();
        Ok(())
    })
    .unwrap();
    let every = |role| Access::every(role);
    assert!(hidden(&recs, Viewer::Owner).is_empty());
    assert!(hidden(&recs, Viewer::Person { draft: "priya", access: &every(Role::Suggester) }).is_empty(), "her own");
    assert!(hidden(&recs, Viewer::Person { draft: "lee", access: &every(Role::Editor) }).is_empty(), "Lee could accept it");
    assert_eq!(hidden(&recs, Viewer::Person { draft: "kit", access: &every(Role::Reader) }), vec!["globex-eu".to_string()]);
    assert_eq!(hidden(&recs, Viewer::Ai { draft: None }), vec!["globex-eu".to_string()], "the owner's agent token reads main");
    assert!(hidden(&recs, Viewer::Ai { draft: Some("priya") }).is_empty(), "her own AIs work in her branch's structure");
    assert!(guard(&recs, "priya", "client-globex").unwrap().contains("publish it as one"));
    assert!(guard(&recs, "priya", "acme-base").is_none() && guard(&recs, "sam", "client-globex").is_none());
    // an empty record goes
    change(&recs, "priya", "Priya", |r| {
        r.spaces.clear();
        r.moves.clear();
        Ok(())
    })
    .unwrap();
    assert!(recs.list("").unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_app_persons_long_branch_id_still_names_a_workspace_file() {
    let host = crate::branch::host_draft_id("maya at example.com with a rather long name indeed", "acme-sign-in");
    let n = name_of(&host);
    assert!(records::ok_name(&n) && n.starts_with("branch-h"), "{}", n);
    assert_eq!(name_of("priya"), "branch-priya.json");
    let root = folder("host");
    let recs = Folder::new(&root);
    change(&recs, &host, "Maya", |r| {
        r.spaces.push(NewSpace { id: "maya-space".into(), name: "maya-space".into(), open: vec![], live: false });
        Ok(())
    })
    .unwrap();
    assert_eq!(load(&recs, &host).unwrap().unwrap().0.draft, host, "found again by its id");
    assert_eq!(all(&recs).len(), 1);
    assert!(std::fs::read_dir(root.join(".lorefile")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy() == format!("workspace-{}", n)));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn who_may_accept_a_branch_and_its_headline() {
    let r = priyas();
    let editor = |_: &str| Some(Role::Editor);
    let reader_in_one = |id: &str| Some(if id == "globex-eu" { Role::Reader } else { Role::Editor });
    assert!(publish::may_accept(&r, false, &editor));
    assert!(!publish::may_accept(&r, false, &reader_in_one), "an Editor or Owner in every space it touches");
    let mut m = r.clone();
    m.merges.push(Merge { from: "client-globex-eu".into(), into: "client-globex".into(), ..Default::default() });
    assert!(!publish::may_accept(&m, false, &editor) && publish::may_accept(&m, true, &editor), "a merge needs the workspace's owner");
    assert_eq!(card::headline(&r, &[("client-globex".into(), "client-globex".into(), "Globex US".into())]), "Priya: new space globex-eu, 1 definition moved from client-globex, client-globex renamed Globex US");
    assert_eq!(card::headline_short(&m), "new globex-eu · 1 move · 1 merge");
    assert_eq!(r.touched(), vec!["globex-eu".to_string(), "client-globex".to_string()]);
}

#[test]
fn the_record_refuses_what_it_does_not_know() {
    let root = folder("strict");
    let recs = Folder::new(&root);
    recs.write("branch-priya.json", "{\"version\":1,\"draft\":\"priya\",\"person\":\"Priya\",\"began\":\"x\",\"archive_everything\":true}", None).unwrap();
    assert!(load(&recs, "priya").is_err(), "a key this Lorefile doesn't know makes it unreadable");
    let v = recs.read("branch-priya.json").unwrap().unwrap().1;
    recs.write("branch-priya.json", "{\"version\":2,\"draft\":\"priya\",\"person\":\"Priya\",\"began\":\"x\"}", Some(&v)).unwrap();
    assert!(load(&recs, "priya").unwrap_err().contains("version 2"));
    let _ = std::fs::remove_dir_all(&root);
}
