//! Settled suggestions kept out of the way (0.4.24): every screen reads the same, and what waits is read alone.

use super::*;
use crate::proposals::{get, list, list_whole, lookup, mark_taken_back, reopen, waiting, waiting_count, write_new};

/// A space's folder with Lorefile's own folder made as Lorefile makes it (with the line that keeps git out).
fn space(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lorefile-settled-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    crate::spaces::lorefile_dir(&root).unwrap();
    std::fs::create_dir_all(root.join(".lorefile/proposals")).unwrap();
    root
}

/// Acme's glossary grew one word at a time: the i-th suggestion added `bay i`, with the files' texts before and after.
fn card(i: usize, status: &str) -> Proposal {
    let before = format!("terms:\n{}", (0..i).map(|n| format!("  - term: bay {}\n    means: Gate\n", n)).collect::<String>());
    let after = format!("{}  - term: bay {}\n    means: Gate\n", before, i);
    let decided = status != "pending";
    Proposal {
        id: format!("p-20261201-1000{:02}-{}", i % 60, i),
        file: "glossary.yaml".into(),
        content: after.clone(),
        before: before.clone(),
        files: vec![ProposedFile { file: "glossary.yaml".into(), content: after, before, summary: format!("added word bay {}", i) }],
        reason: "the ops lead said so".into(),
        via: "agent via MCP (token \"globex\", made 1 Dec)".into(),
        created_at: format!("2026-12-01T10:{:02}:{:02}Z", i / 60, i % 60),
        status: status.into(),
        ok: true,
        kind: "term".into(),
        name: format!("bay {}", i),
        summary: format!("added word bay {}", i),
        resolved_at: if decided { format!("2026-12-02T09:{:02}:{:02}Z", i / 60, i % 60) } else { String::new() },
        accepted_by: (status == "accepted").then(|| "Priya Shah via page".to_string()),
        decided_by: (status == "set_aside").then(|| "Sam Lee via page".to_string()),
        why: (status == "set_aside").then(|| "we call it a dock".to_string()),
        replaced_by: (status == "replaced").then(|| format!("p-20261201-100000-{}", i + 1000)),
        commit: (status == "accepted").then(|| format!("{:07x}", 0xabc0000 + i)),
        replay: Some(crate::proposals::Replay::Ops { ops: vec![serde_json::json!({ "op": "add_term", "term": format!("bay {}", i) })] }),
        ..Default::default()
    }
}

/// 55 decided (accepted, set aside, replaced) and 5 waiting, as a space keeps them before 0.4.24: a card each.
fn filled(tag: &str) -> PathBuf {
    let root = space(tag);
    for i in 0..60 {
        let status = match i % 12 {
            0 => "pending",
            1 => "set_aside",
            2 => "replaced",
            _ => "accepted",
        };
        write_new(&root, &mut card(i, status)).unwrap();
    }
    root
}

fn loose_files(root: &Path) -> usize {
    std::fs::read_dir(root.join(".lorefile/proposals")).map(|d| d.count()).unwrap_or(0)
}

/// What a list shows of each: who, when, what, and what became of it.
fn shown(all: &[Proposal]) -> Vec<String> {
    all.iter().map(|p| format!("{} {} {} | {} | {} | {:?} {:?} {:?} {:?} | {}", p.id, p.status, p.created_at, p.summary, p.state_words(), p.accepted_by, p.decided_by, p.why, p.commit, p.parts().iter().map(|(f, _, _)| f.as_str()).collect::<Vec<_>>().join(","))).collect()
}

#[test]
fn decided_suggestions_move_out_of_the_way_and_every_list_reads_the_same() {
    let root = filled("move");
    let before = list(&root);
    let whole_before: Vec<Proposal> = before.iter().map(|p| get(&root, &p.id).unwrap()).collect();
    assert_eq!(before.len(), 60);
    // reading what waits moves the decided ones, all 55, into one piece
    let w = waiting(&root);
    assert_eq!(w.len(), 5);
    assert!(w.iter().all(|p| p.status == "pending" && !p.slim && !p.content.is_empty()), "what waits is read whole");
    assert_eq!(loose_files(&root), 5, "only what waits is left in proposals/");
    let index = std::fs::read_to_string(root.join(".lorefile/settled/index.jsonl")).unwrap();
    assert_eq!(index.lines().count(), 55);
    let pieces: Vec<String> = std::fs::read_dir(root.join(".lorefile/settled")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != INDEX).collect();
    assert_eq!(pieces.len(), 1, "{:?}", pieces);
    assert!(piece_ok(pieces[0].trim_end_matches(".jsonl")), "{:?}", pieces);
    assert!(!index.contains("terms:"), "the index holds no file's text");
    // every list says the same of each, in the same order
    let after = list(&root);
    assert_eq!(shown(&after), shown(&before));
    assert!(after.iter().filter(|p| p.status != "pending").all(|p| p.slim && p.content.is_empty() && p.before.is_empty() && p.files.iter().all(|f| f.content.is_empty())));
    // and each one's own page reads it whole, as before
    for p in &whole_before {
        let again = get(&root, &p.id).unwrap();
        assert_eq!(serde_json::to_value(&again).unwrap(), serde_json::to_value(p).unwrap(), "{}", p.id);
        assert!(!again.slim);
        assert_eq!(serde_json::to_value(lookup(&root, &p.id).unwrap().unwrap()).unwrap(), serde_json::to_value(p).unwrap());
    }
    assert!(get(&root, "p-20261201-100000-99999").is_none() && matches!(lookup(&root, "p-20261201-100000-99999"), Ok(None)), "none that never was");
    // Sync reads them all whole
    let whole = list_whole(&root).unwrap();
    assert_eq!(whole.len(), 60);
    assert!(whole.iter().all(|p| !p.slim && !p.content.is_empty() && p.replay.is_some()));
    assert_eq!(waiting_count(&root), 5);
    // a new one goes on counting, and never takes a settled one's id
    assert_eq!(crate::proposals::count(&root).unwrap(), 60);
    let mut next = Proposal { id: "p-20261201-100001-1".into(), file: "glossary.yaml".into(), content: "x".into(), created_at: crate::proposals::now(), status: "pending".into(), ok: true, ..Default::default() };
    write_new(&root, &mut next).unwrap();
    assert_eq!(next.id, "p-20261201-100001-1-2", "p-20261201-100001-1 is settled");
    // what a list marks as slim is never written
    assert!(!serde_json::to_string(&after[1]).unwrap().contains("\"slim\""));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_card_written_again_after_it_moved_counts_over_its_old_line() {
    let root = filled("again");
    waiting(&root);
    assert_eq!(loose_files(&root), 5);
    // Look again on a set-aside one, Take it back on an accepted one: each waits again, in proposals/
    let set_aside = card(1, "set_aside").id;
    let accepted = card(3, "accepted").id;
    reopen(&root, &set_aside, "Priya Shah via page").unwrap();
    mark_taken_back(&root, &accepted, "Priya Shah via page").unwrap();
    let w: Vec<String> = waiting(&root).into_iter().map(|p| p.id).collect();
    assert!(w.contains(&set_aside) && w.contains(&accepted) && w.len() == 7, "{:?}", w);
    let all = list(&root);
    assert_eq!(all.len(), 60, "each once");
    assert_eq!(all.iter().find(|p| p.id == set_aside).unwrap().status, "pending");
    assert!(!all.iter().find(|p| p.id == accepted).unwrap().slim, "the card in proposals/ counts");
    assert_eq!(get(&root, &accepted).unwrap().status, "pending");
    // decided again, with 50 more: they move again, and the index has the newer one
    crate::proposals::set_aside(&root, &set_aside, "Sam Lee via page", "still a dock").unwrap();
    for i in 100..150 {
        write_new(&root, &mut card(i, "accepted")).unwrap();
    }
    waiting(&root);
    assert_eq!(loose_files(&root), 6, "the five that waited, and the one taken back");
    let index = std::fs::read_to_string(root.join(".lorefile/settled/index.jsonl")).unwrap();
    assert_eq!(index.lines().count(), 105, "each card once");
    let p = get(&root, &set_aside).unwrap();
    assert_eq!((p.status.as_str(), p.why.as_deref()), ("set_aside", Some("still a dock")));
    assert_eq!(list(&root).iter().find(|p| p.id == set_aside).unwrap().why.as_deref(), Some("still a dock"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn nothing_moves_where_it_must_not() {
    // fewer than 50 decided: they stay
    let root = space("few");
    for i in 0..49 {
        write_new(&root, &mut card(i, "accepted")).unwrap();
    }
    assert!(waiting(&root).is_empty());
    assert_eq!(loose_files(&root), 49);
    assert!(!root.join(".lorefile/settled").exists());
    let _ = std::fs::remove_dir_all(&root);
    // a .lorefile git may see: nothing moves where a commit would show it
    let root = filled("git-sees");
    std::fs::write(root.join(".lorefile/.gitignore"), "# kept\n!proposals/\n").unwrap();
    waiting(&root);
    assert_eq!(loose_files(&root), 60);
    let _ = std::fs::remove_dir_all(&root);
    // a bucket's working copy, read outside a save: the save moves them, never a read
    let root = filled("copy");
    std::fs::create_dir_all(root.join(".lorefile/bucket")).unwrap();
    std::fs::write(root.join(".lorefile/bucket/known.json"), "{}").unwrap();
    assert_eq!(waiting(&root).len(), 5);
    assert_eq!(list(&root).len(), 60);
    assert_eq!(loose_files(&root), 60);
    // while somebody decides: later
    std::fs::remove_file(root.join(".lorefile/bucket/known.json")).unwrap();
    let held = crate::edit::SpaceLock::take(&root, crate::edit::DECIDE_LOCK).unwrap();
    waiting(&root);
    assert_eq!(loose_files(&root), 60);
    drop(held);
    waiting(&root);
    assert_eq!(loose_files(&root), 5);
    let _ = std::fs::remove_dir_all(&root);
}

/// This process remembers which cards in proposals/ were decided, so what waits is read alone; a card written again
/// is read again.
#[test]
fn what_waits_is_read_alone_and_a_card_written_again_is_read_again() {
    let root = space("remembered");
    for i in 0..10 {
        write_new(&root, &mut card(i, if i < 2 { "pending" } else { "accepted" })).unwrap();
    }
    // a second old, as a card that waited a while is
    let old = SystemTime::now() - Duration::from_secs(3600);
    for e in std::fs::read_dir(root.join(".lorefile/proposals")).unwrap().flatten() {
        std::fs::File::options().write(true).open(e.path()).unwrap().set_modified(old).unwrap();
    }
    assert_eq!(waiting(&root).len(), 2);
    let known = SEEN.lock().unwrap().get(&root).cloned().unwrap();
    assert_eq!(known.len(), 10);
    assert_eq!(known.values().filter(|s| !s.waits).count(), 8);
    // a decided one is not read again: one that no longer reads would still count as decided
    let third = card(3, "accepted").id;
    let path = root.join(format!(".lorefile/proposals/{}.json", third));
    let len = std::fs::metadata(&path).unwrap().len() as usize;
    std::fs::write(&path, " ".repeat(len)).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
    assert_eq!(waiting(&root).len(), 2);
    assert_eq!(waiting_count(&root), 2);
    // written again (Take it back): read again, and it waits
    std::fs::write(&path, serde_json::to_string_pretty(&card(3, "pending")).unwrap()).unwrap();
    assert_eq!(waiting(&root).len(), 3);
    assert_eq!(waiting_count(&root), 3);
    let _ = std::fs::remove_dir_all(&root);
}

/// A folder's store (#72) lists and reads what moved, and gives no new one a settled one's id.
#[test]
fn a_folders_store_reads_what_moved() {
    let root = filled("store");
    waiting(&root);
    assert_eq!(loose_files(&root), 5);
    let texts = crate::store::folder::proposals(&root).unwrap();
    assert_eq!(texts.len(), 60);
    let ids: HashSet<String> = texts.iter().map(|t| serde_json::from_str::<Proposal>(t).unwrap().id).collect();
    assert_eq!(ids.len(), 60);
    let one = card(5, "accepted");
    let text = crate::store::folder::proposal(&root, &one.id).unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Proposal>(&text).unwrap().content, one.content);
    assert!(matches!(crate::store::folder::put_proposal(&root, &one.id, "{}", true), Err(crate::Error::Conflict { .. })));
    let _ = std::fs::remove_dir_all(&root);
}

/// A line of the index that doesn't read stays as it was when the index is written again, and a piece that is
/// gone is said as damaged, never as "there is none".
#[test]
fn a_damaged_index_or_a_lost_piece_is_said() {
    let root = filled("damaged");
    waiting(&root);
    let index = root.join(".lorefile/settled/index.jsonl");
    let mut text = std::fs::read_to_string(&index).unwrap();
    text.push_str("{not a line\n");
    std::fs::write(&index, &text).unwrap();
    for i in 200..250 {
        write_new(&root, &mut card(i, "accepted")).unwrap();
    }
    waiting(&root);
    let now = std::fs::read_to_string(&index).unwrap();
    assert!(now.contains("{not a line") && now.lines().count() == 106, "{}", now.lines().count());
    // a piece that went away
    let gone = card(4, "accepted").id;
    for e in std::fs::read_dir(root.join(".lorefile/settled")).unwrap().flatten() {
        if std::fs::read_to_string(e.path()).unwrap().lines().any(|l| l.starts_with(&format!("{{\"id\":\"{}\",", gone))) && e.file_name() != INDEX {
            std::fs::remove_file(e.path()).unwrap();
        }
    }
    assert!(matches!(lookup(&root, &gone), Err(Unread::Damaged(_))));
    assert!(get(&root, &gone).is_none());
    assert!(list(&root).iter().any(|p| p.id == gone), "the list still names it");
    assert!(list_whole(&root).is_err(), "Sync says it can't read it");
    let _ = std::fs::remove_dir_all(&root);
}

/// A backlog bigger than one call moves (0.4.24's review): a piece at a time, at most `SWEEP_PIECES` a call, each
/// piece named by the index before its cards leave, and the rest on a later call. Every list reads the same
/// throughout, and nothing is left that no index names.
#[test]
fn a_big_backlog_moves_a_few_pieces_at_a_time() {
    let root = space("backlog");
    let total = SWEEP_PIECES * PIECE_CARDS + 250;
    let light = |i: usize, status: &str| Proposal {
        id: format!("p-20261201-090000-{}", i),
        file: "glossary.yaml".into(),
        content: format!("terms:\n  - term: dock {}\n", i),
        reason: "the ops lead said so".into(),
        created_at: format!("2026-12-01T{:02}:{:02}:{:02}Z", i / 3600, (i / 60) % 60, i % 60),
        status: status.into(),
        ok: true,
        kind: "term".into(),
        summary: format!("added word dock {}", i),
        accepted_by: (status == "accepted").then(|| "Priya Shah via page".to_string()),
        ..Default::default()
    };
    for i in 0..total {
        let p = light(i, if i % 500 == 0 { "pending" } else { "accepted" });
        std::fs::write(root.join(format!(".lorefile/proposals/{}.json", p.id)), serde_json::to_string(&p).unwrap()).unwrap();
    }
    let waits = total.div_ceil(500);
    let before = shown(&list_now(&root));
    // the first call moves ten pieces of 200, and the index names each of them
    let moved = tidy(&root);
    assert_eq!(moved, SWEEP_PIECES * PIECE_CARDS);
    let named: HashSet<String> = std::fs::read_to_string(root.join(".lorefile/settled/index.jsonl")).unwrap().lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["piece"].as_str().unwrap().to_string()).collect();
    let pieces: HashSet<String> = std::fs::read_dir(root.join(".lorefile/settled")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != INDEX).map(|n| n.trim_end_matches(".jsonl").to_string()).collect();
    assert_eq!((pieces.len(), &pieces), (SWEEP_PIECES, &named), "every piece written is named by the index");
    assert_eq!(loose_files(&root), total - moved);
    assert_eq!(shown(&list_now(&root)), before, "every list reads the same halfway");
    // the next call moves the rest
    tidy(&root);
    assert_eq!(loose_files(&root), waits);
    assert_eq!(shown(&list_now(&root)), before);
    assert_eq!(waiting(&root).len(), waits);
    let _ = std::fs::remove_dir_all(&root);
}

/// `list`, read without moving anything first (the test's own calls to `tidy` do the moving).
fn list_now(root: &Path) -> Vec<Proposal> {
    let mut out: Vec<Proposal> = loose(root, Want::All).cards.into_iter().map(|(_, _, p)| p).collect();
    let ids: HashSet<String> = out.iter().map(|p| p.id.clone()).collect();
    out.extend(slims(root).into_iter().filter(|p| !ids.contains(&p.id)));
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    out
}
