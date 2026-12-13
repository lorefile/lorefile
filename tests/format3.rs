//! Format 3 (specs/2026-11-28-readiness-build-spec.md, Part 6 and work package 7, with the airport
//! example's additions): sub-areas, field sets (with a prefix), `sample:` beside `source:`, metrics
//! and functions in one file, W116 quiet for kinds on two axes, W122, W123 and `validate --layout`,
//! end to end with the real binary. The export round trips are in tests/ossie.rs and tests/rdf.rs.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format3")
}

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        let dir = std::env::temp_dir().join(format!("lorefile-f3-{}-{}", tag, std::process::id()));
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
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `lorefile <args> --json --dir <dir>`, parsed; the exit code is not checked.
fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().arg("--json").args(args).arg("--no-examples").arg("--dir").arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path, extra: &[&str]) -> Vec<Json> {
    let mut args = vec!["validate"];
    args.extend_from_slice(extra);
    cli(dir, &args)["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn has(ds: &[Json], code: &str, bit: &str) -> bool {
    ds.iter().any(|d| d["code"] == code && d["message"].as_str().unwrap_or("").contains(bit))
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = bin()
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--host", "127.0.0.1", "--no-auth", "--no-examples", "--allow-edit", "--no-commit-edits"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

fn http(port: u16, method: &str, path: &str, body: &str) -> Json {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nContent-Length: {}\r\n\r\n{}", method, path, port, body.len(), body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (String::new(), body);
        while let Some((size, after)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            out.push_str(&after[..n]);
            rest = after[n..].trim_start_matches("\r\n");
        }
        out
    } else {
        body.to_string()
    };
    serde_json::from_str(&body).unwrap_or(Json::Null)
}

fn get(port: u16, path: &str) -> Json {
    http(port, "GET", path, "")
}

fn patch(port: u16, op: Json) -> Json {
    let mut op = op;
    op["by"] = json!("Vinay");
    http(port, "POST", "/api/patch", &op.to_string())
}

#[test]
fn a_format_3_space_loads_clean_and_says_where_each_field_came_from() {
    let dir = fixture();
    let v = cli(&dir, &["validate"]);
    assert_eq!(v["ok"], true, "{}", v);
    // the fixture stays format 3 on purpose: read in memory, W157 its only warning, and since 0.4.14
    // W172 on the two links to a Stand (neither a bag's row nor a task's says its stand)
    let expected = |d: &Json| d["code"] == "W157" || (d["code"] == "W172" && ["link `Bag.parked_near`", "link `TurnaroundTask.at_stand`"].iter().any(|l| d["message"].as_str().unwrap_or("").starts_with(l)));
    assert!(v["diagnostics"].as_array().unwrap().iter().all(expected), "no other warning (kinds on two axes are quiet): {}", v["diagnostics"]);
    assert!(diags(&dir, &["--layout"]).iter().all(expected), "the fixture keeps the layout convention");
    let task = cli(&dir, &["describe", "TurnaroundTask"]);
    let fields: Vec<(String, String)> = task["properties"].as_array().unwrap().iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["field_set"].as_str().unwrap_or("").to_string())).collect();
    for (f, set) in [("task_id", ""), ("recorded_by", "audit"), ("start_scheduled_at", "planned_actual"), ("end_actual_at", "planned_actual")] {
        assert!(fields.contains(&(f.to_string(), set.to_string())), "{} from {:?}: {:?}", f, set, fields);
    }
    let rec = task["properties"].as_array().unwrap().iter().find(|p| p["name"] == "recorded_at").unwrap();
    assert_eq!(rec["from_words"], "from the field set audit");
    // Bag narrows the set's recorded_by (required): its own field, the set's type and words where it said none
    let bag = cli(&dir, &["describe", "Bag"]);
    let rb = bag["properties"].as_array().unwrap().iter().find(|p| p["name"] == "recorded_by").unwrap();
    assert_eq!(rb["required"], true);
    assert!(rb.get("field_set").is_none(), "a narrowed field is the entity's own: {}", rb);
    assert_eq!(bag["domain"], "Baggage / Bags");
    let set = cli(&dir, &["describe", "planned_actual"]);
    assert_eq!(set["kind"], "field_set");
    assert_eq!(set["included_by"], json!(["TurnaroundTask"]));
    // a kind inherits its parent's set fields as its parent's
    let oog = cli(&dir, &["describe", "OutOfGaugeBag"]);
    assert!(oog["properties"].as_array().unwrap().iter().any(|p| p["name"] == "recorded_at" && p["from"] == "Bag"), "{}", oog);
    // the summary groups by area; the metric and the function from one file are both there
    assert_eq!(cli(&dir, &["describe", "forecast_bags"])["kind"], "function");
    assert_eq!(cli(&dir, &["describe", "bags_accepted"])["kind"], "metric");
}

#[test]
fn a_sample_beside_a_source_is_read_and_says_so() {
    let dir = fixture();
    let w = cli(&dir, &["where", "Bag"]);
    assert_eq!(w["connection"], "brs", "where_is answers with the real system: {}", w);
    assert_eq!(w["readable_here"], false);
    assert_eq!(w["sample"]["connection"], "sample_day");
    assert_eq!(w["sample"]["row_count"], 4);
    assert!(w["hint"].as_str().unwrap().contains("The real rows are in brs"), "{}", w);
    let rows = cli(&dir, &["instances", "TransferBag"]);
    assert_eq!(rows["total"], 2, "a kind reads its parent's sample rows: {}", rows);
    assert!(rows["from_sample"].as_str().unwrap().contains("not from brs"), "{}", rows);
    let wk = cli(&dir, &["where", "OutOfGaugeBag"]);
    assert_eq!(wk["sample"]["row_count"], 2, "{}", wk);
}

#[test]
fn validate_on_sample_rows_says_so() {
    let sp = Space::new("checks", &[]);
    synth::copy_dir(&fixture(), &sp.0);
    sp.write("constraints/baggage/weight.yaml", "constraints:\n  - { id: BAG-002, name: Not too heavy to lift, applies_to: Bag, rule: weight_kg <= 32, severity: block, rationale: Hand handling limit. }\n");
    sp.write("actions/hold_bag.yaml", "action: hold_bag\ndescription: Hold a bag back from loading.\ninputs:\n  bag: Bag\nchecks: [BAG-001, BAG-002]\napprovals: [{ by: Baggage control }]\n");
    let port = 7921;
    let _srv = serve(&sp.0, port);
    let ok = http(port, "POST", "/api/check", &json!({ "action": "hold_bag", "inputs": { "bag": "BG-1" } }).to_string());
    let text = ok["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("may proceed") && text.contains("Read from sample rows, not the real ones"), "{}", text);
    let bad = http(port, "POST", "/api/check", &json!({ "action": "hold_bag", "inputs": { "bag": "BG-4" } }).to_string());
    let text = bad["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("blocked by BAG-002") && text.contains("sample_day.bags"), "{}", text);
}

#[test]
fn the_plane_and_the_lists_know_sub_areas() {
    let sp = Space::new("plane", &[]);
    synth::copy_dir(&fixture(), &sp.0);
    let port = 7922;
    let _srv = serve(&sp.0, port);
    let plane = get(port, "/api/plane");
    let areas: Vec<(String, String)> = plane["areas"].as_array().unwrap().iter().map(|a| (a["name"].as_str().unwrap().to_string(), a["top"].as_str().unwrap_or("").to_string())).collect();
    assert_eq!(
        areas,
        vec![("Airside".into(), "".into()), ("Airside / Stands".into(), "Airside".into()), ("Baggage".into(), "".into()), ("Baggage / Bags".into(), "Baggage".into()), ("Baggage / Transfer".into(), "Baggage".into()), ("Turnaround".into(), "".into())],
        "each area, its sub-areas right after it"
    );
    let stands = plane["areas"].as_array().unwrap().iter().find(|a| a["name"] == "Airside / Stands").unwrap();
    assert_eq!(stands["description"], "Where aircraft park.");
    assert_eq!(stands["entities"], 1);
    // an area brings its sub-areas: the plane by area, the paged list, MCP's list
    let part = get(port, "/api/plane?area=Baggage");
    let mut names: Vec<&str> = part["entities"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(names, vec!["Bag", "OutOfGaugeBag", "TransferBag"]);
    let list = get(port, "/api/list?kind=entity&area=Baggage");
    assert_eq!(list["total"], 3, "{}", list);
    let sub = get(port, "/api/list?kind=entity&area=Baggage%20%2F%20Transfer");
    assert_eq!(sub["total"], 1, "{}", sub);
    let summary = get(port, "/api/summary");
    let doms: Vec<&str> = summary["domains"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert!(doms.contains(&"Baggage / Transfer"), "{:?}", doms);
}

#[test]
fn area_ops_take_a_path_and_bring_in_format_3() {
    let sp = Space::new("ops", &[
        ("ontology.yaml", "# areas\nname: port\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Airside\n    description: Behind the fence.\n    entities: [Stand]\n"),
        ("types/stand.yaml", "entity: Stand\ndescription: Where aircraft park.\nproperties:\n  stand_code: { type: string, key: true, description: The code. }\n"),
        ("types/gate.yaml", "entity: Gate\narea: Airside\ndescription: A door to the aircraft.\nproperties:\n  gate_code: { type: string, key: true, description: The code. }\n"),
    ]);
    let port = 7923;
    let _srv = serve(&sp.0, port);
    let r = patch(port, json!({ "op": "add_area", "name": "Airside / Stands", "description": "Where aircraft park." }));
    assert_eq!(r["written"], true, "{}", r);
    let m = sp.read("ontology.yaml");
    assert!(m.contains("format: 5"), "a sub-area is format 3:\n{}", m);
    assert!(m.contains("    areas:\n      - name: Stands\n        description: Where aircraft park.\n"), "{}", m);
    assert!(patch(port, json!({ "op": "add_area", "name": "A / B / C" })).to_string().contains("two levels at most"));
    assert!(patch(port, json!({ "op": "add_area", "name": "Airside / stands" })).to_string().contains("already has a sub-area"));
    // a new top area comes with its first sub-area
    assert_eq!(patch(port, json!({ "op": "add_area", "name": "Terminal / Gates" }))["written"], true);
    // move into a sub-area: off the list, onto the entity's own `domain:`
    let r = patch(port, json!({ "op": "move_to_area", "type": "Stand", "area": "Airside / Stands" }));
    assert_eq!(r["written"], true, "{}", r);
    assert!(sp.read("types/stand.yaml").contains("area: Airside / Stands"), "{}", sp.read("types/stand.yaml"));
    assert!(!sp.read("ontology.yaml").contains("entities: [Stand]"), "{}", sp.read("ontology.yaml"));
    assert_eq!(patch(port, json!({ "op": "move_to_area", "type": "Gate", "area": "terminal / gates" }))["written"], true, "paths ignore capitals");
    assert!(sp.read("types/gate.yaml").contains("area: Terminal / Gates"));
    // rename a sub-area, then its area: every `domain:` that says them follows
    assert_eq!(patch(port, json!({ "op": "rename_area", "area": "Airside / Stands", "to": "Aprons" }))["written"], true);
    assert!(sp.read("types/stand.yaml").contains("area: Airside / Aprons"), "{}", sp.read("types/stand.yaml"));
    assert!(patch(port, json!({ "op": "rename_area", "area": "Airside / Aprons", "to": "Terminal / Aprons" })).to_string().contains("stays in its area"));
    assert_eq!(patch(port, json!({ "op": "rename_area", "area": "Airside", "to": "Airfield" }))["written"], true);
    assert!(sp.read("types/stand.yaml").contains("area: Airfield / Aprons"), "{}", sp.read("types/stand.yaml"));
    assert_eq!(get(port, "/api/describe?name=Stand")["domain"], "Airfield / Aprons");
    // describe, order and delete a sub-area
    assert_eq!(patch(port, json!({ "op": "add_area", "name": "Airfield / Runways" }))["written"], true);
    assert_eq!(patch(port, json!({ "op": "describe_area", "area": "Airfield / Runways", "text": "Where aircraft land." }))["written"], true);
    assert_eq!(patch(port, json!({ "op": "order_areas", "order": ["Airfield / Runways", "Airfield / Aprons"] }))["written"], true);
    let m = sp.read("ontology.yaml");
    assert!(m.find("name: Runways").unwrap() < m.find("name: Aprons").unwrap(), "{}", m);
    assert!(patch(port, json!({ "op": "delete_area", "area": "Airfield / Aprons" })).to_string().contains("still holds Stand"));
    assert_eq!(patch(port, json!({ "op": "delete_area", "area": "Airfield / Runways" }))["written"], true);
    assert!(!sp.read("ontology.yaml").contains("Runways"));
    let v: Vec<Json> = get(port, "/api/summary")["diagnostics"].as_array().cloned().unwrap_or_default();
    assert!(!v.iter().any(|d| d["level"] == "error" || d["code"] == "W120" || d["code"] == "W118"), "{:?}", v);
}

#[test]
fn field_sets_are_made_and_included_by_ops() {
    let sp = Space::new("sets", &[
        ("ontology.yaml", "name: port\nversion: 0.1.0\nformat: 5\n"),
        ("types/task.yaml", "entity: Task\ndescription: A task.\nproperties:\n  task_id: { type: string, key: true, description: The id. }\n"),
    ]);
    let port = 7924;
    let _srv = serve(&sp.0, port);
    let r = patch(port, json!({ "op": "add_field_set", "name": "planned_actual", "description": "A moment planned and done.", "properties": { "scheduled_at": { "type": "datetime", "description": "Planned" }, "actual_at": { "type": "datetime", "description": "Done" } } }));
    assert_eq!(r["written"], true, "{}", r);
    assert!(sp.read("fields/planned_actual.yaml").contains("field_set: planned_actual"));
    assert!(sp.read("ontology.yaml").contains("format: 5"), "a field set is format 3");
    assert!(patch(port, json!({ "op": "add_field_set", "name": "keys", "properties": { "k": { "type": "string", "key": true } } })).to_string().contains("can't be the key"));
    assert_eq!(patch(port, json!({ "op": "include_field_set", "type": "Task", "set": "planned_actual", "prefix": "start" }))["written"], true);
    assert_eq!(patch(port, json!({ "op": "include_field_set", "type": "Task", "set": "planned_actual", "prefix": "end" }))["written"], true);
    assert!(patch(port, json!({ "op": "include_field_set", "type": "Task", "set": "planned_actual", "prefix": "end" })).to_string().contains("already includes"));
    let d = get(port, "/api/describe?name=Task");
    let names: Vec<&str> = d["properties"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["task_id", "start_scheduled_at", "start_actual_at", "end_scheduled_at", "end_actual_at"]);
    // unprefixed a second time: the same field from one set twice is refused
    let r = patch(port, json!({ "op": "include_field_set", "type": "Task", "set": "planned_actual" }));
    assert_eq!(r["written"], true, "{}", r);
    assert!(sp.read("types/task.yaml").contains("includes:"), "{}", sp.read("types/task.yaml"));
}

#[test]
fn field_set_and_area_mistakes_are_refused_in_words() {
    let sp = Space::new("bad", &[
        ("ontology.yaml", "name: bad\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Ops\n    areas:\n      - name: Desk\n      - name: desk\n      - name: A / B\n"),
        ("fields/audit.yaml", "field_set: audit\ndescription: Who.\nproperties:\n  recorded_by: { type: string, description: Who. }\n  audit_id: { type: string, key: true, description: No. }\n"),
        ("fields/who.yaml", "field_set: who\ndescription: Who, again.\nproperties:\n  recorded_by: { type: string, description: Who. }\n"),
        ("fields/task.yaml", "field_set: task\ndescription: Named like an entity.\nproperties:\n  x: string\n"),
        ("types/task.yaml", "entity: Task\narea: Ops / Desk / Left\ndescription: A task.\nincludes: [audit, who, nope]\nproperties:\n  task_id: { type: string, key: true, description: The id. }\n"),
        ("types/parent.yaml", "entity: Parent\narea: Ops / Desk\ndescription: A parent.\nincludes: [audit]\nproperties:\n  parent_id: { type: string, key: true, description: The id. }\n  kind: { type: string, description: k. }\n"),
        ("types/child.yaml", "entity: Child\ndescription: A child.\nextends: Parent\nwhere: { kind: c }\nincludes: [who]\n"),
        ("types/narrow.yaml", "entity: Narrow\narea: Ops / Seat\ndescription: Changes a set's type.\nincludes: [who]\nproperties:\n  narrow_id: { type: string, key: true, description: The id. }\n  recorded_by: { type: integer, description: No. }\n"),
    ]);
    let ds = diags(&sp.0, &[]);
    assert!(has(&ds, "E025", "Ops has the sub-area desk twice"), "{:?}", ds);
    assert!(has(&ds, "E025", "two levels at most"), "{:?}", ds);
    assert!(has(&ds, "E025", "Task says area `Ops / Desk / Left`"), "{:?}", ds);
    assert!(has(&ds, "E026", "includes the field set `nope`, which doesn't exist"), "{:?}", ds);
    assert!(has(&ds, "E026", "`audit_id` is marked as the key"), "{:?}", ds);
    assert!(has(&ds, "E026", "field set `task` has the name of `Task`"), "{:?}", ds);
    assert!(has(&ds, "E027", "Task.recorded_by comes from the field sets audit and who"), "{:?}", ds);
    assert!(has(&ds, "E027", "Child.recorded_by comes from the field set who and from Parent"), "{:?}", ds);
    assert!(has(&ds, "E027", "Narrow.recorded_by is text in the field set who; Narrow can't change its type"), "{:?}", ds);
    assert!(has(&ds, "W120", "Narrow says area `Ops / Seat`: Ops has no sub-area called Seat"), "{:?}", ds);
}

#[test]
fn kinds_on_two_axes_are_quiet_and_on_one_axis_still_warn() {
    let sp = Space::new("axes", &[
        ("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\n"),
        ("types/bag.yaml", "entity: Bag\ndescription: A bag.\nproperties:\n  bag_id: { type: string, key: true, description: The id. }\n  origin_type: { type: enum, values: [local, transfer, rush], description: Where from. }\n  gauge: { type: enum, values: [standard, out_of_gauge], description: Size. }\n"),
        ("types/transfer_bag.yaml", "entity: TransferBag\ndescription: Connects.\nextends: Bag\nwhere: { origin_type: transfer }\n"),
        ("types/oog_bag.yaml", "entity: OutOfGaugeBag\ndescription: Too big.\nextends: Bag\nwhere: { gauge: out_of_gauge }\n"),
        ("types/odd_bag.yaml", "entity: OddBag\ndescription: Transfer or rush.\nextends: Bag\nwhere: { origin_type: [transfer, rush] }\n"),
    ]);
    let ds = diags(&sp.0, &[]);
    let w116: Vec<&Json> = ds.iter().filter(|d| d["code"] == "W116").collect();
    assert_eq!(w116.len(), 1, "two axes are quiet (decision 10); one axis that overlaps still warns: {:?}", w116);
    let m = w116[0]["message"].as_str().unwrap();
    assert!(m.contains("OddBag") && m.contains("TransferBag") && !m.contains("OutOfGaugeBag"), "{:?}", w116);
}

#[test]
fn names_that_differ_only_by_case_or_plural_warn() {
    let sp = Space::new("names", &[
        ("ontology.yaml", "name: names\nformat: 5\nversion: 0.1.0\n"),
        ("types/bag.yaml", "entity: Bag\ndescription: A bag.\nproperties:\n  bag_id: { type: string, key: true, description: The id. }\n"),
        ("types/bags.yaml", "entity: Bags\ndescription: Many.\nproperties:\n  bags_id: { type: string, key: true, description: The id. }\n"),
        ("types/bag_tag.yaml", "entity: BagTag\ndescription: A tag.\nproperties:\n  tag_id: { type: string, key: true, description: The id. }\n"),
        ("types/bag_tag2.yaml", "entity: Bag_Tag\ndescription: A tag again.\nproperties:\n  tag2_id: { type: string, key: true, description: The id. }\n"),
        ("types/status.yaml", "entity: Status\ndescription: Not a plural.\nproperties:\n  status_id: { type: string, key: true, description: The id. }\n"),
        ("types/address.yaml", "entity: Address\ndescription: Not a plural either.\nproperties:\n  address_id: { type: string, key: true, description: The id. }\n"),
    ]);
    let ds = diags(&sp.0, &[]);
    assert!(has(&ds, "W122", "entity `Bag` and `Bags` differ only by case, plural or underscore"), "{:?}", ds);
    assert!(has(&ds, "W122", "entity `BagTag` and `Bag_Tag`"), "{:?}", ds);
    assert_eq!(ds.iter().filter(|d| d["code"] == "W122").count(), 2, "{:?}", ds);
}

#[test]
fn an_action_that_checks_a_link_rule_without_making_the_link_warns() {
    let sp = Space::new("linkrule", &[
        ("ontology.yaml", "name: belts\nformat: 5\nversion: 0.1.0\n"),
        ("types/flight.yaml", "entity: Flight\ndescription: A flight.\nproperties:\n  flight_id: { type: string, key: true, description: The id. }\n  bags: { type: integer, description: Bags on it. }\nrelationships:\n  allocates_belt: { to: ReclaimBelt, cardinality: many-to-one, description: Its belt. }\n"),
        ("types/belt.yaml", "entity: ReclaimBelt\ndescription: A belt.\nproperties:\n  belt_id: { type: string, key: true, description: The id. }\n  capacity: { type: integer, description: Bags at once. }\n"),
        ("constraints/belts.yaml", "constraints:\n  - { id: BAG-070, name: Belt big enough, applies_to: allocates_belt, rule: flight.bags <= reclaim_belt.capacity, severity: block, rationale: Overflow. }\n"),
        ("actions/allocate.yaml", "action: allocate_reclaim_belt\ndescription: Give a flight a belt.\ninputs: { flight: Flight, belt: ReclaimBelt }\nchecks: [BAG-070]\n"),
        ("actions/allocate2.yaml", "action: allocate_belt_properly\ndescription: Give a flight a belt, making the link.\ninputs: { flight: Flight, belt: ReclaimBelt }\nchecks: [BAG-070]\neffects:\n  - create: { relationship: allocates_belt, from: flight, to: belt }\n"),
        ("actions/allocate3.yaml", "action: plan_reclaim\ndescription: Plan a flight's reclaim, belt unknown.\ninputs: { flight: Flight }\nchecks: [BAG-070]\n"),
    ]);
    let ds = diags(&sp.0, &[]);
    // both its ends are inputs (screen-gaps batch 2): the check reads them, so no warning
    assert!(!has(&ds, "W123", "action `allocate_reclaim_belt`"), "{:?}", ds);
    assert!(has(&ds, "W123", "action `plan_reclaim` checks BAG-070, a guardrail on the link `allocates_belt`, but creates no `allocates_belt` link and does not take both its ends"), "{:?}", ds);
    assert_eq!(ds.iter().filter(|d| d["code"] == "W123").count(), 1, "the action that makes the link is fine: {:?}", ds);
}

#[test]
fn the_layout_is_checked_only_when_asked() {
    let rules: String = (1..=51).map(|i| format!("  - {{ id: R-{}, name: r{}, applies_to: Order, rule: \"true\" }}\n", i, i)).collect();
    let sp = Space::new("layout", &[
        ("ontology.yaml", "name: shop\nformat: 5\nversion: 0.1.0\nareas:\n  - name: Sales\n    entities: [Order]\n"),
        ("types/order.yaml", "entity: Order\ndescription: An order.\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n"),
        ("types/many.yaml", "entities:\n  - entity: Line\n    area: Sales\n    description: A line.\n    properties: { line_id: { type: string, key: true, description: The id. } }\n  - entity: Note\n    area: Sales\n    description: A note.\n    properties: { note_id: { type: string, key: true, description: The id. } }\n"),
        ("constraints/all.yaml", &format!("constraints:\n{}", rules)),
    ]);
    assert!(!diags(&sp.0, &[]).iter().any(|d| d["code"] == "W124"), "not on by default");
    let ds = diags(&sp.0, &["--layout"]);
    assert!(has(&ds, "W124", "area Sales lists 1 entity in ontology.yaml"), "{:?}", ds);
    assert!(has(&ds, "W124", "types/many.yaml holds 2 entities"), "{:?}", ds);
    assert!(has(&ds, "W124", "Order is in types/order.yaml; the convention puts it at types/sales/order.yaml"), "{:?}", ds);
    assert!(has(&ds, "W124", "constraints/all.yaml holds 51 guardrails, over 50 a file"), "{:?}", ds);
    assert!(ds.iter().all(|d| d["level"] != "error" || d["code"] != "W124"));
}

#[test]
fn the_airport_shape_in_format_3_compiles_clean() {
    let ap = synth::airport3(0.2, 11);
    let v = cli(&ap.dir, &["validate"]);
    let errors: Vec<&Json> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["level"] == "error").collect();
    assert!(errors.is_empty(), "{}: {:?}", ap.line(), errors.iter().take(5).collect::<Vec<_>>());
    let m = fs::read_to_string(ap.dir.join("ontology.yaml")).unwrap();
    assert!(m.contains("format: 5") && m.contains("    areas:\n"), "{}", &m[..m.len().min(600)]);
    let d = cli(&ap.dir, &["describe", "Bag"]);
    assert_eq!(d["domain"], "Baggage / Bags and tags");
    let s = cli(&ap.dir, &["export", "--ossie"]);
    assert!(s["semantic_model"]["datasets"].as_array().unwrap().len() > 10);
}

#[test]
fn a_source_tells_what_it_feeds_from_what_takes_its_sample_rows() {
    // the screen-gaps list, B1: `sample:` counts too, apart from `source:`, and so do edge rows
    let sp = Space::new("uses", &[]);
    synth::copy_dir(&fixture(), &sp.0);
    let bag = sp.read("types/baggage/bags/bag.yaml").replace(
        "parked_near: { to: Stand, cardinality: many-to-one, description: \"The stand its flight is on\" }",
        "parked_near: { to: Stand, cardinality: many-to-one, description: \"The stand its flight is on\", source: { connection: aodb, table: bag_stands, from_key: bag_id, to_key: stand_code } }",
    );
    sp.write("types/baggage/bags/bag.yaml", &bag);
    // CLI describe
    let sample = cli(&sp.0, &["describe", "sample_day"]);
    assert_eq!(sample["used_by"], json!([]), "{}", sample);
    assert_eq!(sample["sample_for"], json!(["Bag"]), "{}", sample);
    assert_eq!(sample["used"], "sample rows for 1 entity");
    let aodb = cli(&sp.0, &["describe", "aodb"]);
    assert_eq!(aodb["used_by"], json!(["Stand", "TurnaroundTask", "link Bag.parked_near"]), "{}", aodb);
    assert_eq!(aodb["used"], "feeds 2 entities and 1 link");
    let brs = cli(&sp.0, &["describe", "brs"]);
    assert_eq!(brs["used_by"], json!(["Bag", "metric bags_accepted"]), "{}", brs);
    assert_eq!(brs["sample_for"], json!([]));
    assert_eq!(brs["used"], "feeds 1 entity and 1 metric");
    let port = 7925;
    let _srv = serve(&sp.0, port);
    // MCP describe, through the tool door the page uses
    let r = http(port, "POST", "/api/tool", &json!({ "name": "describe", "arguments": { "name": "sample_day" } }).to_string());
    let said: Json = serde_json::from_str(r["content"][0]["text"].as_str().unwrap_or("")).unwrap_or(Json::Null);
    assert_eq!(said["sample_for"], json!(["Bag"]), "{}", r);
    assert_eq!(said["used"], "sample rows for 1 entity");
    // the Sources screen's rows
    let rows = get(port, "/api/list?kind=source")["rows"].as_array().cloned().unwrap_or_default();
    let row = |c: &str| rows.iter().find(|s| s["connection"] == c).cloned().unwrap_or(Json::Null);
    let s = row("sample_day");
    assert_eq!((s["used_count"].as_u64(), s["sample_count"].as_u64()), (Some(0), Some(1)), "{}", s);
    assert_eq!(s["sample_for"], json!(["Bag"]));
    assert_eq!(s["used"], "sample rows for 1 entity");
    let a = row("aodb");
    assert_eq!((a["used_count"].as_u64(), a["sample_count"].as_u64()), (Some(3), Some(0)), "{}", a);
    assert_eq!(a["used"], "feeds 2 entities and 1 link");
}

#[test]
fn sample_rows_reach_the_data_tab_and_data_and_sql_labelled() {
    // B2: what the entity Data tab and the Data & SQL screen read for an entity with `sample:`
    let port = 7926;
    let sp = Space::new("rows", &[]);
    synth::copy_dir(&fixture(), &sp.0);
    let _srv = serve(&sp.0, port);
    let w = get(port, "/api/where?name=Bag");
    assert_eq!(w["readable_here"], false, "{}", w);
    assert_eq!((w["sample"]["readable_here"].as_bool(), w["sample"]["row_count"].as_u64()), (Some(true), Some(4)), "{}", w);
    let rows = get(port, "/api/instances?name=Bag&limit=25");
    assert_eq!(rows["total"], 4, "{}", rows);
    assert!(rows["from_sample"].as_str().unwrap_or("").contains("not from brs"), "{}", rows);
    let kind = get(port, "/api/where?name=TransferBag");
    assert_eq!((kind["sample"]["readable_here"].as_bool(), kind["readable_here"].as_bool()), (Some(true), Some(false)), "{}", kind);
    assert!(get(port, "/api/instances?name=TransferBag")["from_sample"].is_string());
    // Data & SQL: the view over sample rows says so, and so does a query that reads it;
    // `/api/tables` and `/api/query` need the `duckdb` feature (tests/README.md)
    if cfg!(feature = "duckdb") {
        let tables = get(port, "/api/tables");
        let views = tables["views"].as_array().cloned().unwrap_or_default();
        let bag = views.iter().find(|v| v["name"] == "Bag").cloned().unwrap_or(Json::Null);
        assert!(bag["sample"].as_str().unwrap_or("").contains("sample_day.bags"), "{}", tables);
        let q = http(port, "POST", "/api/query", &json!({ "sql": "select bag_id from Bag order by bag_id" }).to_string());
        assert_eq!(q["row_count"], 4, "{}", q);
        let notes = q["from_sample"].as_array().cloned().unwrap_or_default();
        assert_eq!(notes.len(), 1, "{}", q);
        assert!(notes[0].as_str().unwrap().contains("not from brs"), "{}", q);
        let plain = http(port, "POST", "/api/query", &json!({ "sql": "select count(*) as n from nodes" }).to_string());
        assert!(plain.get("from_sample").is_none(), "only views over sample rows are named: {}", plain);
    }
}

#[test]
fn search_rows_list_positions_and_action_checks_come_from_the_server() {
    // B4, B5 and B6 as the server answers them (the page parts are checked in a browser)
    let sp = Space::new("rowsof", &[]);
    synth::copy_dir(&fixture(), &sp.0);
    sp.write("actions/hold_bag.yaml", "action: hold_bag\ndescription: Hold a bag back from loading.\ninputs:\n  bag: Bag\nchecks: [BAG-001]\napprovals: [{ by: Baggage control }]\n");
    let port = 7927;
    let _srv = serve(&sp.0, port);
    // the jump list's rows: a guardrail's sentence, severity and grade; an entity's area
    let hits = get(port, "/api/search?q=BAG-0&limit=30&fields=1").as_array().cloned().unwrap_or_default();
    let g = hits.iter().find(|h| h["kind"] == "constraint" && h["name"] == "BAG-001").cloned().unwrap_or(Json::Null);
    assert_eq!((g["title"].as_str(), g["severity"].as_str()), (Some("A bag says who recorded it"), Some("block")), "{:?}", hits);
    assert_eq!((g["grade"]["kind"].as_str(), g["grade"]["name"].as_str()), (Some("guardrail"), Some("BAG-001")), "{}", g);
    let bags = get(port, "/api/search?q=bag&limit=30&fields=1").as_array().cloned().unwrap_or_default();
    let e = bags.iter().find(|h| h["kind"] == "type" && h["name"] == "Bag").cloned().unwrap_or(Json::Null);
    assert_eq!(e["area"], "Baggage / Bags", "{:?}", bags);
    let m = bags.iter().find(|h| h["kind"] == "metric").cloned().unwrap_or(Json::Null);
    assert_eq!(m["grade"]["kind"], "metric", "{:?}", bags);
    // MCP's search is unchanged
    let plain = get(port, "/api/search?q=BAG-0&limit=30").as_array().cloned().unwrap_or_default();
    assert!(plain.iter().all(|h| h.get("title").is_none() && h.get("grade").is_none()), "{:?}", plain);
    // where one named thing sits in a list, as filtered and sorted
    assert_eq!(get(port, "/api/list?kind=metric&count=1&at=bags_accepted"), json!({ "kind": "metric", "total": 1, "at": 0 }));
    assert_eq!(get(port, "/api/list?kind=metric&count=1&at=nothing_like_it")["at"], Json::Null);
    assert_eq!(get(port, "/api/list?kind=entity&sort=name&count=1&at=Stand")["at"], 2, "Bag, OutOfGaugeBag, Stand… by name: Stand is third");
    assert!(get(port, "/api/list?kind=metric&count=1").get("at").is_none(), "only when asked");
    // the Graph's action card: the guardrails the action's `checks:` names, as the Actions screen has them
    let d = get(port, "/api/list?kind=entity&name=Bag&detail=1");
    let ids: Vec<&str> = d["rows"][0]["action_rules"]["hold_bag"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_str()).collect()).unwrap_or_default();
    assert_eq!(ids, vec!["BAG-001"], "{}", d["rows"][0]["action_rules"]);
    let checks: Vec<String> = get(port, "/api/describe?name=hold_bag")["checks"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_str().map(String::from)).collect()).unwrap_or_default();
    assert_eq!(checks, vec!["BAG-001".to_string()]);
}
