//! The PR #27 reviews' findings on the approvals' words (0.4.0, format 5): a format 4 space read in
//! memory answers `requires_approval_from: Nobody` exactly as 0.3.x did, and a format 5 file that
//! says `none`, `n/a` or `no one` is told to write `nobody` (E7). Every space here is made up. No
//! test starts a server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "review27_migrate_helpers.rs"]
mod helpers;

use helpers::*;

// ---------------------------------------------------------------------------------------------
// E7. `Nobody`, and the words for no one that aren't the kept word
// ---------------------------------------------------------------------------------------------

#[test]
fn e7_nobody_answers_as_0_3_x_did_in_a_format_4_space() {
    let d = Dir::new("nobody");
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("types/order.yaml", ORDER4);
    d.write("actions/tag.yaml", "action: tag_order\ndescription: Tag it.\ninputs: { order: Order }\nrequires_approval_from: Nobody\n");
    d.write("actions/more.yaml", "actions:\n  - { action: note_order, description: Note it., inputs: { order: Order }, requires_approval_from: NOBODY }\n");
    // format 4, read in memory: exactly as 0.3.6 answered (its check, its line, describe, summary)
    let j = json(&d.0, &["check", "tag_order", O]);
    assert_eq!((j["verdict"].as_str(), j["requires_approval_from"].as_str()), (Some("pass"), Some("Nobody")), "{}", j);
    let (_, t, _) = run(&d.0, &["check", "tag_order", O]);
    assert!(t.contains("approval: Nobody\n"), "{}", t);
    assert_eq!(json(&d.0, &["describe", "tag_order"])["requires_approval_from"], "Nobody");
    let (_, s, _) = run(&d.0, &["summary"]);
    assert!(s.contains("Tag it. Approval: Nobody."), "{}", s);
    assert_eq!(json(&d.0, &["check", "note_order", O])["requires_approval_from"], "NOBODY");
}

#[test]
fn e7_none_n_a_and_no_one_are_w160_in_a_format_5_file() {
    let d = Dir::new("noone");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    d.write("types/order.yaml", &ORDER4.replace("type: Order", "entity: Order"));
    d.write("actions/all.yaml", "actions:\n  - { action: a, description: A., inputs: { order: Order }, approvals: [{ by: none }] }\n  - { action: b, description: B., inputs: { order: Order }, approvals: [{ by: N/A }] }\n  - { action: c, description: C., inputs: { order: Order }, approvals: [{ by: no one }] }\n  - { action: d, description: D., inputs: { order: Order }, approvals: [{ by: nobody }] }\n");
    let w = coded(&d.0, "W160");
    assert_eq!(w.len(), 3, "{:?}", w);
    for (action, word) in [("a", "none"), ("b", "N/A"), ("c", "no one")] {
        assert!(w.contains(&format!("`by` on {} says `{}`, which reads as someone's name, so the check would name `{}` as the approver. Write `nobody` if no one approves.", action, word, word)), "{:?}", w);
    }
}

/// N7 through the CLI: when every entry has a `when` and none holds, `lorefile check` says so on its
/// approval line instead of printing none (spec A3).
#[test]
fn n7_the_cli_check_says_none_of_the_entries_applies() {
    let d = Dir::new("n7-cli");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    d.write("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    d.write("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs:\n  order: Order\n  amount: number\napprovals:\n  - when: amount > 500\n    by: Owner\n  - when: amount > 50\n    by: Store manager\n");
    let (_, out, err) = run(&d.0, &["check", "refund_order", r#"order={"order_id":"o1"}"#, "amount=5"]);
    assert!(out.contains("approval: nobody (none of 2 entries applies)"), "{}{}", out, err);
}
