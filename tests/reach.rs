//! Every rule runs by default (screen-gaps batch 2, airport decision 14, options A and B), end to
//! end with the real binary: an action's check runs every rule on each input's entity, its parents
//! and its links (a link's only when both its ends are known), a kind's when the row is one, and
//! what `checks` lists; an action skips a rule only with a written reason; `validate` warns about a
//! rule no action runs (W127); each guardrail says which actions check it (`checked_by`); the
//! coverage lists are the same on the page and over MCP; the `add_skip` and `remove_skip` ops; and
//! the actions sheet's `skips` column.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-reach-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn run(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

/// `check` as (verdict, the rule ids that ran, the ones that failed, the answer).
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (String, Vec<String>, Vec<String>, Json) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    let j = cli(dir, &args);
    let ran: Vec<String> = j["results"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
    let failed: Vec<String> = j["results"].as_array().unwrap().iter().filter(|r| r["passed"] == false).map(|r| r["id"].as_str().unwrap().to_string()).collect();
    (j["verdict"].as_str().unwrap().to_string(), ran, failed, j)
}

fn ids(v: &Json) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(|x| x["id"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

/// A small baggage space: Bag (and its kind TransferBag, picked by `kind`), Flight, the link
/// Bag departs_on Flight, a Stand nobody acts on and a Gate with no rule.
const BAGS: &[(&str, &str)] = &[
    ("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Baggage\n    description: Bags.\n  - name: Airside\n    description: Flights and stands.\n"),
    ("sources/ops.yaml", "connection: ops\nkind: csv\npath: data\ndescription: The sample rows.\n"),
    ("data/bags.csv", "bag_id,screened,kind,connection_ok\nB1,true,local,\nB2,false,local,\nB3,true,transfer,false\nB4,true,transfer,true\n"),
    ("data/flights.csv", "flight_id,status\nF1,scheduled\nF2,departed\n"),
    ("types/bag.yaml", "entity: Bag\narea: Baggage\ndescription: A checked bag.\nproperties:\n  bag_id: { type: string, key: true, description: The tag. }\n  screened: { type: boolean, description: Screened. }\n  kind: { type: string, description: local or transfer. }\nrelationships:\n  departs_on: { to: Flight, cardinality: many-to-one, description: The flight it leaves on. }\nsource: { connection: ops, table: bags, key: bag_id }\n"),
    ("types/transfer_bag.yaml", "entity: TransferBag\narea: Baggage\ndescription: A bag changing flights here.\nextends: Bag\nwhere: { kind: transfer }\nproperties:\n  connection_ok: { type: boolean, description: The connection is long enough. }\n"),
    ("types/flight.yaml", "entity: Flight\narea: Airside\ndescription: A flight.\nproperties:\n  flight_id: { type: string, key: true, description: The id. }\n  status: { type: string, description: scheduled or departed. }\nsource: { connection: ops, table: flights, key: flight_id }\n"),
    ("types/stand.yaml", "entity: Stand\narea: Airside\ndescription: Where an aircraft parks.\nproperties:\n  stand_code: { type: string, key: true, description: The code. }\n  open: { type: boolean, description: Open. }\n"),
    ("types/gate.yaml", "entity: Gate\narea: Airside\ndescription: A door to an aircraft.\nproperties:\n  gate_code: { type: string, key: true, description: The code. }\n"),
    ("constraints/rules.yaml", "constraints:\n  - { id: BAG-001, name: A bag is screened, applies_to: Bag, rule: screened == true, severity: block, rationale: Security. }\n  - { id: TRF-001, name: A transfer makes its connection, applies_to: TransferBag, rule: connection_ok == true, severity: block, rationale: Missed bags. }\n  - { id: LNK-001, name: No bag onto a flight that has left, applies_to: departs_on, rule: 'flight.status != \"departed\"', severity: block, rationale: It has gone. }\n  - { id: STD-001, name: A stand is open, applies_to: Stand, rule: open == true, severity: warn, rationale: Parking. }\n"),
    ("actions/load_bag.yaml", "action: load_bag\ndescription: Load a bag onto its flight.\ninputs: { bag: Bag, flight: Flight }\neffects:\n  - create: { relationship: departs_on, from: bag, to: flight }\n"),
    ("actions/screen_bag.yaml", "action: screen_bag\ndescription: Send a bag to screening.\ninputs: { bag: Bag }\n"),
    ("actions/offload_bag.yaml", "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\neffects:\n  - remove: { relationship: departs_on, from: bag, to: flight }\n"),
    ("actions/check_pair.yaml", "action: check_pair\ndescription: Look at a bag and a flight together.\ninputs: { bag: Bag, flight: Flight }\n"),
    ("actions/transfer_bag.yaml", "action: transfer_bag\ndescription: Move a transfer bag across.\ninputs: { bag: TransferBag }\n"),
    ("actions/count_flight.yaml", "action: count_flight\ndescription: Count a flight's passengers.\ninputs: { flight: Flight }\n"),
];

#[test]
fn every_rule_on_an_input_its_parents_and_its_kinds_runs_without_being_listed() {
    let sp = Space::new("auto", BAGS);
    // no action lists anything in `checks`: the input's entity's rule runs by itself
    let (v, ran, failed, _) = check(&sp.0, "screen_bag", &["bag=B2"]);
    assert_eq!((v.as_str(), failed.clone()), ("fail", vec!["BAG-001".to_string()]), "{:?}", ran);
    let (v, ran, _, _) = check(&sp.0, "screen_bag", &["bag=B1"]);
    assert_eq!(v, "pass", "{:?}", ran);
    assert!(ran.contains(&"BAG-001".to_string()));
    // a parent's rule on an input that is a kind: BAG-001 on a TransferBag
    let (v, ran, failed, _) = check(&sp.0, "transfer_bag", &["bag=B3"]);
    assert_eq!(v, "fail");
    assert!(ran.contains(&"BAG-001".to_string()) && failed == vec!["TRF-001".to_string()], "{:?} {:?}", ran, failed);
    // a kind's rule on an input that takes the parent: only when the row is one, as before
    let (v, ran, failed, j) = check(&sp.0, "screen_bag", &["bag=B3"]);
    assert_eq!((v.as_str(), failed), ("fail", vec!["TRF-001".to_string()]), "{}", j);
    assert!(ran.contains(&"BAG-001".to_string()));
    let (v, ran, _, _) = check(&sp.0, "screen_bag", &["bag=B4"]);
    assert_eq!(v, "pass");
    assert!(ran.contains(&"TRF-001".to_string()), "B4 is a transfer bag: its kind's rule ran and held");
    let (_, ran, _, _) = check(&sp.0, "screen_bag", &["bag=B1"]);
    assert!(!ran.contains(&"TRF-001".to_string()), "B1 is no transfer bag: TRF-001 is not about it");
    // what `describe` says the check runs, and why
    let d = cli(&sp.0, &["describe", "screen_bag"]);
    let checks = d["checks"].as_array().unwrap();
    let bag = checks.iter().find(|c| c["id"] == "BAG-001").unwrap();
    assert_eq!(bag["because"], "`bag` is a Bag", "{}", d);
    let trf = checks.iter().find(|c| c["id"] == "TRF-001").unwrap();
    assert_eq!(trf["when_kind"], true, "{}", d);
    let d = cli(&sp.0, &["describe", "transfer_bag"]);
    let bag = d["checks"].as_array().unwrap().iter().find(|c| c["id"] == "BAG-001").cloned().unwrap();
    assert_eq!(bag["because"], "`bag` is a TransferBag, a kind of Bag", "{}", d);
    // `constraints_for` on the entity finds the same rules the check runs on it (and its link's)
    let cf: BTreeSet<String> = cli(&sp.0, &["rules", "Bag"]).as_array().map(|a| a.iter().map(|c| c["id"].as_str().unwrap().to_string()).collect()).unwrap_or_default();
    assert_eq!(cf, ["BAG-001", "LNK-001"].iter().map(|s| s.to_string()).collect(), "rules on Bag: its own and its link's");
}

#[test]
fn a_links_rule_runs_only_when_the_action_makes_the_link_or_takes_both_its_ends() {
    let sp = Space::new("links", BAGS);
    // it creates the link: the rule reads the effect's two inputs
    let (v, _, failed, _) = check(&sp.0, "load_bag", &["bag=B1", "flight=F2"]);
    assert_eq!((v.as_str(), failed), ("fail", vec!["LNK-001".to_string()]));
    let (v, _, _, _) = check(&sp.0, "load_bag", &["bag=B1", "flight=F1"]);
    assert_eq!(v, "pass");
    // no effect, but both ends are inputs (one each)
    let (v, _, failed, j) = check(&sp.0, "check_pair", &["bag=B1", "flight=F2"]);
    assert_eq!((v.as_str(), failed), ("fail", vec!["LNK-001".to_string()]), "{}", j);
    let lnk = j["results"].as_array().unwrap().iter().find(|r| r["id"] == "LNK-001").unwrap().clone();
    assert_eq!(lnk["bound_to"], json!(["bag", "flight"]));
    // its other end is not an input: not run, and never "could not evaluate"
    let (v, ran, _, j) = check(&sp.0, "screen_bag", &["bag=B1"]);
    assert_eq!(v, "pass", "{}", j);
    assert!(!ran.contains(&"LNK-001".to_string()), "{:?}", ran);
    assert!(j["results"].as_array().unwrap().iter().all(|r| r["error"].is_null()), "{}", j);
    let d = cli(&sp.0, &["describe", "screen_bag"]);
    let why = d["not_run"].as_array().unwrap().iter().find(|c| c["id"] == "LNK-001").map(|c| c["why"].as_str().unwrap().to_string()).unwrap_or_default();
    assert!(why.contains("no input of `screen_bag` is a Flight"), "{}", d);
    // the action removes the link: a rule about the link existing is not checked on it
    let (v, ran, _, _) = check(&sp.0, "offload_bag", &["bag=B1", "flight=F2"]);
    assert_eq!(v, "pass");
    assert!(!ran.contains(&"LNK-001".to_string()), "{:?}", ran);
    let d = cli(&sp.0, &["describe", "offload_bag"]);
    assert!(d["not_run"].to_string().contains("removes the link `Bag.departs_on`"), "{}", d);
    // `validate` no longer says a listed link rule can't be evaluated when both ends are inputs (W123)
    sp.write("actions/check_pair.yaml", "action: check_pair\ndescription: Look at a bag and a flight together.\ninputs: { bag: Bag, flight: Flight }\nchecks: [LNK-001]\n");
    assert!(coded(&diags(&sp.0), "W123").is_empty());
    sp.write("actions/screen_bag.yaml", "action: screen_bag\ndescription: Send a bag to screening.\ninputs: { bag: Bag }\nchecks: [LNK-001]\n");
    assert_eq!(coded(&diags(&sp.0), "W123").len(), 1, "listed where neither an effect nor both inputs say its ends");
}

#[test]
fn a_skip_needs_its_reason_and_one_that_skips_nothing_is_said() {
    let sp = Space::new("skips", BAGS);
    sp.write("actions/offload_bag.yaml", "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\neffects:\n  - remove: { relationship: departs_on, from: bag, to: flight }\nskips:\n  - { id: BAG-001, reason: offloading happens before screening }\n");
    let ds = diags(&sp.0);
    assert!(coded(&ds, "E028").is_empty() && coded(&ds, "W128").is_empty() && coded(&ds, "W118").is_empty(), "{:?}", ds);
    // skipped, and the answer says so with the reason
    let (v, ran, _, j) = check(&sp.0, "offload_bag", &["bag=B2", "flight=F1"]);
    assert_eq!(v, "pass", "{}", j);
    assert!(!ran.contains(&"BAG-001".to_string()));
    assert_eq!(j["skipped"], json!([{ "id": "BAG-001", "name": "A bag is screened", "severity": "block", "reason": "offloading happens before screening" }]));
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n == "skipped BAG-001: offloading happens before screening"), "{}", j);
    let (_, out, _) = run(&["check", "offload_bag", "bag=B2", "flight=F1", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(out.contains("skipped BAG-001: offloading happens before screening"), "{}", out);
    // the action's page and describe list it as skipped; the rule's checked_by too
    let d = cli(&sp.0, &["describe", "offload_bag"]);
    assert_eq!(ids(&d["skips"]), vec!["BAG-001"]);
    assert_eq!(d["skips"][0]["reason"], "offloading happens before screening");
    assert!(!ids(&d["checks"]).contains(&"BAG-001".to_string()));
    let r = cli(&sp.0, &["describe", "BAG-001"]);
    let off = r["checked_by"].as_array().unwrap().iter().find(|b| b["action"] == "offload_bag").cloned().unwrap();
    assert_eq!(off["skipped"], "offloading happens before screening", "{}", r);
    assert!(r["checked_by_words"].as_str().unwrap().contains("Skipped by offload_bag (offloading happens before screening)"), "{}", r);
    // a skip without a reason is an error
    sp.write("actions/offload_bag.yaml", "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\nskips:\n  - { id: BAG-001 }\n");
    let ds = diags(&sp.0);
    let e = coded(&ds, "E028");
    assert!(e.len() == 1 && e[0].contains("skips BAG-001 without a reason, so its check still runs it"), "{:?}", e);
    assert!(coded(&ds, "W128").is_empty(), "{:?}", ds);
    let (_, ran, _, _) = check(&sp.0, "offload_bag", &["bag=B2", "flight=F1"]);
    assert!(ran.contains(&"BAG-001".to_string()), "a skip without a reason skips nothing");
    // a skip of a rule its check would not run, of no rule, and of one `checks` also lists: warnings
    sp.write("actions/offload_bag.yaml", "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\n");
    sp.write("actions/screen_bag.yaml", "action: screen_bag\ndescription: Send a bag to screening.\ninputs: { bag: Bag }\nchecks: [BAG-001]\nskips:\n  - { id: LNK-001, reason: no flight here }\n  - { id: STD-001, reason: no stand here }\n  - { id: NOPE-9, reason: typo }\n  - { id: BAG-001, reason: both }\n");
    let w = coded(&diags(&sp.0), "W128");
    assert_eq!(w.len(), 4, "{:?}", w);
    assert!(w.iter().any(|m| m.contains("skips LNK-001, which its check would not run anyway") && m.contains("no input of `screen_bag` is a Flight")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("skips STD-001, which its check would not run anyway")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("NOPE-9, which is no guardrail here")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("lists it in `checks` too, so it still runs")), "{:?}", w);
    let (v, ran, _, _) = check(&sp.0, "screen_bag", &["bag=B2"]);
    assert_eq!(v, "fail", "listed and skipped: it still runs");
    assert!(ran.contains(&"BAG-001".to_string()));
    // skips needed format 3 in 0.x; in 0.4.x a format 5 space takes them and nothing asks for a number
    let sp2 = Space::new("skips-fmt", BAGS);
    sp2.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\n");
    sp2.write("actions/screen_bag.yaml", "action: screen_bag\ndescription: Send a bag to screening.\ninputs: { bag: Bag }\nskips:\n  - { id: BAG-001, reason: not here }\n");
    let w = coded(&diags(&sp2.0), "W118");
    assert!(w.is_empty(), "W118 is retired in 0.4.x: {:?}", w);
}

#[test]
fn a_rule_no_action_runs_is_warned_about_and_listed() {
    let sp = Space::new("unreached", BAGS);
    let w = coded(&diags(&sp.0), "W127");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].contains("guardrail STD-001 is checked by no action: no action takes a Stand"), "{:?}", w);
    // every action that would run BAG-001 skips it: still never checked
    for (f, a) in [("load_bag", "inputs: { bag: Bag, flight: Flight }\neffects:\n  - create: { relationship: departs_on, from: bag, to: flight }\n"), ("screen_bag", "inputs: { bag: Bag }\n"), ("offload_bag", "inputs: { bag: Bag, flight: Flight }\n"), ("check_pair", "inputs: { bag: Bag, flight: Flight }\n")] {
        sp.write(&format!("actions/{}.yaml", f), &format!("action: {}\ndescription: d.\n{}skips:\n  - {{ id: BAG-001, reason: not this one }}\n", f, a));
    }
    sp.write("actions/transfer_bag.yaml", "action: transfer_bag\ndescription: d.\ninputs: { bag: TransferBag }\nskips:\n  - { id: BAG-001, reason: not this one }\n");
    let w = coded(&diags(&sp.0), "W127");
    assert!(w.iter().any(|m| m.contains("guardrail BAG-001 is checked by no action: every action that would run it skips it: ") && m.contains("load_bag (not this one)") && m.contains("transfer_bag (not this one)")), "{:?}", w);
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--no-examples", "--no-auth", "--host", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

fn get(port: u16, path: &str) -> Json {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(s, "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept-Encoding: identity\r\n\r\n", path, port).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
    let mut body = raw.get(at + 4..).unwrap_or(&[]).to_vec();
    if head.contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (Vec::new(), &body[..]);
        while let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < nl + 2 + n {
                break;
            }
            out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
            rest = &rest[(nl + 2 + n + 2).min(rest.len())..];
        }
        body = out;
    }
    serde_json::from_slice(&body).unwrap_or(Json::Null)
}

/// One MCP session over stdio (`--allow-edit` when asked): one reply per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.push("--allow-edit");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn text(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// The names an MCP `list` answer's lines start with.
fn listed(reply: &Json) -> BTreeSet<String> {
    text(reply).lines().filter(|l| l.starts_with("- ")).map(|l| l[2..].split([' ', '(']).next().unwrap_or("").to_string()).collect()
}

#[test]
fn each_guardrail_says_which_actions_check_it_in_describe_and_the_api() {
    let sp = Space::new("checked-by", BAGS);
    let r = mcp(&sp.0, false, &[("describe", json!({ "name": "BAG-001" })), ("describe", json!({ "name": "STD-001" })), ("describe", json!({ "name": "LNK-001" }))]);
    let bag: Json = serde_json::from_str(&text(&r[0])).unwrap();
    let by: BTreeSet<String> = bag["checked_by"].as_array().unwrap().iter().map(|b| b["action"].as_str().unwrap().to_string()).collect();
    assert_eq!(by, ["check_pair", "load_bag", "offload_bag", "screen_bag", "transfer_bag"].iter().map(|s| s.to_string()).collect(), "{}", bag);
    let screen = bag["checked_by"].as_array().unwrap().iter().find(|b| b["action"] == "screen_bag").unwrap();
    assert_eq!(screen["because"], "`bag` is a Bag");
    let std: Json = serde_json::from_str(&text(&r[1])).unwrap();
    assert_eq!(std["checked_by"], json!([]));
    assert_eq!(std["checked_by_words"], "Checked by none: no action's check runs STD-001.");
    let lnk: Json = serde_json::from_str(&text(&r[2])).unwrap();
    let by: BTreeSet<String> = lnk["checked_by"].as_array().unwrap().iter().map(|b| b["action"].as_str().unwrap().to_string()).collect();
    assert_eq!(by, ["check_pair", "load_bag"].iter().map(|s| s.to_string()).collect(), "made by load_bag, both ends in check_pair; not offload_bag (removes it) nor screen_bag (one end): {}", lnk);
    // the API's describe and the Guardrails screen's rows say the same, and the page's words are true
    let port = 7932;
    let _srv = serve(&sp.0, port);
    let api = get(port, "/api/describe?name=BAG-001");
    assert_eq!(api["checked_by"], bag["checked_by"]);
    let row = &get(port, "/api/list?kind=guardrail&name=STD-001")["rows"][0];
    assert_eq!(row["checked_by_words"], "Checked by none: no action's check runs STD-001.");
    assert_eq!(get(port, "/api/list?kind=guardrail&name=BAG-001")["rows"][0]["when"], "whenever an action takes a Bag");
    assert_eq!(get(port, "/api/list?kind=guardrail&name=TRF-001")["rows"][0]["when"], "whenever an action takes a TransferBag, or a Bag whose row is one");
    assert_eq!(get(port, "/api/list?kind=guardrail&name=LNK-001")["rows"][0]["when"], "when an action creates the link Bag departs on Flight, or takes both a Bag and a Flight");
    // the summary says which rules each action's check runs (the Graph's action card)
    let s = get(port, "/api/summary");
    assert_eq!(s["action_rules"]["screen_bag"], json!(["BAG-001", "TRF-001"]), "{}", s["action_rules"]);
    assert_eq!(s["action_rules"]["count_flight"], json!([]));
}

#[test]
fn the_coverage_lists_are_the_same_on_the_page_and_over_mcp() {
    let sp = Space::new("coverage", BAGS);
    let port = 7933;
    let _srv = serve(&sp.0, port);
    let page = |kind: &str, q: &str| -> BTreeSet<String> {
        let key = match kind {
            "guardrail" => "id",
            "action" => "action",
            _ => "name",
        };
        get(port, &format!("/api/list?kind={}&{}", kind, q))["rows"].as_array().unwrap().iter().map(|r| r[key].as_str().unwrap().to_string()).collect()
    };
    let r = mcp(
        &sp.0,
        false,
        &[
            ("list", json!({ "kind": "guardrail", "coverage": "unreached" })),
            ("list", json!({ "kind": "action", "coverage": "checks_nothing" })),
            ("list", json!({ "kind": "entity", "coverage": "no_rule" })),
            ("list", json!({ "kind": "entity", "coverage": "no_rule", "area": "Airside" })),
            ("list", json!({ "kind": "entity", "coverage": "no_rule", "area": "Baggage" })),
            ("list", json!({ "kind": "guardrail", "coverage": "no_rule" })),
        ],
    );
    let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<String>>();
    assert_eq!(listed(&r[0]), set(&["STD-001"]), "{}", text(&r[0]));
    assert_eq!(page("guardrail", "coverage=unreached"), listed(&r[0]));
    assert_eq!(listed(&r[1]), set(&["count_flight"]), "{}", text(&r[1]));
    assert_eq!(page("action", "coverage=checks_nothing"), listed(&r[1]));
    assert_eq!(listed(&r[2]), set(&["Gate"]), "Flight has its link's rule; Stand its own: {}", text(&r[2]));
    assert_eq!(page("entity", "coverage=no_rule"), listed(&r[2]));
    assert_eq!(page("entity", "coverage=no_rule&area=Airside"), listed(&r[3]));
    assert_eq!(listed(&r[3]), set(&["Gate"]));
    assert!(text(&r[4]).starts_with("No entities"), "{}", text(&r[4]));
    assert!(page("entity", "coverage=no_rule&area=Baggage").is_empty());
    assert!(text(&r[0]).contains("coverage unreached"), "the answer names the list: {}", text(&r[0]));
    // a list of another kind is refused in words, on both
    assert_eq!(r[5]["result"]["isError"], true);
    assert!(text(&r[5]).contains("coverage=no_rule lists entities (kind=entity), not guardrails"), "{}", text(&r[5]));
    assert!(get(port, "/api/list?kind=guardrail&coverage=no_rule")["error"].as_str().unwrap_or("").contains("coverage=no_rule"));
}

#[test]
fn a_person_or_an_agent_adds_and_removes_a_skip_with_an_op() {
    // B2: an agent never switches a guardrail off (or back on) for an action by itself. Its
    // `add_skip`, `remove_skip`, or any change that alters `skips:`, waits for a person even on an
    // --allow-edit server; a person's own edit from the page is written as before.
    let sp = Space::new("op", BAGS);
    sp.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Baggage\n    description: Bags.\n  - name: Airside\n    description: Flights and stands.\n");
    let r = mcp(
        &sp.0,
        true,
        &[
            ("propose_patch", json!({ "op": "add_skip", "action": "offload_bag", "id": "BAG-001", "reason": "  offloading happens\nbefore screening ", "reason_note": "x" })),
            ("propose_patch", json!({ "op": "add_skip", "action": "offload_bag", "id": "BAG-001", "reason": "offloading happens before screening" })),
            ("propose_patch", json!({ "op": "add_skip", "action": "offload_bag", "id": "BAG-001" })),
            ("propose_patch", json!({ "op": "add_skip", "action": "offload_bag", "id": "STD-001", "reason": "no stand" })),
            ("propose_patch", json!({ "op": "add_skip", "action": "offload_bag", "id": "LNK-001", "reason": "it removes the link" })),
            ("propose_patch", json!({ "ops": [{ "op": "set_type_description", "type": "Gate", "text": "A door to an aircraft, numbered." }, { "op": "add_skip", "action": "offload_bag", "id": "BAG-001", "reason": "offloading happens before screening" }] })),
        ],
    );
    assert_eq!(r[0]["result"]["isError"], true, "a field it does not read is refused: {}", text(&r[0]));
    assert!(text(&r[1]).contains("offload_bag skips BAG-001: offloading happens before screening"), "{}", text(&r[1]));
    assert!(text(&r[1]).contains("queued as p-") && text(&r[1]).contains("only a person switches a guardrail off or on"), "an agent's skip waits for a person: {}", text(&r[1]));
    assert!(text(&r[2]).contains("reason") && r[2]["result"]["isError"] == true, "no reason, no skip: {}", text(&r[2]));
    assert!(text(&r[3]).contains("would not run STD-001 anyway") && r[3]["result"]["isError"] == true, "{}", text(&r[3]));
    assert!(text(&r[4]).contains("removes the link") && r[4]["result"]["isError"] == true, "{}", text(&r[4]));
    assert!(text(&r[5]).contains("queued as p-"), "a batch with a skip in it waits as a whole: {}", text(&r[5]));
    assert!(!sp.read("actions/offload_bag.yaml").contains("skips"), "nothing written: {}", sp.read("actions/offload_bag.yaml"));
    assert!(!sp.read("types/gate.yaml").contains("numbered"), "nor the batch's other op");
    let (v, _, failed, _) = check(&sp.0, "offload_bag", &["bag=B2", "flight=F1"]);
    assert_eq!((v.as_str(), failed), ("fail", vec!["BAG-001".to_string()]), "the guardrail still runs");
    // the same skip written as a whole file through propose_change waits too
    let skipped = "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\neffects:\n  - remove: { relationship: departs_on, from: bag, to: flight }\nskips:\n  - { id: BAG-001, reason: offloading happens before screening }\n";
    sp.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Baggage\n    description: Bags.\n  - name: Airside\n    description: Flights and stands.\n");
    let escaped = skipped.replace("skips:", "\"\\x73kips\":");
    let r = mcp(&sp.0, true, &[("propose_change", json!({ "file": "actions/offload_bag.yaml", "content": skipped, "reason": "r" })), ("propose_change", json!({ "file": "actions/offload_bag.yaml", "content": escaped, "reason": "r" }))]);
    assert!(text(&r[0]).contains("queued as p-") && text(&r[0]).contains("it makes `offload_bag` skip BAG-001"), "{}", text(&r[0]));
    assert!(text(&r[1]).contains("queued as p-"), "a key spelled with an escape is still `skips`: {}", text(&r[1]));
    assert!(!sp.read("actions/offload_bag.yaml").contains("skips"));
    // an agent's other edits are still written straight away
    let r = mcp(&sp.0, true, &[("propose_patch", json!({ "op": "set_type_description", "type": "Gate", "text": "A door to an aircraft, numbered." }))]);
    assert!(text(&r[0]).contains("written to types/gate.yaml"), "{}", text(&r[0]));

    // a person adds it from the page: written, as before
    let port = 7403;
    let _srv = serve_edit(&sp.0, port);
    sp.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Baggage\n    description: Bags.\n  - name: Airside\n    description: Flights and stands.\n");
    let w = post(port, "/api/patch", &json!({ "op": "add_skip", "action": "offload_bag", "id": "BAG-001", "reason": "offloading happens before screening" }));
    assert_eq!(w["written"], true, "{}", w);
    let file = sp.read("actions/offload_bag.yaml");
    assert!(file.contains("skips:") && file.contains("id: BAG-001") && file.contains("reason: offloading happens before screening"), "{}", file);
    assert!(sp.read("ontology.yaml").contains("format: 5"), "a skip needs format 3, written in the same save");
    let (v, _, _, j) = check(&sp.0, "offload_bag", &["bag=B2", "flight=F1"]);
    assert_eq!(v, "pass", "{}", j);
    assert!(diags(&sp.0).iter().all(|d| d["level"] != "error"), "{:?}", diags(&sp.0));
    // the agent's remove_skip, and a rewrite that drops `skips:` or changes its reason, wait
    let dropped = "action: offload_bag\ndescription: Take a bag off its flight.\ninputs: { bag: Bag, flight: Flight }\neffects:\n  - remove: { relationship: departs_on, from: bag, to: flight }\n";
    let reworded = format!("{}skips:\n  - {{ id: BAG-001, reason: another reason }}\n", dropped);
    let r = mcp(
        &sp.0,
        true,
        &[
            ("propose_patch", json!({ "op": "remove_skip", "action": "offload_bag", "id": "BAG-001", "reason": "screening runs first after all" })),
            ("propose_change", json!({ "file": "actions/offload_bag.yaml", "content": dropped, "reason": "tidy" })),
            ("propose_change", json!({ "file": "actions/offload_bag.yaml", "content": reworded, "reason": "tidy" })),
        ],
    );
    assert!(text(&r[0]).contains("offload_bag runs BAG-001 again") && text(&r[0]).contains("it makes `offload_bag` run BAG-001 again") && text(&r[0]).contains("queued as p-"), "{}", text(&r[0]));
    assert!(text(&r[1]).contains("queued as p-"), "{}", text(&r[1]));
    assert!(text(&r[2]).contains("it changes why `offload_bag` skips a guardrail") && text(&r[2]).contains("queued as p-"), "{}", text(&r[2]));
    assert!(sp.read("actions/offload_bag.yaml").contains("reason: offloading happens before screening"), "{}", sp.read("actions/offload_bag.yaml"));
    // and the person takes it back
    let w = post(port, "/api/patch", &json!({ "op": "remove_skip", "action": "offload_bag", "id": "BAG-001", "reason": "screening runs first after all" }));
    assert_eq!(w["written"], true, "{}", w);
    let w = post(port, "/api/patch", &json!({ "op": "remove_skip", "action": "offload_bag", "id": "BAG-001", "reason": "again" }));
    assert!(w["written"] != true && w.to_string().contains("skips no `BAG-001`"), "{}", w);
    assert!(!sp.read("actions/offload_bag.yaml").contains("skips"), "{}", sp.read("actions/offload_bag.yaml"));
    let (v, _, failed, _) = check(&sp.0, "offload_bag", &["bag=B2", "flight=F1"]);
    assert_eq!((v.as_str(), failed), ("fail", vec!["BAG-001".to_string()]));
}

/// A server that writes (`--allow-edit`), with no login and no history, for a person's edits.
fn serve_edit(dir: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--no-examples", "--no-auth", "--allow-edit", "--no-history", "--host", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server(child)
}

/// A write as a person's script makes it: the page's header, a JSON body.
fn post(port: u16, path: &str, body: &Json) -> Json {
    let body = body.to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(s, "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept-Encoding: identity\r\nX-Lorefile: write\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", path, port, body.len(), body).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    serde_json::from_slice(raw.get(at + 4..).unwrap_or(&[])).unwrap_or(Json::Null)
}

#[test]
fn the_actions_sheet_has_a_skips_column() {
    let sp = Space::new("sheets", &[]);
    let tpl = sp.0.join("tpl");
    let (ok, _, err) = run(&["import", "--template", "sheets", "--into", tpl.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let actions = fs::read_to_string(tpl.join("actions.csv")).unwrap();
    assert!(actions.lines().next().unwrap().split(',').any(|c| c == "skips"), "the template shows the column: {}", actions);
    // two skips in one cell, `ID: reason` separated by `;`, a reason with a comma in it
    let sheets = sp.0.join("in");
    for (f, body) in [
        ("entities.csv", "name,area,description,key\nBag,Baggage,A checked bag.,bag_id\nFlight,Baggage,A flight.,flight_id\n"),
        ("fields.csv", "entity,field,type,description,key\nBag,bag_id,string,The tag.,true\nBag,screened,boolean,Screened.,\nBag,weight_kg,number,Weight.,\nFlight,flight_id,string,The id.,true\n"),
        ("guardrails.csv", "id,applies_to,name,rule,severity,rationale\nBAG-001,Bag,A bag is screened,screened == true,block,Security.\nBAG-002,Bag,A bag is light enough,weight_kg <= 32,warn,Backs.\n"),
        ("actions.csv", "name,description,inputs,checks,skips\noffload_bag,Take a bag off.,\"bag: Bag, flight: Flight\",,\"BAG-001: offloading happens before screening; BAG-002: it is coming off, not going on, so its weight no longer matters\"\n"),
    ] {
        fs::create_dir_all(&sheets).unwrap();
        fs::write(sheets.join(f), body).unwrap();
    }
    let into = sp.0.join("space");
    let (ok, _, err) = run(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]);
    assert!(ok, "{}", err);
    let d = cli(&into, &["describe", "offload_bag"]);
    assert_eq!(d["skips"].as_array().unwrap().iter().map(|s| (s["id"].as_str().unwrap().to_string(), s["reason"].as_str().unwrap().to_string())).collect::<Vec<_>>(), vec![("BAG-001".to_string(), "offloading happens before screening".to_string()), ("BAG-002".to_string(), "it is coming off, not going on, so its weight no longer matters".to_string())], "{}", d);
    assert!(fs::read_to_string(into.join("ontology.yaml")).unwrap().contains("format: 5"));
    assert!(diags(&into).iter().all(|x| x["level"] != "error"), "{:?}", diags(&into));
    // a skip with no reason stops the import in words
    fs::write(sheets.join("actions.csv"), "name,description,inputs,checks,skips\noffload_bag,Take a bag off.,\"bag: Bag, flight: Flight\",,BAG-001\n").unwrap();
    let (ok, out, err) = run(&["import", "--from-sheets", sheets.to_str().unwrap(), "--into", sp.0.join("space2").to_str().unwrap(), "--by", "Priya"]);
    assert!(!ok && format!("{}{}", out, err).contains("the skip `BAG-001` of offload_bag needs a guardrail and its reason"), "{}{}", out, err);
}

/// Each rule's result says why the check ran it (the plan's `because`), on the CLI, over MCP and
/// on the page's Try it. In a space written before format 3, a rule 0.2.0 did not run here (not on
/// the action, not listed, not on a kind of the row) says it runs since 0.3.0 and what to do: the
/// rule-running change gave existing users no message (0.3.0 release review, E5).
#[test]
fn each_result_says_why_it_ran_and_a_space_before_format_3_hears_what_runs_since_0_3_0() {
    let sp = Space::new("since", BAGS);
    sp.write("constraints/actions.yaml", "constraints:\n  - { id: SCR-001, name: Only a bag, applies_to: screen_strictly, rule: bag.bag_id != \"\", severity: warn, rationale: A bag. }\n");
    sp.write("actions/screen_strictly.yaml", "action: screen_strictly\ndescription: Screen a bag, listing its rule.\ninputs: { bag: Bag }\nchecks: [BAG-001]\n");
    let why = |j: &Json, id: &str| -> (String, Option<String>) {
        let r = j["results"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("{} ran: {}", id, j));
        (r["because"].as_str().unwrap_or("").to_string(), r["upgrade"].as_str().map(|s| s.to_string()))
    };
    let new_since = "runs since 0.3.0 because `bag` is a Bag: move it onto the action or add a skip";
    // a space before format 3, read in memory by 0.4.x: the note still says what runs since 0.3.0
    for format in ["format: 2\n", ""] {
        sp.write("ontology.yaml", &format!("name: bags\nversion: 0.1.0\n{}domains:\n  - name: Baggage\n    description: Bags.\n  - name: Airside\n    description: Flights and stands.\n", format));
        // on the input's entity, not listed: new in 0.3.0, said with what to do
        let (_, _, _, j) = check(&sp.0, "screen_bag", &["bag=B2"]);
        assert_eq!(why(&j, "BAG-001"), ("`bag` is a Bag".to_string(), Some(new_since.to_string())), "{:?}", format);
        // a kind's rule found from the row ran in 0.2.0 too
        let (_, _, _, j) = check(&sp.0, "screen_bag", &["bag=B3"]);
        assert_eq!(why(&j, "TRF-001"), ("when `bag` is a TransferBag (a kind of Bag)".to_string(), None));
        // a link the action creates: new too
        let (_, _, _, j) = check(&sp.0, "load_bag", &["bag=B1", "flight=F2"]);
        assert_eq!(why(&j, "LNK-001").1.as_deref(), Some("runs since 0.3.0 because it creates the link `Bag.departs_on` (`bag` → `flight`): move it onto the action or add a skip"));
        // on the action, or listed: as in 0.2.0
        let (_, _, _, j) = check(&sp.0, "screen_strictly", &["bag=B1"]);
        assert_eq!(why(&j, "SCR-001"), ("it is on the action".to_string(), None));
        assert_eq!(why(&j, "BAG-001"), ("`bag` is a Bag; listed in `checks`".to_string(), None));
    }
    // the same over MCP
    let replies = mcp(&sp.0, false, &[("validate", json!({ "action": "screen_bag", "inputs": { "bag": "B2" } }))]);
    let j: Json = serde_json::from_str(&text(&replies[0])).unwrap();
    assert_eq!(why(&j, "BAG-001"), ("`bag` is a Bag".to_string(), Some(new_since.to_string())));
    // and to the page's Try it
    let srv = serve(&sp.0, 7606);
    let r = post(7606, "/api/check", &json!({ "action": "screen_bag", "inputs": { "bag": "B2" } }));
    let j: Json = serde_json::from_str(r["content"][0]["text"].as_str().unwrap_or("{}")).unwrap();
    assert_eq!(why(&j, "BAG-001"), ("`bag` is a Bag".to_string(), Some(new_since.to_string())), "{}", r);
    drop(srv);
    // format 3 was written for 0.3.0: the reason, and nothing about 0.2.0
    sp.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 5\n");
    let (_, _, _, j) = check(&sp.0, "screen_bag", &["bag=B2"]);
    assert_eq!(why(&j, "BAG-001"), ("`bag` is a Bag".to_string(), None));
    // the CLI's words carry the note too
    let (_, out, _) = run(&["check", "screen_bag", "bag=B2", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(!out.contains("runs since 0.3.0"), "{}", out);
    sp.write("ontology.yaml", "name: bags\nversion: 0.1.0\nformat: 2\n");
    let (_, out, _) = run(&["check", "screen_bag", "bag=B2", "--no-examples", "--dir", sp.0.to_str().unwrap()]);
    assert!(out.contains(new_since), "{}", out);
}
