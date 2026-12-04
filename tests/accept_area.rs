//! Accept this area (the airport spec's decision 11: an area becomes accepted when a named person
//! has read it), end to end with the real binary: one write graded "accepted" by that person,
//! holding exactly what the big review puts in the same area; a sub-area alone, a top area with
//! its sub-areas; what changed since a person graded it left and counted; the refusals; drafts and
//! history as Vouch for all has them; Undo from History; and `lorefile trust accept --area`.
//!
//! The space is imported from sheets, as the airport example was: everything graded "proposed",
//! "imported by drafting agent". Two areas with two sub-areas each, linked to each other in a
//! circle, one field set and one source each read by two sub-areas, and a metric and a word that
//! belong to no area.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-accept-area-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn lorefile(args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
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
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-auth"])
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
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(rest) } else { rest.to_string() };
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

fn dechunk(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// A write from the page, as this person (the page sends its name in the header and the body).
fn page(port: u16, path: &str, who: &str, body: Json) -> (u16, Json) {
    let mut body = body;
    if !who.is_empty() {
        body["by"] = json!(who);
    }
    let headers: Vec<(&str, &str)> = if who.is_empty() { vec![("X-Lorefile", "page")] } else { vec![("X-Lorefile", "page"), ("X-Lorefile-Me", who)] };
    http(port, "POST", path, &headers, Some(&body))
}

fn get(port: u16, path: &str) -> (u16, Json) {
    http(port, "GET", path, &[("X-Lorefile-Me", "Vinay")], None)
}

fn enc(s: &str) -> String {
    s.replace(' ', "%20").replace('/', "%2F")
}

// ---------------------------------------------------------------------------
// The sheets: Airside (Stands, Runways) and Baggage (Screening, Reclaim)
// ---------------------------------------------------------------------------

const SHEETS: [(&str, &str); 12] = [
    ("space.csv", "name,version,description\nairside,0.1.0,A small airport for testing Accept this area.\n"),
    ("areas.csv", "area,sub_area,description,owner\nAirside,Stands,Where aircraft park.,Apron lead\nAirside,Runways,Where aircraft land and take off.,Airfield lead\nBaggage,Screening,Bags screened under the terminal.,Baggage lead\nBaggage,Reclaim,Bags back to passengers.,Baggage lead\n"),
    ("sources.csv", "connection,kind,description\naodb,postgres,The airport operational database.\nbhs,postgres,The baggage handling system.\n"),
    ("field_sets.csv", "set,field,type,description\naudit,recorded_at,datetime,When the record was written\n"),
    ("entities.csv", "name,area,description,owner,source,table,key,includes\nStand,Airside / Stands,One place an aircraft parks.,Apron lead,aodb,stands,stand_id,audit\nStandAllocation,Airside / Stands,One flight given one stand.,Apron lead,aodb,allocations,allocation_id,\nRunway,Airside / Runways,One strip aircraft land on.,Airfield lead,aodb,runways,runway_id,\nBag,Baggage / Screening,One checked bag.,Baggage lead,bhs,bags,bag_tag,audit\nScreeningResult,Baggage / Screening,One machine's verdict on one bag.,Baggage lead,bhs,screenings,result_id,\nReclaimBelt,Baggage / Reclaim,One belt bags come back on.,Baggage lead,bhs,belts,belt_id,\n"),
    ("fields.csv", "entity,field,type,description,key\nStand,stand_id,string,The stand's code,true\nStand,status,string,Open or closed,\nStandAllocation,allocation_id,string,The allocation's id,true\nStandAllocation,minutes,integer,Minutes on stand,\nRunway,runway_id,string,The runway's designator,true\nBag,bag_tag,string,The bag's tag number,true\nBag,weight_kg,number,Weight in kg,\nScreeningResult,result_id,string,The result's id,true\nScreeningResult,cleared,boolean,True when cleared,\nReclaimBelt,belt_id,string,The belt's number,true\nReclaimBelt,open,boolean,True while running,\n"),
    // a circle: Stands → Runways, Screening, Reclaim → Stands and back
    ("links.csv", "from,name,to,cardinality,description\nStandAllocation,on_stand,Stand,many-to-one,The stand it uses\nStand,nearest_runway,Runway,many-to-one,The runway its aircraft use\nScreeningResult,of_bag,Bag,many-to-one,The bag it screened\nReclaimBelt,near_stand,Stand,many-to-one,The stand whose bags come here\nStand,reclaim_belt,ReclaimBelt,many-to-one,Where its arriving bags go\n"),
    // on an entity, on a bare link, on an action, on a qualified link
    ("guardrails.csv", "id,applies_to,name,rule,severity,rationale,owner\nSTA-001,Stand,A stand must be open,\"status == \"\"open\"\"\",block,Aircraft can't park on a closed stand.,Apron lead\nSTA-002,on_stand,An allocation lasts a while,stand_allocation.minutes > 0,warn,Zero minutes is a typo.,Apron lead\nRWY-001,Runway,A runway has a designator,\"runway_id != \"\"\"\"\",block,Pilots read it.,Airfield lead\nBAG-001,Bag,A bag weighs something,weight_kg > 0,warn,A scale can't read zero.,Baggage lead\nBAG-002,close_belt,Only an open belt is closed,belt.open == true,warn,Closing a closed belt does nothing.,Baggage lead\nREC-001,ReclaimBelt.near_stand,A belt's stand is open,\"stand.status == \"\"open\"\"\",warn,Bags need an open stand.,Baggage lead\n"),
    ("actions.csv", "name,description,inputs,checks,approval,side_effects\nclose_stand,Close one stand.,stand: Stand,STA-001,Apron lead,The stand shows as closed.\nclose_belt,Close one reclaim belt.,belt: ReclaimBelt,BAG-002,Baggage lead,Bags go to another belt.\n"),
    // OTP means a metric, not an entity: in no area
    ("words.csv", "term,means,description\nbay,Stand,What pilots call a stand.\nstrip,Runway,What ramp staff call a runway.\ntag,Bag,A bag by its tag.\ncarousel,ReclaimBelt,What passengers call a reclaim belt.\nOTP,on_time_departures,On-time performance.\n"),
    // on_time_departures counts a table no entity is bound to: in no area
    ("metrics.csv", "name,description,connection,table_or_tool,filter,measure,grain,basis,owner\nstands_in_use,\"Stands in use, per day.\",aodb,stands,status = 'open',count distinct stand_id,day,transactional,Apron lead\nbags_cleared,\"Bags cleared by screening, per day.\",bhs,screenings,cleared = true,count distinct result_id,day,transactional,Baggage lead\non_time_departures,\"Departures on time, per day.\",aodb,departure_log,on_time = true,count(*),day,transactional,Airfield lead\n"),
    ("instances.csv", "entity,row,field,value\n"),
];

const LEAVES: [&str; 4] = ["Airside / Stands", "Airside / Runways", "Baggage / Screening", "Baggage / Reclaim"];

fn sheets(s: &Path) -> PathBuf {
    let d = s.join("sheets");
    fs::create_dir_all(&d).unwrap();
    for (f, t) in SHEETS {
        fs::write(d.join(f), t).unwrap();
    }
    d
}

/// The sheets imported into a new folder: every definition graded proposed, by the drafting agent.
fn imported(s: &Path, into: &Path) {
    let sh = sheets(s);
    let (ok, _, err) = lorefile(&["import", "--from-sheets", sh.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "drafting agent"]);
    assert!(ok, "{}", err);
}

/// trust.yaml as name → its line, per kind ("guardrails:STA-001" → "{ grade: proposed, … }").
fn trust_lines(dir: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(dir.join("trust.yaml")).unwrap_or_default();
    let mut out = BTreeMap::new();
    let mut kind = String::new();
    for line in text.lines() {
        if let Some(k) = line.strip_prefix("  ").filter(|l| !l.starts_with(' ') && l.ends_with(':')) {
            kind = k.trim_end_matches(':').to_string();
        } else if let Some(rest) = line.strip_prefix("    ") {
            if let Some((name, v)) = rest.split_once(": ") {
                out.insert(format!("{}:{}", kind, name.trim_matches('"')), v.to_string());
            }
        }
    }
    out
}

/// The trust.yaml section of a grade kind.
fn section(kind: &str) -> &'static str {
    match kind {
        "binding" => "bindings",
        "guardrail" => "guardrails",
        "metric" => "metrics",
        _ => "terms",
    }
}

/// What `lorefile trust accept --area … --dry-run --json` would accept: "kind:name".
fn plan_names(dir: &Path, area: &str) -> (Json, BTreeSet<String>) {
    let (ok, out, err) = lorefile(&["--dir", dir.to_str().unwrap(), "--no-examples", "--json", "trust", "accept", "--area", area, "--dry-run"]);
    assert!(ok, "{}{}", out, err);
    let j: Json = serde_json::from_str(&out).unwrap_or_else(|_| panic!("not JSON: {}", out));
    let names = j["names"].as_array().unwrap().iter().map(|n| format!("{}:{}", n["kind"].as_str().unwrap(), n["name"].as_str().unwrap())).collect();
    (j, names)
}

// ---------------------------------------------------------------------------

#[test]
fn an_area_takes_what_the_big_review_puts_in_it_and_nothing_outside_changes() {
    if !has_git() {
        return;
    }
    let s = scratch("same");
    let root = s.join("spaces");
    let fresh = root.join("fresh");
    imported(&s, &fresh);
    // the same sheets onto the starter: one import waiting, whose big review cuts it by area
    let review = root.join("review");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), &review);
    let _ = fs::remove_dir_all(review.join("templates"));
    let srv = serve(&root, 7940, &["--no-examples", "--allow-edit"]);
    let port = srv.port;
    assert!(fresh.join(".git").exists() && review.join(".git").exists(), "history started at start-up");
    let (ok, _, err) = lorefile(&["import", "--from-sheets", s.join("sheets").to_str().unwrap(), "--into", review.to_str().unwrap(), "--by", "drafting agent"]);
    assert!(ok && err.contains("imports/"), "{}", err);
    let id = fs::read_dir(review.join(".lorefile/proposals")).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().map(|x| x == "json").unwrap_or(false)).map(|p| p.file_stem().unwrap().to_string_lossy().to_string()).unwrap();

    // every sub-area: the same names as the review's group for it, of the kinds that carry a grade
    let mut by_leaf: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for leaf in LEAVES {
        let (status, cards) = get(port, &format!("/s/review/api/proposals/{}/changes?group={}&limit=500", id, enc(&format!("area:{}", leaf))));
        assert_eq!(status, 200, "{}", cards);
        let mut big = BTreeSet::new();
        for g in cards["groups"].as_array().unwrap() {
            for c in g["changes"].as_array().unwrap() {
                let kind = match c["kind"].as_str().unwrap() {
                    // an entity's grade is its source's: every entity here has one
                    "entity" => "binding",
                    "rule" => "guardrail",
                    "metric" => "metric",
                    "word" => "term",
                    _ => continue,
                };
                big.insert(format!("{}:{}", kind, c["name"].as_str().unwrap()));
            }
        }
        let (j, mine) = plan_names(&fresh, leaf);
        assert!(!mine.is_empty(), "{} holds something", leaf);
        assert_eq!(mine, big, "{}: Accept this area and the big review's group hold the same", leaf);
        assert_eq!(j["take"].as_u64().unwrap() as usize, mine.len());
        by_leaf.insert(leaf, mine);
    }
    // the guardrails on a link, a qualified link and an action land where the review puts them
    assert!(by_leaf["Airside / Stands"].contains("guardrail:STA-002") && by_leaf["Baggage / Reclaim"].contains("guardrail:REC-001") && by_leaf["Baggage / Reclaim"].contains("guardrail:BAG-002"), "{:?}", by_leaf);
    // a top area is its sub-areas, and the metric and word about no entity are in none
    for top in ["Airside", "Baggage"] {
        let (j, mine) = plan_names(&fresh, top);
        let union: BTreeSet<String> = by_leaf.iter().filter(|(l, _)| l.starts_with(&format!("{} / ", top))).flat_map(|(_, v)| v.iter().cloned()).collect();
        assert_eq!(mine, union, "{} covers its sub-areas", top);
        assert_eq!(j["subs"].as_array().unwrap().len(), 2, "{}", j);
        assert_eq!(j["outside"], 2, "on_time_departures and OTP are in no area: {}", j);
        assert!(j["outside_words"].as_str().unwrap().starts_with("2 definitions in this space are in no area (1 metric that counts no entity, 1 word that means no entity)"), "{}", j["outside_words"]);
        assert!(!mine.contains("metric:on_time_departures") && !mine.contains("term:OTP"));
    }

    // the preview over HTTP says the same, in words, with the area's full name
    let (status, p) = get(port, &format!("/s/fresh/api/trust/area?area={}", enc("baggage / screening")));
    assert_eq!(status, 200, "{}", p);
    assert_eq!(p["area"], "Baggage / Screening", "the name as the space writes it: {}", p);
    assert_eq!((p["top"].as_str(), p["sub"].as_str()), (Some("Baggage"), Some("Screening")));
    assert_eq!(p["take"], 5);
    assert_eq!(p["line"], "2 entities\u{2019} sources \u{b7} 1 guardrail \u{b7} 1 metric \u{b7} 1 word");
    assert_eq!(p["counts"], json!({ "binding": 2, "guardrail": 1, "metric": 1, "term": 1 }));
    assert_eq!(p["wrote"], "drafting agent imported");
    assert_eq!(p["also"], json!({ "links": 1, "actions": 0 }), "{}", p);
    assert_eq!(p["refused"], Json::Null);
    assert_eq!(p["editable"], true);

    // the accept: one commit on main, trust.yaml only, by the person; the area's grades and nothing else
    let before = trust_lines(&fresh);
    let head = git(&fresh, &["rev-parse", "HEAD"]);
    let (status, r) = page(port, "/s/fresh/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Baggage / Screening" }));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(r["written"], true);
    assert_eq!(r["summary"], "Accepted 5 definitions in Baggage / Screening");
    assert_eq!(r["area"]["take"], 5, "{}", r);
    assert_eq!(git(&fresh, &["log", "-1", "--format=%an|%s"]), "Vinay via page|Accepted 5 definitions in Baggage / Screening");
    assert_eq!(git(&fresh, &["log", "-1", "--format=%b"]), "2 entities\u{2019} sources \u{b7} 1 guardrail \u{b7} 1 metric \u{b7} 1 word.");
    assert_eq!(git(&fresh, &["rev-parse", "HEAD^"]), head, "one commit");
    assert_eq!(git(&fresh, &["show", "--format=", "--name-only", "HEAD"]), "trust.yaml");
    let after = trust_lines(&fresh);
    assert_eq!(before.len(), after.len());
    let taken: BTreeSet<String> = by_leaf["Baggage / Screening"].iter().map(|k| {
        let (kind, name) = k.split_once(':').unwrap();
        format!("{}:{}", section(kind), name)
    }).collect();
    for (k, v) in &after {
        if taken.contains(k) {
            assert!(v.starts_with("{ grade: accepted, by: \"Vinay via page\""), "{} is accepted by Vinay: {}", k, v);
            let was = &before[k];
            assert_eq!(v.split("of: ").nth(1), was.split("of: ").nth(1), "the same definition, graded: {} → {}", was, v);
        } else {
            assert_eq!(v, &before[k], "{} is outside Baggage / Screening and did not change", k);
        }
    }
    // the activity log says it in the person's name
    let (_, props) = get(port, "/s/fresh/api/proposals");
    assert!(props["activity"].as_array().unwrap().iter().any(|a| a["what"].as_str().map(|w| w.contains("accepted 5 definitions in Baggage / Screening")).unwrap_or(false) || a.to_string().contains("accepted 5 definitions in Baggage / Screening")), "{}", props["activity"]);

    // Baggage now takes only Reclaim, and says what it keeps
    let (_, p) = get(port, "/s/fresh/api/trust/area?area=Baggage");
    assert_eq!(p["take"], by_leaf["Baggage / Reclaim"].len());
    assert_eq!(p["already"]["accepted"], 5);
    assert_eq!(p["kept_words"], "5 accepted or checked already stay as they are.");
    // Airside, a top area, in one write: both its sub-areas
    let (status, r) = page(port, "/s/fresh/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airside" }));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(r["summary"], format!("Accepted {} definitions in Airside", by_leaf["Airside / Stands"].len() + by_leaf["Airside / Runways"].len()));
    let after2 = trust_lines(&fresh);
    for leaf in ["Airside / Stands", "Airside / Runways"] {
        for k in &by_leaf[leaf] {
            let (kind, name) = k.split_once(':').unwrap();
            assert!(after2[&format!("{}:{}", section(kind), name)].starts_with("{ grade: accepted, by: \"Vinay via page\""), "{}", k);
        }
    }
    assert!(after2["metrics:on_time_departures"].contains("grade: proposed") && after2["terms:OTP"].contains("grade: proposed"), "what is in no area stays as it was");
    let (ok, out, err) = lorefile(&["validate", "--no-examples", "--dir", fresh.to_str().unwrap()]);
    assert!(ok && err.contains("0 errors"), "{}{}", out, err);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn what_changed_since_a_person_graded_it_is_left_and_counted() {
    if !has_git() {
        return;
    }
    let s = scratch("changed");
    let root = s.join("spaces");
    let dir = root.join("airside");
    imported(&s, &dir);
    let srv = serve(&root, 7941, &["--no-examples", "--allow-edit"]);
    let port = srv.port;
    // Priya looked at STA-001; then someone changed it by hand, behind the grade's back
    let (status, r) = page(port, "/api/trust", "Priya", json!({ "op": "accept", "kind": "guardrail", "name": "STA-001" }));
    assert_eq!(status, 200, "{}", r);
    let rules = dir.join("constraints/airside/stands.yaml");
    let text = fs::read_to_string(&rules).unwrap();
    assert_eq!(text.matches("severity: block").count(), 1, "STA-001 is the only blocking rule there: {}", text);
    fs::write(&rules, text.replace("severity: block", "severity: warn")).unwrap();
    // RWY-001 changed by hand too, but only an agent had proposed it: nobody reviewed either version
    let rwy = dir.join("constraints/airside/runways.yaml");
    let t = fs::read_to_string(&rwy).unwrap();
    fs::write(&rwy, t.replace("severity: block", "severity: warn")).unwrap();
    let (status, _) = http(port, "POST", "/api/reload", &[("X-Lorefile", "write")], Some(&json!({})));
    assert_eq!(status, 200);
    let (_, t) = get(port, "/api/trust");
    let sta = t["items"].as_array().unwrap().iter().find(|x| x["name"] == "STA-001").unwrap().clone();
    assert_eq!(sta["grade"], "ungraded", "changed since Priya accepted it: {}", sta);
    assert!(sta["changed_since"].as_str().unwrap().starts_with("accepted"), "{}", sta);

    let (status, p) = get(port, "/api/trust/area?area=Airside");
    assert_eq!(status, 200, "{}", p);
    assert_eq!(p["left_count"], 1, "{}", p);
    assert_eq!(p["left"][0]["name"], "STA-001");
    assert!(p["left"][0]["why"].as_str().unwrap().starts_with("changed since Priya accepted it on "), "{}", p["left"]);
    assert_eq!(p["left_words"], "1 changed since a person graded it is left for a look of its own (Looks right).");
    assert_eq!(p["take"], 8, "everything else in Airside, RWY-001 with it: {}", p);
    assert_eq!(p["ungraded"], 1, "RWY-001, changed since it was proposed, has no grade now: {}", p);

    let before = trust_lines(&dir);
    let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airside" }));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(r["area"]["left_count"], 1);
    assert!(git(&dir, &["log", "-1", "--format=%b"]).contains("1 changed since a person graded it is left for a look of its own (Looks right)."), "{}", git(&dir, &["log", "-1", "--format=%B"]));
    let after = trust_lines(&dir);
    assert_eq!(after["guardrails:STA-001"], before["guardrails:STA-001"], "left as Priya graded it, still changed since");
    assert!(after["guardrails:RWY-001"].starts_with("{ grade: accepted, by: \"Vinay via page\""), "{}", after["guardrails:RWY-001"]);
    let (_, t) = get(port, "/api/trust");
    let sta = t["items"].as_array().unwrap().iter().find(|x| x["name"] == "STA-001").unwrap().clone();
    assert_eq!(sta["grade"], "ungraded");
    // again: nothing left, and why
    let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airside" }));
    assert_eq!(status, 400, "{}", r);
    assert_eq!(r["error"], "nothing in Airside is left to accept: 8 definitions accepted or checked already, and 1 changed since a person graded it, which needs a look each (Looks right)");
    let (_, p) = get(port, "/api/trust/area?area=Airside");
    assert_eq!(p["refused"], r["error"], "the preview says it before anyone presses Accept");
    // Looks right still works on it, one at a time
    let (status, _) = page(port, "/api/trust", "Vinay", json!({ "op": "accept", "kind": "guardrail", "name": "STA-001" }));
    assert_eq!(status, 200);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_refusals_say_why() {
    let s = scratch("refusals");
    let root = s.join("spaces");
    let dir = root.join("airside");
    imported(&s, &dir);
    {
        let srv = serve(&root, 7942, &["--no-examples", "--allow-edit"]);
        let port = srv.port;
        // the page with no name: asked for one, as every page write is
        let (status, r) = page(port, "/api/trust", "", json!({ "op": "accept_area", "area": "Airside" }));
        assert_eq!(status, 400, "{}", r);
        assert_eq!(r["name_needed"], true, "{}", r);
        // a script with no name: an area is accepted by a named person
        let (status, r) = http(port, "POST", "/api/trust", &[("X-Lorefile", "write")], Some(&json!({ "op": "accept_area", "area": "Airside" })));
        assert_eq!(status, 400, "{}", r);
        assert!(r["error"].as_str().unwrap().starts_with("Say who you are first"), "{}", r);
        // without the page's write header: refused, as every write is
        let (status, _) = http(port, "POST", "/api/trust", &[], Some(&json!({ "op": "accept_area", "area": "Airside", "by": "Vinay" })));
        assert_eq!(status, 403);
        // an area that isn't there: the nearest names
        let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airsied" }));
        assert_eq!(status, 400, "{}", r);
        assert!(r["error"].as_str().unwrap().starts_with("there is no area named 'Airsied'; the nearest are Airside"), "{}", r);
        let (status, r) = get(port, "/api/trust/area?area=Bagage%20%2F%20Reclam");
        assert_eq!(status, 400, "{}", r);
        assert!(r["error"].as_str().unwrap().contains("Baggage / Reclaim"), "{}", r);
        let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "accept_area" }));
        assert_eq!(status, 400);
        assert!(r["error"].as_str().unwrap().starts_with("say which area"), "{}", r);
        // nothing changed by any of it
        assert!(!fs::read_to_string(dir.join("trust.yaml")).unwrap().contains("accepted"));
        // agents can't: there is no MCP tool for grades, and propose_patch has no such op
        let (status, tools) = http(port, "POST", "/mcp", &[("Accept", "application/json, text/event-stream")], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })));
        assert_eq!(status, 200, "{}", tools);
        let names: Vec<String> = tools["result"]["tools"].as_array().unwrap_or_else(|| panic!("{}", tools)).iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert!(!names.is_empty() && !names.iter().any(|n| n.contains("trust") || n.contains("grade") || n.contains("accept")), "{:?}", names);
        let (_, r) = http(port, "POST", "/api/tool", &[("X-Lorefile", "write")], Some(&json!({ "name": "propose_patch", "arguments": { "op": "accept_area", "area": "Airside" } })));
        let text = r["content"][0]["text"].as_str().unwrap_or("");
        assert!(!text.contains("queued") && !text.contains("Accepted"), "{}", r);
        assert!(!fs::read_to_string(dir.join("trust.yaml")).unwrap().contains("accepted"));
    }
    // a read-only server: refused; its preview says so
    {
        let srv = serve(&root, 7943, &["--no-examples"]);
        let (status, r) = page(srv.port, "/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airside" }));
        assert_eq!(status, 403, "{}", r);
        assert!(r["error"].as_str().unwrap().contains("edit mode is off"), "{}", r);
        let (status, p) = get(srv.port, "/api/trust/area?area=Airside");
        assert_eq!(status, 200);
        assert_eq!(p["editable"], false);
        assert!(p["refused"].as_str().unwrap().contains("edit mode is off"), "{}", p);
    }
    // a shipped example: never graded
    {
        let srv = serve(&root, 7944, &["--allow-edit"]);
        let (status, p) = get(srv.port, "/s/%40ecommerce/api/trust/area?area=Customers%20%26%20orders");
        assert_eq!(status, 200, "{}", p);
        assert_eq!(p["editable"], false);
        assert!(p["refused"].as_str().unwrap().contains("shipped example"), "{}", p);
        let (status, r) = page(srv.port, "/s/%40ecommerce/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Customers & orders" }));
        assert_eq!(status, 403, "{}", r);
        assert!(r["error"].as_str().unwrap().contains("shipped example"), "{}", r);
    }
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn drafts_and_history_as_vouch_for_all_has_them_and_undo_puts_it_back() {
    if !has_git() {
        return;
    }
    let s = scratch("drafts");
    let root = s.join("spaces");
    let dir = root.join("airside");
    imported(&s, &dir);
    let srv = serve(&root, 7945, &["--no-examples", "--allow-edit"]);
    let port = srv.port;
    // Vinay's page edit waits on his draft; main and the folder stay as they are
    let (status, r) = page(port, "/api/patch", "Vinay", json!({ "op": "set_type_description", "type": "Stand", "text": "One numbered place on the apron an aircraft parks." }));
    assert_eq!(status, 200, "{}", r);
    assert!(r["draft"].is_object() || r["draft"].is_string(), "on his draft: {}", r);
    let draft_tip = git(&dir, &["rev-parse", "drafts/vinay"]);
    assert!(!draft_tip.is_empty());
    // a definition nobody graded, written by hand on main, for Vouch for all
    fs::write(dir.join("constraints/extra.yaml"), "constraints:\n  - id: RWY-002\n    name: A runway has a code\n    applies_to: Runway\n    rule: runway_id != \"\"\n    severity: info\n    owner: Airfield lead\n").unwrap();
    git(&dir, &["add", "constraints/extra.yaml"]);
    git(&dir, &["-c", "user.name=Test", "-c", "user.email=t@localhost", "commit", "-q", "-m", "Add RWY-002 by hand"]);
    let (status, _) = http(port, "POST", "/api/reload", &[("X-Lorefile", "write")], Some(&json!({})));
    assert_eq!(status, 200);

    // Vouch for all: straight to main, one commit by the person, the draft untouched
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "vouch_all" }));
    assert_eq!(status, 200, "{}", r);
    assert!(r.get("draft").map(|d| d.is_null()).unwrap_or(true), "a grade is never a draft change: {}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%s"]), "Vinay via page|Vouched for 1 definition");
    assert_eq!(git(&dir, &["rev-parse", "HEAD^"]), head);
    assert_eq!(git(&dir, &["rev-parse", "drafts/vinay"]), draft_tip);
    // Accept this area: the same
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let (status, r) = page(port, "/api/trust", "Vinay", json!({ "op": "accept_area", "area": "Airside / Stands" }));
    assert_eq!(status, 200, "{}", r);
    assert!(r.get("draft").map(|d| d.is_null()).unwrap_or(true), "{}", r);
    let accept = git(&dir, &["rev-parse", "HEAD"]);
    assert_eq!(git(&dir, &["log", "-1", "--format=%an|%s"]), "Vinay via page|Accepted 6 definitions in Airside / Stands");
    assert_eq!(git(&dir, &["rev-parse", "HEAD^"]), head, "one commit on main");
    assert_eq!(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert_eq!(git(&dir, &["rev-parse", "drafts/vinay"]), draft_tip, "the draft is untouched");
    assert!(!fs::read_to_string(dir.join("types/airside/stands/stand.yaml")).unwrap().contains("numbered place"), "the draft is not in the folder");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "", "everything committed");
    // what he sees: his draft over main, with the grades main now has
    let (_, t) = get(port, "/api/trust");
    let stand = t["items"].as_array().unwrap().iter().find(|x| x["kind"] == "binding" && x["name"] == "Stand").unwrap().clone();
    assert_eq!((stand["grade"].as_str(), stand["by"].as_str()), (Some("accepted"), Some("Vinay via page")), "{}", stand);
    // History lists it
    let (_, log) = get(port, "/api/git/log");
    assert_eq!(log["commits"][0]["message"], "Accepted 6 definitions in Airside / Stands", "{}", log["commits"][0]);
    // his draft still publishes, and the grade holds (a description is not what the source's grade is about)
    let (status, r) = page(port, "/api/draft/publish", "Vinay", json!({}));
    assert_eq!(status, 200, "{}", r);
    assert!(fs::read_to_string(dir.join("types/airside/stands/stand.yaml")).unwrap().contains("numbered place"));
    let lines = trust_lines(&dir);
    assert!(lines["bindings:Stand"].starts_with("{ grade: accepted, by: \"Vinay via page\""), "{}", lines["bindings:Stand"]);

    // Undo from History: the area's grades go back to what the drafting agent's import said
    let (status, r) = page(port, "/api/git/undo", "Vinay", json!({ "hash": accept }));
    assert_eq!(status, 200, "{}", r);
    assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "Undo: Accepted 6 definitions in Airside / Stands");
    let lines = trust_lines(&dir);
    for k in ["bindings:Stand", "bindings:StandAllocation", "guardrails:STA-001", "guardrails:STA-002", "metrics:stands_in_use", "terms:bay"] {
        assert!(lines[k].starts_with("{ grade: proposed, by: \"drafting agent via CLI\""), "{} back to proposed: {}", k, lines[k]);
    }
    assert!(lines["guardrails:RWY-002"].starts_with("{ grade: accepted"), "Vouch for all's grade stays: {}", lines["guardrails:RWY-002"]);
    let (_, p) = get(port, "/api/trust/area?area=Airside%20%2F%20Stands");
    assert_eq!(p["take"], 6, "it can be accepted again: {}", p);
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn the_cli_accepts_an_area_and_its_dry_run_writes_nothing() {
    let s = scratch("cli");
    let dir = s.join("airside");
    imported(&s, &dir);
    let d = dir.to_str().unwrap();
    let before = fs::read_to_string(dir.join("trust.yaml")).unwrap();
    let (ok, out, err) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "baggage / reclaim", "--dry-run"]);
    assert!(ok, "{}", err);
    assert!(out.starts_with("Accept 4 definitions in Baggage / Reclaim as read by you (pass --by <your name>): 1 entity\u{2019}s source \u{b7} 2 guardrails \u{b7} 1 word."), "{}", out);
    assert!(out.contains("Its 1 link and 1 action carry no grade of their own.") && out.contains("Nothing was written (--dry-run)."), "{}", out);
    assert_eq!(fs::read_to_string(dir.join("trust.yaml")).unwrap(), before, "a dry run writes nothing");
    // no name: refused
    let (ok, _, err) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "Baggage / Reclaim"]);
    assert!(!ok && err.contains("pass --by <your name>"), "{}", err);
    // an unknown area: the nearest names
    let (ok, _, err) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "Reclaim belts", "--by", "Priya"]);
    assert!(!ok && err.contains("there is no area named 'Reclaim belts'"), "{}", err);
    // --area with a name or --all: one or the other
    let (ok, _, _) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "STA-001", "--area", "Airside", "--by", "Priya"]);
    assert!(!ok);
    // with history: one commit by the person
    if has_git() {
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["-c", "user.name=Test", "-c", "user.email=t@localhost", "commit", "-q", "-m", "Start"]);
    }
    let (ok, _, err) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "Baggage / Reclaim", "--by", "Priya"]);
    assert!(ok, "{}", err);
    assert!(err.contains("accepted 4 definitions in Baggage / Reclaim, by Priya via CLI: 1 entity\u{2019}s source \u{b7} 2 guardrails \u{b7} 1 word"), "{}", err);
    let lines = trust_lines(&dir);
    for k in ["bindings:ReclaimBelt", "guardrails:REC-001", "guardrails:BAG-002", "terms:carousel"] {
        assert!(lines[k].starts_with("{ grade: accepted, by: \"Priya via CLI\""), "{}: {}", k, lines[k]);
    }
    assert!(lines["guardrails:BAG-001"].contains("grade: proposed"), "Screening is another sub-area");
    if has_git() {
        assert_eq!(git(&dir, &["log", "-1", "--format=%an|%s"]), "Priya via CLI|Accepted 4 definitions in Baggage / Reclaim");
        assert_eq!(git(&dir, &["show", "--format=", "--name-only", "HEAD"]), "trust.yaml");
    }
    // again: nothing left, in words
    let (ok, _, err) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "Baggage / Reclaim", "--by", "Priya"]);
    assert!(!ok && err.contains("nothing in Baggage / Reclaim is left to accept: 4 definitions accepted or checked already"), "{}", err);
    let (ok, out, _) = lorefile(&["--dir", d, "--no-examples", "trust", "accept", "--area", "Baggage / Reclaim", "--dry-run"]);
    assert!(ok && out.starts_with("Nothing to accept: nothing in Baggage / Reclaim is left to accept"), "{}", out);
    let _ = fs::remove_dir_all(&s);
}
