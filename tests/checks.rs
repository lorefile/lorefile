//! What `check` and `validate` read, end to end with the real binary: a link name two entities
//! declare is read through each action's inputs, a field an entity declares that its CSV has no
//! column for reads as null, and a kind's rule listed in an action's `checks` applies only to rows
//! of that kind. Found drafting the airport example (its areas' NOTES, "Product rough edges").
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-checks-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        let s = Space(dir);
        for (rel, text) in files {
            s.write(rel, text);
        }
        s
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn warned(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

/// One rule's outcome: (id, passed, error).
type Outcome = (String, bool, Option<String>);

/// `check` as (verdict, outcomes, notes).
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (String, Vec<Outcome>, Vec<String>) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    let j = cli(dir, &args);
    let results = j["results"].as_array().unwrap().iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["passed"].as_bool().unwrap(), r["error"].as_str().map(|e| e.to_string()))).collect();
    let notes = j["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
    (j["verdict"].as_str().unwrap().to_string(), results, notes)
}

const BASE: &[(&str, &str)] = &[
    ("ontology.yaml", "name: offloads\nversion: 0.1.0\nformat: 5\n"),
    ("sources/ops.yaml", "connection: ops\nkind: csv\ndescription: The sample rows.\n"),
    ("types/flight.yaml", "entity: Flight\ndescription: A flight.\nproperties:\n  flight_id: { type: string, key: true, description: The id. }\n  remarks: { type: string, description: A note. }\n  gate_status: { type: string, description: Added by another area; flights.csv has no such column yet. }\nsource: { connection: ops, table: flights, key: flight_id }\n"),
    ("data/flights.csv", "flight_id,remarks\nXD010,\nXD011,late\n"),
];

#[test]
fn a_link_name_two_entities_declare_is_read_through_each_actions_inputs() {
    // Passengers and Cargo each have an `offloaded_from`; Cargo's file loads first
    let sp = Space::new("links", BASE);
    for (rel, text) in [
        ("types/passengers/passenger_offload.yaml", "entity: PassengerOffload\ndescription: A passenger taken off a flight.\nproperties:\n  offload_id: { type: string, key: true, description: The id. }\n  reason: { type: string, description: Why. }\nrelationships:\n  offloaded_from: { to: Flight, cardinality: many-to-one, description: The flight. }\nsource: { connection: ops, table: passenger_offloads, key: offload_id }\n"),
        ("types/cargo/cargo_offload.yaml", "entity: CargoOffload\ndescription: Freight taken off a flight.\nproperties:\n  offload_id: { type: string, key: true, description: The id. }\n  pieces: { type: integer, description: How many. }\nrelationships:\n  offloaded_from: { to: Flight, cardinality: many-to-one, description: The flight. }\nsource: { connection: ops, table: cargo_offloads, key: offload_id }\n"),
        ("types/absence.yaml", "entity: Absence\ndescription: Time away.\nproperties:\n  absence_id: { type: string, key: true, description: The id. }\n"),
        // as the sheets write them: the link's bare name
        ("constraints/offloads.yaml", "constraints:\n  - { id: PAX-045, name: Only a no-show comes off, applies_to: offloaded_from, rule: 'passenger_offload.reason == \"no show\"', severity: block, rationale: Audit. }\n  - { id: CGO-080, name: Something comes off, applies_to: offloaded_from, rule: cargo_offload.pieces > 0, severity: block, rationale: Weight. }\n  - { id: CGO-081, name: Cargo's own written with its entity, applies_to: CargoOffload.offloaded_from, rule: cargo_offload.pieces < 100, severity: warn, rationale: Weight. }\n"),
        ("actions/offload_passenger.yaml", "action: offload_passenger\ndescription: Take a passenger off a flight.\ninputs: { offload: PassengerOffload, flight: Flight }\nchecks: [PAX-045]\neffects:\n  - create: { relationship: offloaded_from, from: offload, to: flight }\n"),
        ("actions/offload_cargo.yaml", "action: offload_cargo\ndescription: Take freight off a flight.\ninputs: { offload: CargoOffload, flight: Flight }\nchecks: [CGO-080, CGO-081]\neffects:\n  - create: { relationship: offloaded_from, from: offload, to: flight }\n"),
        ("actions/misfile.yaml", "action: misfile_offload\ndescription: An effect whose inputs fit neither link.\ninputs: { what: Absence, flight: Flight }\neffects:\n  - create: { relationship: offloaded_from, from: what, to: flight }\n"),
        ("actions/borrow.yaml", "action: offload_passenger_by_cargo_rule\ndescription: Makes Passengers' link but checks Cargo's.\ninputs: { offload: PassengerOffload, flight: Flight }\nchecks: [CGO-081]\neffects:\n  - create: { relationship: offloaded_from, from: offload, to: flight }\n"),
        ("data/passenger_offloads.csv", "offload_id,reason\nPO-1,no show\nPO-2,refused\n"),
        ("data/cargo_offloads.csv", "offload_id,pieces\nCO-1,4\nCO-2,0\n"),
    ] {
        sp.write(rel, text);
    }
    let ds = diags(&sp.0);
    assert!(ds.iter().all(|d| d["level"] != "error"), "{:?}", ds);
    // each action reads its own link: no W107 for either
    let w107 = warned(&ds, "W107");
    assert_eq!(w107.len(), 1, "{:?}", w107);
    assert_eq!(
        w107[0],
        "action `misfile_offload`: `offloaded_from` is a link of both CargoOffload (→ Flight) and PassengerOffload (→ Flight), and inputs `what`/`flight` (Absence → Flight) fit neither, so it can't tell which this effect makes: write the one it means, `CargoOffload.offloaded_from` or `PassengerOffload.offloaded_from`"
    );
    // a guardrail written with the bare name can't say which link it guards; one with its entity can
    let w125 = warned(&ds, "W125");
    assert_eq!(w125.len(), 2, "{:?}", w125);
    assert!(w125.iter().any(|m| m.starts_with("rule PAX-045 applies to `offloaded_from`, which is a link of both CargoOffload (→ Flight) and PassengerOffload (→ Flight)")), "{:?}", w125);
    assert!(!w125.iter().any(|m| m.contains("CGO-081")), "{:?}", w125);
    // Cargo's own link rule on an action that makes Passengers' link: it makes no such link
    let w123 = warned(&ds, "W123");
    assert_eq!(w123.len(), 1, "{:?}", w123);
    assert!(w123[0].starts_with("action `offload_passenger_by_cargo_rule` checks CGO-081, a guardrail on the link `CargoOffload.offloaded_from`, but creates no `CargoOffload.offloaded_from` link"), "{:?}", w123);

    // check: the rule binds to the link each action makes, with that link's names
    let (v, r, _) = check(&sp.0, "offload_passenger", &["offload=PO-1", "flight=XD010"]);
    assert_eq!((v.as_str(), r.clone()), ("pass", vec![("PAX-045".to_string(), true, None)]));
    let (v, r, _) = check(&sp.0, "offload_passenger", &["offload=PO-2", "flight=XD010"]);
    assert_eq!((v.as_str(), r.clone()), ("fail", vec![("PAX-045".to_string(), false, None)]), "violated, not could-not-evaluate");
    let (v, r, _) = check(&sp.0, "offload_cargo", &["offload=CO-2", "flight=XD010"]);
    assert_eq!(v, "fail");
    assert!(r.contains(&("CGO-080".to_string(), false, None)) && r.contains(&("CGO-081".to_string(), true, None)), "{:?}", r);
    let (v, _, _) = check(&sp.0, "offload_cargo", &["offload=CO-1", "flight=XD010"]);
    assert_eq!(v, "pass");
}

#[test]
fn a_declared_field_with_no_column_in_the_csv_reads_as_null() {
    let sp = Space::new("nulls", BASE);
    sp.write("constraints/flights.yaml", "constraints:\n  - { id: FLT-001, name: Gate not closed, applies_to: Flight, rule: 'gate_status != \"closed\"', severity: block, rationale: Boarding. }\n  - { id: FLT-002, name: No column and an empty cell read alike, applies_to: Flight, rule: gate_status == null && remarks == null, severity: warn, rationale: Both null. }\n  - { id: FLT-003, name: A field nobody declared, applies_to: Flight, rule: nosuch == 1, severity: warn, rationale: Not declared. }\n");
    // every Flight rule runs on an action that takes a Flight (screen-gaps batch 2): `board` skips
    // FLT-003, the broken one, with its reason; skips need format 3
    sp.write("ontology.yaml", "name: offloads\nversion: 0.1.0\nformat: 5\n");
    sp.write("actions/board.yaml", "action: board\ndescription: Start boarding.\ninputs: { flight: Flight }\nchecks: [FLT-001, FLT-002]\nskips:\n  - { id: FLT-003, reason: board reads only declared fields; board_strictly shows the undeclared one }\n");
    sp.write("actions/board_strictly.yaml", "action: board_strictly\ndescription: Start boarding, reading a field nobody declared.\ninputs: { flight: Flight }\nchecks: [FLT-003]\n");
    // a field the entity declares but flights.csv lacks, as an empty cell: null either way
    let (v, r, _) = check(&sp.0, "board", &["flight=XD010"]);
    assert_eq!((v.as_str(), r), ("pass", vec![("FLT-001".to_string(), true, None), ("FLT-002".to_string(), true, None)]));
    let (v, r, _) = check(&sp.0, "board", &["flight=XD011"]);
    assert_eq!((v.as_str(), r), ("warn", vec![("FLT-001".to_string(), true, None), ("FLT-002".to_string(), false, None)]), "remarks has a value on XD011");
    // the rows carry it as null
    let rows = cli(&sp.0, &["instances", "Flight"]);
    assert!(rows.to_string().contains("\"gate_status\":null"), "{}", rows);
    // a field that isn't declared at all stays an error, and W104 says so
    let (v, r, _) = check(&sp.0, "board_strictly", &["flight=XD010"]);
    assert_eq!(v, "unknown");
    let flt3 = r.iter().find(|x| x.0 == "FLT-003").cloned().unwrap_or_default();
    assert!(flt3.2.as_deref().unwrap_or("").contains("nosuch"), "{:?}", r);
    assert!(warned(&diags(&sp.0), "W104").iter().any(|m| m.contains("`nosuch`")));
}

/// The null stays (one area adding a field to another's entity breaks no rule), but it is said:
/// W133 in `validate` for each entity whose file lacks a declared field's column, and a note on a
/// check whose rule reads one, naming the file and the column. A block rule passed silently on a
/// column nobody had (0.3.0 release review, E4).
#[test]
fn a_missing_column_is_said_in_validate_and_in_a_check_that_reads_it() {
    let sp = Space::new("said", BASE);
    for (rel, text) in [
        ("constraints/flights.yaml", "constraints:\n  - { id: FLT-001, name: Gate not closed, applies_to: Flight, rule: 'gate_status != \"closed\"', severity: block, rationale: Boarding. }\n  - { id: FLT-004, name: Not diverted, applies_to: Flight, rule: 'flight.remarks != \"diverted\"', severity: warn, rationale: Diverted. }\n  - { id: FLT-005, name: A closed flight says why, applies_to: ClosedFlight, rule: 'closure_reason != \"\"', severity: warn, rationale: Audit. }\n"),
        ("actions/board.yaml", "action: board\ndescription: Start boarding.\ninputs: { flight: Flight }\n"),
        ("actions/note.yaml", "action: note_flight\ndescription: Write a remark.\ninputs: { flight: Flight }\nskips:\n  - { id: FLT-001, reason: a remark changes no gate }\n"),
        // a kind of Flight that picks its rows, adding a field flights.csv has no column for
        ("types/closed_flight.yaml", "entity: ClosedFlight\nextends: Flight\nwhere: { remarks: closed }\ndescription: A flight that was closed.\nproperties:\n  closure_reason: { type: string, description: Why. }\n"),
        // a binding whose `columns:` names a column the file does not have
        ("types/gate.yaml", "entity: Gate\ndescription: A gate.\nproperties:\n  gate_code: { type: string, key: true, description: The code. }\n  zone: { type: string, description: The zone. }\nsource: { connection: ops, table: gates, key: gate_code, columns: { zone: ZONE_CD } }\n"),
        ("data/gates.csv", "gate_code,zone\nA1,north\n"),
        ("data/flights.csv", "flight_id,remarks\nXD010,\nXD011,late\nXD012,closed\n"),
    ] {
        sp.write(rel, text);
    }
    sp.write("ontology.yaml", "name: offloads\nversion: 0.1.0\nformat: 5\n");
    let w = warned(&diags(&sp.0), "W133");
    assert_eq!(
        w,
        vec![
            "type `ClosedFlight`: data/flights.csv has no column closure_reason, so `closure_reason` reads as null in every row and a rule on it never sees a value: add the column, or name the column it is with `columns:`".to_string(),
            "type `Flight`: data/flights.csv has no column gate_status, so `gate_status` reads as null in every row and a rule on it never sees a value: add the column, or name the column it is with `columns:`".to_string(),
            "type `Gate`: data/gates.csv has no column ZONE_CD (for zone), so `zone` reads as null in every row and a rule on it never sees a value: add the column, or name the column it is with `columns:`".to_string(),
        ],
        "{:?}",
        w
    );
    // still null, still a pass, and now said: once, with the rule that read it
    let (v, r, notes) = check(&sp.0, "board", &["flight=XD010"]);
    assert_eq!(v, "pass", "{:?}", r);
    assert!(notes.contains(&"data/flights.csv has no column gate_status; read as null (FLT-001 reads it)".to_string()), "{:?}", notes);
    assert!(!notes.iter().any(|n| n.contains("remarks")), "remarks has a column: {:?}", notes);
    // a row checked as the kind: the kind's field, against the parent's file
    let (_, _, notes) = check(&sp.0, "board", &["flight=XD012"]);
    assert!(notes.contains(&"data/flights.csv has no column closure_reason; read as null (FLT-005 reads it)".to_string()), "{:?}", notes);
    // no rule that ran reads it (FLT-001 is skipped): nothing said
    let (_, _, notes) = check(&sp.0, "note_flight", &["flight=XD010"]);
    assert!(!notes.iter().any(|n| n.contains("has no column")), "{:?}", notes);
    // a row the agent passed inline is its own: nothing read from a file, nothing said
    let (_, _, notes) = check(&sp.0, "board", &["flight={\"flight_id\":\"XD010\",\"remarks\":\"\",\"gate_status\":null}"]);
    assert!(!notes.iter().any(|n| n.contains("has no column")), "{:?}", notes);
    // a file with every column: no W133
    sp.write("data/flights.csv", "flight_id,remarks,gate_status,closure_reason\nXD010,,open,\n");
    sp.write("data/gates.csv", "gate_code,ZONE_CD\nA1,north\n");
    assert!(warned(&diags(&sp.0), "W133").is_empty());
    let (_, _, notes) = check(&sp.0, "board", &["flight=XD010"]);
    assert!(!notes.iter().any(|n| n.contains("has no column")), "{:?}", notes);
}

/// The same for rows DuckDB reads: a parquet file without the column.
#[cfg(feature = "duckdb")]
#[test]
fn a_missing_parquet_column_is_said_too() {
    let sp = Space::new("parquet", &[]);
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            if e.path().is_dir() { copy(&e.path(), &to.join(e.file_name())) } else { fs::copy(e.path(), to.join(e.file_name())).unwrap(); }
        }
    }
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain-parquet"), &sp.0);
    let t = fs::read_to_string(sp.0.join("types/supplier.yaml")).unwrap();
    sp.write("types/supplier.yaml", &t.replace("relationships:\n", "  sanctioned:       { type: boolean, description: \"On a sanctions list\" }\nrelationships:\n"));
    sp.write("constraints/sanctions.yaml", "constraints:\n  - { id: SC-900, name: Not sanctioned, applies_to: Supplier, rule: sanctioned != true, severity: block, rationale: Law. }\n");
    let w = warned(&diags(&sp.0), "W133");
    assert_eq!(w, vec!["type `Supplier`: data/suppliers.parquet has no column sanctioned, so `sanctioned` reads as null in every row and a rule on it never sees a value: add the column, or name the column it is with `columns:`".to_string()], "{:?}", w);
    let (_, r, notes) = check(&sp.0, "qualify_supplier", &["supplier=V-10422"]);
    assert!(r.iter().any(|x| x.0 == "SC-900" && x.1), "{:?}", r);
    assert!(notes.contains(&"data/suppliers.parquet has no column sanctioned; read as null (SC-900 reads it)".to_string()), "{:?}", notes);
}

#[test]
fn a_kinds_rule_in_an_actions_checks_applies_only_to_rows_of_that_kind() {
    let sp = Space::new("kinds", BASE);
    for (rel, text) in [
        ("types/absence.yaml", "entity: Absence\ndescription: Time away.\nproperties:\n  absence_id: { type: string, key: true, description: The id. }\n  absence_type: { type: enum, values: [annual_leave, sickness], description: Which. }\nsource: { connection: ops, table: absences, key: absence_id }\n"),
        ("types/annual_leave.yaml", "entity: AnnualLeave\nextends: Absence\nwhere: { absence_type: annual_leave }\ndescription: Leave booked ahead.\nproperties:\n  approved_by: { type: string, description: Who approved it. }\n"),
        ("types/sickness.yaml", "entity: SicknessAbsence\nextends: Absence\nwhere: { absence_type: sickness }\ndescription: Off sick.\nproperties:\n  return_fitness_checked: { type: boolean, description: Fit to come back. }\n"),
        ("constraints/absences.yaml", "constraints:\n  - { id: PPL-081, name: Leave is approved, applies_to: AnnualLeave, rule: 'approved_by == \"S-1\"', severity: block, rationale: Cover. }\n  - { id: PPL-082, name: Fit to return, applies_to: SicknessAbsence, rule: return_fitness_checked == true, severity: block, rationale: Safety. }\n"),
        ("actions/record_absence.yaml", "action: record_absence\ndescription: Record time away.\ninputs: { absence: Absence }\nchecks: [PPL-081, PPL-082]\n"),
        ("actions/approve_flight.yaml", "action: approve_flight\ndescription: Lists a kind's rule none of its inputs can be.\ninputs: { flight: Flight }\nchecks: [PPL-081]\n"),
        ("data/absences.csv", "absence_id,absence_type,approved_by,return_fitness_checked\nABS-1,annual_leave,S-1,\nABS-2,sickness,,true\nABS-3,annual_leave,S-9,\n"),
    ] {
        sp.write(rel, text);
    }
    // a leave row: Sickness's rule does not apply, and says so in a note
    let (v, r, notes) = check(&sp.0, "record_absence", &["absence=ABS-1"]);
    assert_eq!((v.as_str(), r), ("pass", vec![("PPL-081".to_string(), true, None)]));
    assert!(notes.contains(&"PPL-082 is a rule on SicknessAbsence rows, and `absence` = ABS-1 is not one (it was checked as AnnualLeave), so it does not apply here".to_string()), "{:?}", notes);
    let (v, r, _) = check(&sp.0, "record_absence", &["absence=ABS-2"]);
    assert_eq!((v.as_str(), r), ("pass", vec![("PPL-082".to_string(), true, None)]));
    let (v, r, _) = check(&sp.0, "record_absence", &["absence=ABS-3"]);
    assert_eq!((v.as_str(), r), ("fail", vec![("PPL-081".to_string(), false, None)]), "a leave row still meets Leave's rule");
    // an inline row is told apart the same way
    let (v, r, _) = check(&sp.0, "record_absence", &[r#"absence={"absence_id": "ABS-9", "absence_type": "sickness", "return_fitness_checked": false}"#]);
    assert_eq!((v.as_str(), r), ("fail", vec![("PPL-082".to_string(), false, None)]));
    // a row that isn't there can't be told apart: unknown, never a pass
    let (v, _, _) = check(&sp.0, "record_absence", &["absence=ABS-404"]);
    assert_eq!(v, "unknown");
    // validate: only the action whose inputs can never hold the kind's rows
    let w126 = warned(&diags(&sp.0), "W126");
    assert_eq!(w126, vec!["action `approve_flight` checks PPL-081, a guardrail on AnnualLeave (a kind of Absence), but none of its inputs (flight: Flight) can hold AnnualLeave rows, so it never applies: give it an input of type AnnualLeave or Absence, or leave PPL-081 out of `checks`".to_string()]);
}
