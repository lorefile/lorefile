//! Areas as people review them (screen-gaps batch 4), end to end with the real binary: an area's
//! owner and reviewer through the format (format 3), `validate` (W131, W119, W118), the edit ops,
//! People's rename, the sheets, Ossie and RDF, and `describe`/`summary`; the review board, compared
//! with Accept this area's preview for every area, before and after accepting a sub-area; the
//! approvers People counts; "In use, not reviewed" by area; and the MCP twin of each.
//!
//! The space is imported from sheets, as the airport example was: everything graded "proposed",
//! "imported by drafting agent". Two areas with two sub-areas each, and a metric and a word that
//! belong to no area.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-areas-review-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn lorefile(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// `lorefile <args> --dir <dir> --json` as JSON.
fn cli(dir: &Path, args: &[&str]) -> Json {
    let mut a: Vec<&str> = args.to_vec();
    a.extend(["--dir", dir.to_str().unwrap(), "--no-examples", "--json"]);
    let (_, out, err) = lorefile(&a);
    serde_json::from_str(&out).unwrap_or_else(|_| panic!("not JSON: {}{}", out, err))
}

/// The codes `validate` gives, with their messages.
fn codes(dir: &Path, code: &str) -> Vec<String> {
    let j = cli(dir, &["validate"]);
    j["diagnostics"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(root: &Path, port: u16, extra: &[&str]) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-auth", "--no-examples"])
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Server { child, port }
}

/// One request: (status, body as JSON).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(300))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&bytes) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

/// The body of a chunked reply, put back together from the reply's raw bytes. The chunks are joined as
/// bytes before they are read as text, so a chunk that ends inside a character (a long answer with "…"
/// or "·" in it) never breaks the text.
fn dechunk(reply: &[u8]) -> String {
    let start = reply.windows(4).position(|w| w == b"\r\n\r\n").map_or(reply.len(), |i| i + 4);
    let (mut out, mut rest) = (Vec::new(), &reply[start..]);
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn get(port: u16, path: &str) -> Json {
    http(port, "GET", path, &[], None).1
}

/// A write from a script (straight to main, no draft), in this person's name.
fn write(port: u16, path: &str, who: &str, body: Json) -> Json {
    let mut body = body;
    body["by"] = json!(who);
    http(port, "POST", path, &[("X-Lorefile", "write")], Some(&body)).1
}

/// An MCP tool call through the page's tool runner: the reply's text.
fn tool(port: u16, name: &str, args: Json) -> String {
    let r = http(port, "POST", "/api/tool", &[("X-Lorefile", "write")], Some(&json!({ "name": name, "arguments": args }))).1;
    r["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn enc(s: &str) -> String {
    s.replace(' ', "%20").replace('/', "%2F")
}

// ---------------------------------------------------------------------------
// The sheets: Airside (Stands, Runways) and Baggage (Screening, Reclaim)
// ---------------------------------------------------------------------------

const SHEETS: [(&str, &str); 11] = [
    ("space.csv", "name,version,description\nairside,0.1.0,A small airport for testing the review board.\n"),
    // Baggage names its owner and reviewer; Screening its own reviewer; Airside / Runways its owner
    ("areas.csv", "area,sub_area,description,owner,reviewer\nAirside,,The airfield.,,\nAirside,Stands,Where aircraft park.,,\nAirside,Runways,Where aircraft land.,Airfield lead,\nBaggage,,Bags.,Baggage operations manager,Baggage lead\nBaggage,Screening,Bags screened under the terminal.,,Screening lead\nBaggage,Reclaim,Bags back to passengers.,,\n"),
    ("sources.csv", "connection,kind,description\naodb,postgres,The airport operational database.\nbhs,postgres,The baggage handling system.\n"),
    ("entities.csv", "name,area,description,owner,source,table,key\nStand,Airside / Stands,One place an aircraft parks.,Apron lead,aodb,stands,stand_id\nRunway,Airside / Runways,One strip aircraft land on.,Airfield lead,aodb,runways,runway_id\nBag,Baggage / Screening,One checked bag.,Baggage lead,bhs,bags,bag_tag\nScreeningResult,Baggage / Screening,One machine's verdict on one bag.,Baggage lead,bhs,screenings,result_id\nReclaimBelt,Baggage / Reclaim,One belt bags come back on.,Baggage lead,bhs,belts,belt_id\n"),
    ("fields.csv", "entity,field,type,description,key\nStand,stand_id,string,The stand's code,true\nStand,status,string,Open or closed,\nRunway,runway_id,string,The runway's designator,true\nBag,bag_tag,string,The bag's tag number,true\nBag,weight_kg,number,Weight in kg,\nScreeningResult,result_id,string,The result's id,true\nScreeningResult,cleared,boolean,True when cleared,\nReclaimBelt,belt_id,string,The belt's number,true\nReclaimBelt,open,boolean,True while running,\n"),
    ("links.csv", "from,name,to,cardinality,description\nStand,nearest_runway,Runway,many-to-one,The runway its aircraft use\nScreeningResult,of_bag,Bag,many-to-one,The bag it screened\nReclaimBelt,near_stand,Stand,many-to-one,The stand whose bags come here\n"),
    ("guardrails.csv", "id,applies_to,name,rule,severity,rationale,owner\nSTA-001,Stand,A stand must be open,\"status == \"\"open\"\"\",block,Aircraft can't park on a closed stand.,Apron lead\nRWY-001,Runway,A runway has a designator,\"runway_id != \"\"\"\"\",block,Pilots read it.,Airfield lead\nBAG-001,Bag,A bag weighs something,weight_kg > 0,warn,A scale can't read zero.,Baggage lead\nREC-001,ReclaimBelt,A belt runs,open == true,warn,Bags need a belt.,Baggage lead\n"),
    // approvers: one plain, one with a condition and a second clause, one that names nobody
    ("actions.csv", "name,description,inputs,approval\nclose_stand,Close one stand.,stand: Stand,Apron lead above 2 hours; the Airfield duty manager at night\nclose_belt,Close one reclaim belt.,belt: ReclaimBelt,Baggage operations manager\nreopen_belt,Open one reclaim belt.,belt: ReclaimBelt,Nobody; the Baggage lead is notified\n"),
    ("words.csv", "term,means,description\nbay,Stand,What pilots call a stand.\ntag,Bag,A bag by its tag.\ncarousel,ReclaimBelt,What passengers call a reclaim belt.\nOTP,on_time_departures,On-time performance.\n"),
    ("metrics.csv", "name,description,connection,table_or_tool,filter,measure,grain,basis,owner\nbags_cleared,\"Bags cleared by screening, per day.\",bhs,screenings,cleared = true,count distinct result_id,day,transactional,Baggage lead\non_time_departures,\"Departures on time, per day.\",aodb,departure_log,on_time = true,count(*),day,transactional,Airfield lead\n"),
    ("instances.csv", "entity,row,field,value\n"),
];

/// Every area the board has, in the space's order.
const AREAS: [&str; 6] = ["Airside", "Airside / Stands", "Airside / Runways", "Baggage", "Baggage / Screening", "Baggage / Reclaim"];

/// The sheets imported into a new folder: every definition graded proposed, by the drafting agent.
fn imported(s: &Path) -> PathBuf {
    let sh = s.join("sheets");
    fs::create_dir_all(&sh).unwrap();
    for (f, t) in SHEETS {
        fs::write(sh.join(f), t).unwrap();
    }
    let into = s.join("airside");
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sh.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "drafting agent"]);
    assert!(ok, "{}{}", out, err);
    into
}

/// A served copy of the imported space, its history started (`--allow-edit`).
fn served(s: &Path, port: u16) -> (PathBuf, Server) {
    let dir = imported(s);
    let srv = serve(&dir, port, &["--allow-edit"]);
    (dir, srv)
}

/// The board's row for an area.
fn row(board: &Json, area: &str) -> Json {
    board["areas"].as_array().unwrap().iter().find(|r| r["area"] == area).cloned().unwrap_or_else(|| panic!("no row for {}: {}", area, board))
}

// ---------------------------------------------------------------------------
// Area stewards: the format, validate, the sheets, Ossie, RDF, describe
// ---------------------------------------------------------------------------

#[test]
fn an_areas_owner_and_reviewer_come_in_from_the_sheets_need_format_3_and_travel_through_ossie_and_rdf() {
    let s = scratch("format");
    let dir = imported(&s);
    let y = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(y.contains("format: 5"), "{}", y);
    for want in ["owner: Baggage operations manager", "reviewer: Baggage lead", "reviewer: Screening lead", "owner: Airfield lead"] {
        assert!(y.contains(want), "{} missing:\n{}", want, y);
    }
    assert!(codes(&dir, "W131").is_empty() && codes(&dir, "W118").is_empty(), "{:?}", cli(&dir, &["validate"]));

    // describe: an area by its name, its own stewards and, for a sub-area, its area's
    let b = cli(&dir, &["describe", "Baggage"]);
    assert_eq!((b["kind"].as_str(), b["owner"].as_str(), b["reviewer"].as_str()), (Some("area"), Some("Baggage operations manager"), Some("Baggage lead")), "{}", b);
    let sc = cli(&dir, &["describe", "Baggage / Screening"]);
    assert_eq!((sc["owner"].as_str(), sc["owner_from"].as_str(), sc["reviewer"].as_str(), sc.get("reviewer_from")), (Some("Baggage operations manager"), Some("Baggage"), Some("Screening lead"), None), "{}", sc);
    assert_eq!(cli(&dir, &["describe", "Bag"])["kind"], "type", "an entity of that name still wins");

    // a hand edit: an address is no name (W131); without `format:` the space reads as format 1 (W157)
    let bad = y.replace("reviewer: Baggage lead", "reviewer: baggage@airport.example").replace("format: 5\n", "");
    fs::write(dir.join("ontology.yaml"), &bad).unwrap();
    let w131 = codes(&dir, "W131");
    assert!(w131.iter().any(|m| m.contains("area Baggage: reviewer `baggage@airport.example`") && m.contains("names, not addresses")), "{:?}", w131);
    assert!(codes(&dir, "W118").is_empty() && codes(&dir, "W157").len() == 1, "{:?}", codes(&dir, "W157"));
    fs::write(dir.join("ontology.yaml"), &y).unwrap();

    // Ossie: in Lorefile's own part, and back
    let out_dir = s.join("ossie");
    let (ok, _, err) = lorefile(&["export", "--ossie", "--no-examples", "--dir", dir.to_str().unwrap(), "--out", out_dir.to_str().unwrap()]);
    assert!(ok, "{}", err);
    let sm = fs::read_dir(&out_dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(".semantic_model.yaml")).unwrap();
    let back = s.join("from-ossie");
    let (ok, out, err) = lorefile(&["import", "--from-ossie", sm.to_str().unwrap(), "--into", back.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    let by = fs::read_to_string(back.join("ontology.yaml")).unwrap();
    assert!(by.contains("format: 5") && by.contains("reviewer: Screening lead") && by.contains("owner: Baggage operations manager"), "{}", by);

    // RDF: literals on the area's concept scheme (a sub-area's inside its definition), and back;
    // the W3C bridge needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        let ttl = s.join("space.ttl");
        let (ok, _, err) = lorefile(&["export", "--rdf", "--no-examples", "--dir", dir.to_str().unwrap(), "--out", ttl.to_str().unwrap()]);
        assert!(ok, "{}", err);
        let back = s.join("from-rdf");
        let (ok, out, err) = lorefile(&["import", "--from-rdf", ttl.to_str().unwrap(), "--into", back.to_str().unwrap()]);
        assert!(ok, "{}{}", out, err);
        let b2 = cli(&back, &["describe", "Baggage / Screening"]);
        assert_eq!((b2["owner"].as_str(), b2["reviewer"].as_str()), (Some("Baggage operations manager"), Some("Screening lead")), "{}", b2);
    }
}

#[test]
fn the_ops_set_an_areas_owner_and_reviewer_write_format_3_and_peoples_rename_rewrites_them() {
    if !has_git() {
        return;
    }
    // a plain space with one area and no format: the first steward brings format 3
    let s = scratch("ops");
    let dir = s.join("plain");
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: plain\nformat: 5\nversion: 0.1.0\n# the areas\nareas:\n  - name: Sales\n    description: Selling.\n    entities: [Order]\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: The id }\n").unwrap();
    let srv = serve(&dir, 7920, &["--allow-edit"]);
    let r = write(srv.port, "/api/patch", "Priya", json!({ "op": "set_area_steward", "area": "sales", "owner": "Sales ops lead", "reviewer": "Priya" }));
    assert_eq!(r["written"], true, "{}", r);
    let y = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(y.contains("format: 5") && y.contains("owner: Sales ops lead") && y.contains("reviewer: Priya") && y.contains("# the areas"), "{}", y);
    assert!(r["summary"].as_str().unwrap().contains("made Sales ops lead the owner of the area Sales"), "{}", r);

    // names only: an address, an agent, nothing at all are refused in words
    for (body, want) in [
        (json!({ "op": "set_area_steward", "area": "Sales", "owner": "sales@shop.example" }), "names, not addresses"),
        (json!({ "op": "set_area_steward", "area": "Sales", "reviewer": "my agent" }), "never an agent"),
        (json!({ "op": "set_area_steward", "area": "Sales" }), "needs `owner`, `reviewer` or both"),
        (json!({ "op": "set_area_steward", "area": "Nowhere", "owner": "Priya" }), "no area called Nowhere"),
    ] {
        let r = write(srv.port, "/api/patch", "Priya", body);
        assert!(r["written"] != true && r.to_string().contains(want), "{} → {}", want, r);
    }
    // set_owner takes an area, as it takes a source
    let r = write(srv.port, "/api/patch", "Priya", json!({ "op": "set_owner", "kind": "area", "name": "Sales", "owner": "Sales team" }));
    assert_eq!(r["written"], true, "{}", r);
    assert!(fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("owner: Sales team"));

    // People: they own and review; a rename rewrites the reviewer line and keeps the rest
    let people = get(srv.port, "/api/people");
    let priya = people["people"].as_array().unwrap().iter().find(|p| p["name"] == "Priya").cloned().unwrap();
    assert_eq!(priya["owns"]["reviews"], json!(["Sales"]), "{}", priya);
    assert_eq!(priya["does_words"], "reviews 1 area", "{}", priya);
    let plan = get(srv.port, "/api/people/plan?from=Priya&to=Priya%20Shah");
    assert_eq!(plan["counts_words"], "1 area reviewer", "{}", plan);
    let r = write(srv.port, "/api/people", "Vinay", json!({ "op": "rename", "from": "Priya", "to": "Priya Shah" }));
    assert_eq!(r["written"], true, "{}", r);
    let y = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(y.contains("reviewer: Priya Shah") && y.contains("owner: Sales team") && y.contains("# the areas"), "{}", y);
    // an empty one removes it
    let r = write(srv.port, "/api/patch", "Vinay", json!({ "op": "set_area_steward", "area": "Sales", "reviewer": "" }));
    assert_eq!(r["written"], true, "{}", r);
    assert!(!fs::read_to_string(dir.join("ontology.yaml")).unwrap().contains("reviewer:"));

    // an agent says it the same way, over MCP (queued or written as the server allows)
    let t = tool(srv.port, "propose_patch", json!({ "op": "set_area_steward", "area": "Sales", "reviewer": "Sam", "reason": "Sam reads sales" }));
    assert!(t.contains("Sam") && !t.contains("unknown op"), "{}", t);
}

// ---------------------------------------------------------------------------
// The review board, and its MCP twins
// ---------------------------------------------------------------------------

#[test]
fn the_board_counts_what_accept_this_area_would_take_before_and_after_accepting_a_sub_area() {
    if !has_git() {
        return;
    }
    let s = scratch("board");
    let (_dir, srv) = served(&s, 7921);
    let port = srv.port;
    let compare = |board: &Json| {
        for a in AREAS {
            let r = row(board, a);
            let p = get(port, &format!("/api/trust/area?area={}", enc(a)));
            assert_eq!(r["take"], p["take"], "{}: take", a);
            assert_eq!(r["proposed"], p["proposed"], "{}: proposed", a);
            assert_eq!(r["ungraded"], p["ungraded"], "{}: ungraded", a);
            assert_eq!(r["accepted"], p["already"]["accepted"], "{}: accepted", a);
            assert_eq!(r["checked"], p["already"]["checked"], "{}: checked", a);
            assert_eq!(r["changed"], p["left_count"], "{}: changed", a);
            assert_eq!(r["total"].as_u64().unwrap(), ["take", "left_count"].iter().map(|k| p[*k].as_u64().unwrap()).sum::<u64>() + p["already"]["accepted"].as_u64().unwrap() + p["already"]["checked"].as_u64().unwrap(), "{}: total", a);
        }
        assert_eq!(board["outside"], get(port, "/api/trust/area?area=Baggage")["outside"], "in no area");
    };
    let before = get(port, "/api/areas");
    compare(&before);
    let bag = row(&before, "Baggage");
    assert!(bag["total"].as_u64().unwrap() > 0 && bag["done"] == 0, "{}", bag);
    assert_eq!((bag["owner"].as_str(), bag["reviewer"].as_str()), (Some("Baggage operations manager"), Some("Baggage lead")));
    assert_eq!(row(&before, "Baggage / Reclaim")["owner_from"], "Baggage");
    assert_eq!(row(&before, "Baggage / Screening")["entities"], 2);
    assert!(bag["words"].as_str().unwrap().starts_with(&format!("0 of {} accepted", bag["total"])), "{}", bag);

    // MCP: list(kind="area") says each area's review and stewards; summary(area) and describe say it too
    let l = tool(port, "list", json!({ "kind": "area" }));
    assert!(l.contains("Baggage / Screening (2 entities") && l.contains(&format!("review: 0 of {} accepted", row(&before, "Baggage / Screening")["total"])) && l.contains("reviewer Screening lead"), "{}", l);
    let only = tool(port, "list", json!({ "kind": "area", "owner": "screening lead" }));
    assert!(only.contains("Baggage / Screening") && !only.contains("Baggage / Reclaim"), "{}", only);
    let sm = tool(port, "summary", json!({ "area": "Baggage" }));
    assert!(sm.contains(&format!("Review of Baggage: 0 of {} accepted", bag["total"])) && sm.contains("owner Baggage operations manager · reviewer Baggage lead"), "{}", sm);
    let d: Json = serde_json::from_str(&tool(port, "describe", json!({ "name": "Baggage" }))).unwrap();
    assert_eq!((d["kind"].as_str(), d["review"]["total"].clone()), (Some("area"), bag["total"].clone()), "{}", d);
    assert!(d["guardrails"].as_u64().unwrap() >= 2 && d["links"]["out"].as_array().unwrap().iter().any(|x| x["area"] == "Airside"), "{}", d);
    assert_eq!(get(port, "/api/area?area=Baggage")["review"]["total"], bag["total"], "the page's card asks the same");

    // a person accepts one sub-area: it is done, its area counts it, the other is untouched
    let r = write(port, "/api/trust", "Priya", json!({ "op": "accept_area", "area": "Baggage / Screening" }));
    assert_eq!(r["written"], true, "{}", r);
    let after = get(port, "/api/areas");
    compare(&after);
    let sc = row(&after, "Baggage / Screening");
    assert_eq!((sc["done"].clone(), sc["left"].clone()), (sc["total"].clone(), json!(0)), "{}", sc);
    assert_eq!(sc["last"]["by"], "Priya");
    assert!(sc["by_words"].as_str().unwrap().starts_with("by Priya, last on"), "{}", sc);
    assert_eq!(sc["accepted_as_area"]["by"], "Priya", "from the activity log: {}", sc);
    let bag2 = row(&after, "Baggage");
    assert_eq!(bag2["done"], sc["total"], "{}", bag2);
    assert_eq!(row(&after, "Baggage / Reclaim")["done"], 0);
    assert!(tool(port, "list", json!({ "kind": "area", "q": "screening" })).contains(&format!("review: {} of {} accepted by Priya", sc["total"], sc["total"])));
}

#[test]
fn in_use_not_reviewed_comes_by_area_with_a_filter() {
    let s = scratch("inuse");
    let dir = imported(&s);
    let srv = serve(&dir, 7922, &[]);
    let g = get(srv.port, "/api/list?kind=graded&review=1&groups=1&limit=500");
    let total = g["total"].as_u64().unwrap();
    assert!(total > 0, "{}", g);
    let groups = g["groups"].as_array().unwrap();
    let count = |a: &str| groups.iter().find(|x| x["area"] == a).map(|x| x["count"].as_u64().unwrap()).unwrap_or(0);
    // each group's rows are what the area filter lists, and what Accept this area would take there
    for a in AREAS {
        let l = get(srv.port, &format!("/api/list?kind=graded&review=1&area={}&limit=500", enc(a)));
        assert_eq!(l["total"].as_u64().unwrap(), count(a), "{}", a);
        assert!(l["rows"].as_array().unwrap().iter().all(|r| r["areas"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with(a.split(" / ").next().unwrap()))), "{}", a);
        assert_eq!(count(a), get(srv.port, &format!("/api/trust/area?area={}", enc(a)))["proposed"].as_u64().unwrap(), "{}", a);
    }
    assert_eq!(count("Baggage"), count("Baggage / Screening") + count("Baggage / Reclaim"), "a top area holds its sub-areas");
    let none = get(srv.port, "/api/list?kind=graded&review=1&outside=1&limit=500");
    assert_eq!(none["total"], g["outside"]);
    assert!(none["rows"].as_array().unwrap().iter().any(|r| r["name"] == "on_time_departures"), "{}", none);
    assert_eq!(count("Airside") + count("Baggage") + g["outside"].as_u64().unwrap(), total, "every item once: in one area or in none");
    // a wrong area is refused with the nearest names
    let (code, e) = http(srv.port, "GET", "/api/list?kind=graded&review=1&area=Bagage", &[], None);
    assert!(code == 400 && e.to_string().contains("Baggage"), "{} {}", code, e);
}

// ---------------------------------------------------------------------------
// Approvers
// ---------------------------------------------------------------------------

#[test]
fn people_count_who_approves_which_actions_and_an_agent_lists_them() {
    let s = scratch("approvers");
    let dir = imported(&s);
    let srv = serve(&dir, 7923, &[]);
    let people = get(srv.port, "/api/people");
    let find = |n: &str| people["people"].as_array().unwrap().iter().find(|p| p["name"] == n).cloned().unwrap_or_else(|| panic!("no {} in {}", n, people));
    assert_eq!(find("Apron lead")["approves"], json!(["close_stand"]));
    assert_eq!(find("Airfield duty manager")["approves"], json!(["close_stand"]), "the second clause, its article and condition cut");
    let bom = find("Baggage operations manager");
    assert_eq!(bom["approves"], json!(["close_belt"]));
    assert_eq!(bom["does_words"], "owns 1 area · approves 1 action", "{}", bom);
    // "Nobody; the Baggage lead is notified": nobody approves, and being told is not approving
    assert!(find("Baggage lead").get("approves").is_none(), "{}", find("Baggage lead"));

    // the same over MCP and the page's list: list(kind="action", approver=…)
    let l = tool(srv.port, "list", json!({ "kind": "action", "approver": "baggage operations" }));
    assert!(l.contains("close_belt") && !l.contains("close_stand") && !l.contains("reopen_belt"), "{}", l);
    let a = get(srv.port, "/api/list?kind=action&approver=Airfield%20duty");
    assert_eq!(a["rows"].as_array().unwrap().iter().map(|r| r["action"].as_str().unwrap_or("")).collect::<Vec<_>>(), vec!["close_stand"], "{}", a);
    assert!(tool(srv.port, "list", json!({ "kind": "guardrail", "approver": "x" })).contains("approver applies to actions"));
}
