//! The PR #27 security review's S7: N unclosed `[` cost the parser N² before it gave up, so a 39 KB
//! proposal held the server for 38 s. A file whose brackets nest past 64 is refused in one sentence
//! before any parser reads it. Every space here is made up. No test starts a server.

#[path = "review27_migrate_helpers.rs"]
mod helpers;

use helpers::*;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------------
// S7. Brackets nested deep
// ---------------------------------------------------------------------------------------------

#[test]
fn s7_brackets_nested_past_64_are_refused_before_the_parser_reads_them() {
    let d = Dir::new("deep");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    // 40,000 unclosed `[`: 0.4.0 spent seconds on each read of it before "recursion limit exceeded"
    d.write("types/thing.yaml", &format!("entity: Thing\ndescription: A thing.\nproperties:\n  thing_id: {{ type: string, key: true }}\nextra:\n  k: {}\n", "[".repeat(40_000)));
    d.write("types/fine.yaml", &format!("entity: Fine\ndescription: Nested, but not deep.\nproperties:\n  fine_id: {{ type: string, key: true }}\nextra:\n  k: {}1{}\n", "[".repeat(60), "]".repeat(60)));
    let t = Instant::now();
    let es = errors(&d.0);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert_eq!(es.iter().filter(|e| e.contains("types/thing.yaml nests lists or maps in brackets ([ ], { }) more than 64 deep, so Lorefile did not read it: write it flatter.")).count(), 1, "{:?}", es);
    assert!(!es.iter().any(|e| e.contains("types/fine.yaml")), "60 levels are read: {:?}", es);
    // a format 4 space: refused by the move as well, with nothing written
    let f4 = Dir::new("deep4");
    f4.write("ontology.yaml", "name: shop\nformat: 4\n");
    f4.write("types/thing.yaml", &format!("type: Thing\ndescription: A thing.\nproperties:\n  thing_id: {{ type: string, key: true }}\n  tags: {{ type: string, values: {} }}\n", "[".repeat(40_000)));
    let before = snapshot(&f4.0);
    let t = Instant::now();
    let (code, out, err) = migrate(&f4.0, &[]);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert_eq!(code, 1, "{}{}", out, err);
    assert!(err.contains("more than 64 deep"), "{}", err);
    assert_eq!(snapshot(&f4.0), before);
    // and trust.yaml, which Lorefile writes, is never parsed when it is that deep
    let tr = Dir::new("deeptrust");
    tr.write("ontology.yaml", "name: shop\nformat: 5\n");
    tr.write("trust.yaml", &format!("trust: {}\n", "{a: ".repeat(40_000)));
    let t = Instant::now();
    let es = errors(&tr.0);
    assert!(t.elapsed() < Duration::from_secs(10), "took {:?}", t.elapsed());
    assert!(es.iter().any(|e| e.contains("trust.yaml nests lists or maps in brackets")), "{:?}", es);
}
