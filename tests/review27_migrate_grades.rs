//! The PR #27 engineer review's E5: a grade is lost when a source has a setting named `private`,
//! `retired`, `iri` or `extra`, which format 5 renames `x_<name>` (spec E3). Every space here is
//! made up. No test starts a server.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "review27_migrate_helpers.rs"]
mod helpers;

use helpers::*;

// ---------------------------------------------------------------------------------------------
// E5. A grade over a source setting the move renames
// ---------------------------------------------------------------------------------------------

/// A format 4 space whose source holds settings named like format 5 keys, and the grade 0.3.6
/// wrote for the entity bound to it (`lorefile trust accept --all` on 0.3.6, file as it wrote it).
fn graded_source(d: &Dir) {
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("sources/files.yaml", "connection: files\nkind: csv\npath: data\nextra: 3\nprivate: yes\n");
    d.write("types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number }\nsource: { connection: files, table: orders }\n");
    d.write("data/orders.csv", "order_id,amount\no1,10\n");
    d.write("trust.yaml", "# trust.yaml · who stands behind what in this space.\n# Written by Lorefile when a person accepts or checks something. Not edited by hand; agents cannot change it.\ntrust:\n  bindings:\n    Order: { grade: accepted, by: \"person via CLI\", at: \"2026-12-03\", of: \"7d3d30dcdc94\" }\n");
}

#[test]
fn e5_a_source_setting_the_move_renames_keeps_the_grade_of_what_reads_it() {
    let d = Dir::new("grade");
    graded_source(&d);
    // read in memory, the binding is fingerprinted as format 4 named its source's settings
    assert!(coded(&d.0, "W113").is_empty(), "{:?}", coded(&d.0, "W113"));
    let (_, trust, _) = run(&d.0, &["trust"]);
    assert!(!trust.contains("changed since"), "{}", trust);
    let (code, dry, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0, "{}", dry);
    assert!(dry.contains("1 fingerprint written again, same grades.") && !dry.contains("already did not match"), "{}", dry);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(d.read("sources/files.yaml").contains("x_extra: 3") && d.read("sources/files.yaml").contains("x_private: yes"), "{}", d.read("sources/files.yaml"));
    assert!(coded(&d.0, "W113").is_empty(), "the grade still matches after the move: {:?}", coded(&d.0, "W113"));
    let (_, trust, _) = run(&d.0, &["trust"]);
    assert!(trust.contains("accepted (1)") && !trust.contains("changed since"), "{}", trust);
}
