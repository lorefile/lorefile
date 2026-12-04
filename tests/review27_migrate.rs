//! The PR #27 reviews' findings on `lorefile migrate` (0.4.0, format 5): a move that stops half way
//! (E3), the real run saying what the dry run said (E4), drafts (E6), `Nobody` written as the kept
//! word (E7), going down (E8), a W165 space (O3, N5), uncommitted edits (N3) and the dry run's
//! words (N4). Each test is named after its finding. Every space here is made up. No test starts a
//! server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "review27_migrate_helpers.rs"]
mod helpers;

use helpers::*;
use std::fs;
use std::path::PathBuf;

// ---------------------------------------------------------------------------------------------
// E3. A move that stops half way
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn e3_a_move_that_stops_half_way_puts_back_what_it_wrote_and_can_run_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new("half");
    shop4(&d);
    let before = snapshot(&d.0);
    // a file the move must write, that can't be written (a locked file, a full disk)
    let locked = d.0.join("types/line.yaml");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    if fs::OpenOptions::new().write(true).open(&locked).is_ok() {
        return; // run as a user every file is open to: nothing here can fail to be written
    }
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("writing types/line.yaml") && err.contains("Nothing was moved: the 1 file already written was put back as it was."), "{}", err);
    assert_eq!(snapshot(&d.0), before, "every file is as it was, ontology.yaml still format 4");
    assert!(coded(&d.0, "W157").len() == 1 && errors(&d.0).is_empty(), "the space still reads as format 4: {:?}", errors(&d.0));
    // once the file can be written, the same move goes through
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(d.read("ontology.yaml").contains("format: 5") && d.read("types/line.yaml").starts_with("entity: Line"));
    assert!(errors(&d.0).is_empty(), "{:?}", errors(&d.0));
    let (_, again, _) = migrate(&d.0, &[]);
    assert!(again.contains("Already format 5"), "{}", again);
}

#[test]
fn e3_a_space_a_move_left_half_way_is_refused_in_words_and_finished_as_they_say() {
    // what 0.4.0 left when a write failed after ontology.yaml: format 5 over a file in format 4's spelling
    let d = Dir::new("halfleft");
    d.write("ontology.yaml", "name: shop\nformat: 5\nareas:\n  - name: Orders\n    entities: [Order, Line]\n");
    d.write("types/order.yaml", "entity: Order\ndescription: One order.\narea: Orders\nproperties:\n  order_id: { type: string, key: true }\n");
    d.write("types/line.yaml", "type: Line\ndescription: One line.\ndomain: Orders\nproperties:\n  line_id: { type: string, key: true }\n");
    let before = snapshot(&d.0);
    for args in [&["--dry-run"][..], &[][..]] {
        let (code, out, err) = migrate(&d.0, args);
        assert_eq!(code, 1, "{:?}: {}{}", args, out, err);
        assert!(!out.contains("Already format 5") && !out.contains("already format 5"), "{}", out);
        assert!(err.contains("says format 5, but 1 file still uses format 4's spelling (E039: types/line.yaml)") && err.contains("write `format: 4` back in ontology.yaml and run `lorefile migrate` again"), "{}", err);
    }
    assert_eq!(snapshot(&d.0), before, "nothing written");
    // doing as it says finishes the move
    d.write("ontology.yaml", "name: shop\nformat: 4\nareas:\n  - name: Orders\n    entities: [Order, Line]\n");
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(errors(&d.0).is_empty(), "{:?}", errors(&d.0));
    assert!(d.read("types/line.yaml").starts_with("entity: Line"), "{}", d.read("types/line.yaml"));
}

// ---------------------------------------------------------------------------------------------
// E4. The real run says what the dry run said
// ---------------------------------------------------------------------------------------------

#[test]
fn e4_the_move_lists_what_wants_you_and_the_checks_that_may_answer_differently() {
    let d = Dir::new("after");
    shop4(&d);
    d.write("logic/report.yaml", "function: send_report_email\ndescription: Sends the report.\nmay_be_called_by: [reporting-agent]\n");
    d.write("actions/send.yaml", "action: send_report\ndescription: Send the monthly report.\ninputs: { order: Order }\ndoes: send_report_email\n");
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    assert!(dry.contains("Checks that may answer differently") && dry.contains("send_report"), "{}", dry);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.starts_with("Moved shop to format 5:"), "{}", out);
    // the same two sections the dry run printed, after the line that says what was done
    for section in ["Wants you afterwards", "Checks that may answer differently"] {
        let dry_part = &dry[dry.find(section).unwrap()..];
        let first_lines: Vec<&str> = dry_part.lines().take_while(|l| !l.trim().is_empty()).collect();
        for l in first_lines {
            assert!(out.contains(l), "the move does not repeat `{}`:\n{}", l, out);
        }
    }
    assert!(out.contains("W160  refund_order: `by` reads as a sentence"), "{}", out);
}

// ---------------------------------------------------------------------------------------------
// E6. Drafts
// ---------------------------------------------------------------------------------------------

#[test]
fn e6_a_draft_is_counted_and_stops_the_move_unless_left() {
    if !has_git() {
        return;
    }
    let d = Dir::new("draft");
    shop4(&d);
    history(&d);
    // a person's unpublished edit, on their own branch, as the page keeps it
    git(&d.0, &["checkout", "-q", "-b", "drafts/vinay"]);
    d.write("types/line.yaml", "type: Line\ndescription: One line of an order.\ndomain: Orders\nproperties:\n  line_id: { type: string, key: true, description: The id. }\n");
    git(&d.0, &["commit", "-q", "-a", "--author", "Vinay via page <vinay@localhost>", "-m", "a draft"]);
    git(&d.0, &["checkout", "-q", "main"]);
    let before = snapshot(&d.0);
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    assert!(dry.contains("Waiting") && dry.contains("1 draft") && dry.contains("drafts/vinay (Vinay via page)") && dry.contains("can't be published after the move"), "{}", dry);
    assert!(dry.contains("Run without --dry-run once the lines above are dealt with"), "{}", dry);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("1 draft (drafts/vinay (Vinay via page)) waits for a person, written in format 4's spelling: publish or discard it first, or pass --leave-waiting."), "{}", err);
    assert_eq!(snapshot(&d.0), before, "nothing written");
    let (code, out, err) = migrate(&d.0, &["--leave-waiting"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("1 draft left as it was (drafts/vinay (Vinay via page)): written in format 4's spelling, it can't be published now; discard it and make the change again."), "{}", out);
    assert_eq!(git(&d.0, &["log", "--format=%s", "-1"]), "Migrate to format 5");
}

// ---------------------------------------------------------------------------------------------
// E7. `Nobody`, written as the kept word
// ---------------------------------------------------------------------------------------------

#[test]
fn e7_nobody_moves_as_the_kept_word_and_then_no_one_approves() {
    let d = Dir::new("nobody");
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("types/order.yaml", ORDER4);
    d.write("actions/tag.yaml", "action: tag_order\ndescription: Tag it.\ninputs: { order: Order }\nrequires_approval_from: Nobody\n");
    d.write("actions/more.yaml", "actions:\n  - { action: note_order, description: Note it., inputs: { order: Order }, requires_approval_from: NOBODY }\n");
    assert_eq!(json(&d.0, &["check", "tag_order", O])["requires_approval_from"], "Nobody", "format 4 answers as 0.3.x did");
    // the dry run says what the move writes: the kept word
    let (_, dry, _) = migrate(&d.0, &["--dry-run", "--all"]);
    assert!(dry.contains("requires_approval_from: Nobody\n   -> approvals:\n        - by: nobody\n"), "{}", dry);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert_eq!(d.read("actions/tag.yaml"), "action: tag_order\ndescription: Tag it.\ninputs: { order: Order }\napprovals:\n  - by: nobody\n");
    assert_eq!(d.read("actions/more.yaml"), "actions:\n  - { action: note_order, description: Note it., inputs: { order: Order }, approvals: [{ by: nobody }] }\n");
    // format 5: `nobody` is the kept word, so no one approves, and the check names no one
    for action in ["tag_order", "note_order"] {
        let j = json(&d.0, &["check", action, O]);
        assert_eq!((j["verdict"].as_str(), j["requires_approval_from"].as_str()), (Some("pass"), Some("")), "{}", j);
        assert_eq!(j["approval"]["by"], serde_json::json!([]), "{}", j);
        let (_, t, _) = run(&d.0, &["check", action, O]);
        assert!(!t.contains("approval:"), "{}", t);
    }
    assert!(errors(&d.0).is_empty() && coded(&d.0, "W160").is_empty(), "{:?}", diagnostics(&d.0));
}

#[test]
fn e7_the_dry_run_lists_none_as_w160_before_the_move() {
    // a format 4 space is told what W160 will say once it is moved
    let d = Dir::new("noone");
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("types/order.yaml", ORDER4);
    d.write("actions/a.yaml", "action: a\ndescription: A.\ninputs: { order: Order }\nrequires_approval_from: none\n");
    assert!(coded(&d.0, "W160").is_empty(), "format 4 is checked as 0.3.x checked it");
    let (_, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert!(dry.contains("W160  a: `by` says `none`, which reads as someone's name. Write `nobody` if no one approves."), "{}", dry);
}

// ---------------------------------------------------------------------------------------------
// E8. Going down
// ---------------------------------------------------------------------------------------------

#[test]
fn e8_going_down_names_every_format_5_key_the_space_uses() {
    let d = Dir::new("down");
    d.write("ontology.yaml", "name: shop\nformat: 5\npreview: [questions@1]\nareas:\n  - { name: Orders, entities: [Order], iri: \"https://shop.example/orders\" }\n");
    d.write("types/order.yaml", "entity: Order\ndescription: One order.\narea: Orders\nprivate: true\nproperties:\n  order_id: { type: string, key: true }\n  note: { type: string, retired: { since: 2026-11-01 } }\n");
    d.write("actions/tag.yaml", "action: tag_order\ndescription: Tag it.\ninputs: { order: Order }\nextra: { icon: tag }\n");
    d.write("sources/files.yaml", "connection: files\nkind: csv\npath: data\niri: \"https://shop.example/files\"\n");
    d.write("constraints/orders.yaml", "constraints:\n  - { id: OR-1, name: Noted, applies_to: Order, severity: warn, rule: 'filled(order.note)' }\n");
    d.write("trust.yaml", "trust:\n  actions:\n    tag_order: { grade: accepted, by: Sam, at: 2026-12-10, of: 3f9a1c22b0de }\n");
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &["--to", "4", "--dry-run"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.starts_with("Format 4 can't hold what this space uses:"), "{}", out);
    for (what, file) in [
        ("private: true", "types/order.yaml"),
        ("retired:", "types/order.yaml"),
        ("extra:", "actions/tag.yaml"),
        ("preview: [questions@1]", "ontology.yaml"),
        ("iri: on an area", "ontology.yaml"),
        ("iri: on a source", "sources/files.yaml"),
        ("filled() or round() in a rule", "constraints/orders.yaml"),
        ("grades for actions", "trust.yaml"),
    ] {
        assert!(out.lines().any(|l| l.trim_start().starts_with(what) && l.trim_end().ends_with(file)), "`{}` in {}:\n{}", what, file, out);
    }
    assert!(!out.contains("could hold"), "{}", out);
    assert_eq!(snapshot(&d.0), before, "a report only");
    // a format 5 space that uses nothing format 5 added could be held
    let plain = Dir::new("down-plain");
    plain.write("ontology.yaml", "name: shop\nformat: 5\n");
    plain.write("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    let (_, out, _) = migrate(&plain.0, &["--to", "4", "--dry-run"]);
    assert!(out.starts_with("Format 4 could hold what this space says"), "{}", out);
}

// ---------------------------------------------------------------------------------------------
// O3 and N5. A valid 0.3.6 space with W165
// ---------------------------------------------------------------------------------------------

#[test]
fn o3_a_space_with_w165_moves_taking_out_the_key_it_never_read() {
    let d = Dir::new("w165");
    d.write("ontology.yaml", "name: shop\nformat: 4\nparams:\n  region:\n    description: Which region.\n    values: [eu, us]\n    default: eu\n    # kept on purpose\n    unit: a region code\n");
    d.write("sources/shop.yaml", "connection: shop\nkind: csv\npath: data\n");
    d.write("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number }\n  fee: { type: number }\nsource:\n  connection: shop\n  table: orders\n  convert:\n    amount: { divide_by: 100, roundd: 2 }   # cents\n    fee:\n      divide_by: 100\n      places: 2\n");
    assert_eq!(coded(&d.0, "W165").len(), 3, "0.3.6 kept all three with W165: {:?}", coded(&d.0, "W165"));
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    assert!(dry.contains("Keys Lorefile never read, taken out (W165)") && dry.contains("The result compiles: 0 errors"), "{}", dry);
    assert!(dry.contains("types/order.yaml: Order, the conversion of `amount` in its binding: `roundd:` taken out; Lorefile never read it (W165), and format 5 refuses it"), "{}", dry);
    assert!(dry.contains("ontology.yaml: param `region`: `unit:` taken out"), "{}", dry);
    assert!(dry.contains("Run without --dry-run to write it as one commit"), "{}", dry);
    let plan = json(&d.0, &["migrate", "--dry-run"]);
    assert!(plan["files"].as_array().unwrap().iter().all(|f| f["rewritten"] == false), "every line moves as text: {}", plan);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("Wants you afterwards") && out.contains("`roundd:` taken out"), "{}", out);
    assert_eq!(d.read("types/order.yaml"), "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number }\n  fee: { type: number }\nsource:\n  connection: shop\n  table: orders\n  convert:\n    amount: { divide_by: 100 }   # cents\n    fee:\n      divide_by: 100\n");
    assert!(!d.read("ontology.yaml").contains("unit:") && d.read("ontology.yaml").contains("# kept on purpose"), "{}", d.read("ontology.yaml"));
    assert!(errors(&d.0).is_empty() && coded(&d.0, "W165").is_empty(), "{:?}", diagnostics(&d.0));
}

#[test]
fn o3_the_shipped_format_4_fixture_with_w165_moves() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let d = Dir::new("everything");
    for name in ["format4-everything", "format4-base"] {
        if src.join(name).exists() {
            copy_dir(&src.join(name), &d.0.join(name));
        }
    }
    let sp = d.0.join("format4-everything");
    let (code, dry, err) = migrate(&sp, &["--dry-run"]);
    assert_eq!(code, 0, "{}{}", dry, err);
    assert!(dry.contains("param `region`: `unit:` taken out") && !dry.contains("would not compile"), "{}", dry);
    let (code, out, err) = migrate(&sp, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(errors(&sp).is_empty(), "{:?}", errors(&sp));
}

// ---------------------------------------------------------------------------------------------
// N3. Edits never committed
// ---------------------------------------------------------------------------------------------

#[test]
fn n3_edits_never_committed_in_a_file_the_move_changes_stop_it() {
    if !has_git() {
        return;
    }
    let d = Dir::new("dirty");
    shop4(&d);
    history(&d);
    // a hand edit, never committed, in a file the move rewrites
    d.write("types/line.yaml", "type: Line\ndescription: One line, by hand.\ndomain: Orders\nproperties:\n  line_id: { type: string, key: true, description: The id. }\n");
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    assert!(dry.contains("Edits never committed") && dry.contains("  types/line.yaml\n"), "{}", dry);
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("types/line.yaml has edits that were never committed, and the move is one commit that would carry them"), "{}", err);
    assert_eq!(snapshot(&d.0), before, "nothing written");
    assert_eq!(git(&d.0, &["rev-list", "--count", "HEAD"]), "1");
    // committed, the move goes through and Undo takes back only the move
    git(&d.0, &["commit", "-q", "-a", "-m", "by hand"]);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(git(&d.0, &["status", "--porcelain"]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// N4. The dry run's words
// ---------------------------------------------------------------------------------------------

#[test]
fn n4_the_dry_run_says_each_approver_on_one_line_counts_in_words_and_dates_the_backup_here() {
    let d = Dir::new("words");
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("types/order.yaml", ORDER4);
    d.write("actions/all.yaml", "actions:\n  - action: cancel_order\n    description: Cancel.\n    inputs: { order: Order }\n    requires_approval_from: |\n      Store manager\n      or the owner\n  - action: note_order\n    description: Note.\n    inputs: { order: Order }\n    requires_approval_from: ''\n");
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    // a multi-line approver is said on one line, before and after
    assert!(dry.contains("      requires_approval_from: Store manager or the owner\n   -> approvals:\n        - by: Store manager or the owner\n"), "{}", dry);
    // an empty one is taken out, and the dry run says so
    assert!(dry.contains("      requires_approval_from: ''\n   -> taken out: it named no one, and format 5 writes no `approvals:` then\n"), "{}", dry);
    assert!(!dry.contains("- by: \n") && !dry.contains("- by:\n"), "{}", dry);
    // counts in words: never "1 warnings"
    assert!(!dry.contains("1 warnings") && !dry.contains(" 1 errors"), "{}", dry);
    let plan = json(&d.0, &["migrate", "--dry-run"]);
    let warnings = plan["warnings_after"].as_u64().unwrap();
    assert!(dry.contains(&format!("The result compiles: 0 errors, {} {}.", warnings, if warnings == 1 { "warning" } else { "warnings" })), "{}", dry);
    assert!(plan["files"].as_array().unwrap().iter().all(|f| f["rewritten"] == false), "an empty approver is taken out as text: {}", plan);
    // the backup folder is named by the day where the person is
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    let day_after = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert!(out.contains(&format!(".lorefile/migrate-backup/format-4-{}/", day)) || out.contains(&format!(".lorefile/migrate-backup/format-4-{}/", day_after)), "{}", out);
    assert!(d.read("actions/all.yaml").contains("  - action: note_order\n    description: Note.\n    inputs: { order: Order }\n"), "{}", d.read("actions/all.yaml"));
    assert!(!d.read("actions/all.yaml").contains("note_order\n    description: Note.\n    inputs: { order: Order }\n    approvals"), "{}", d.read("actions/all.yaml"));
}
