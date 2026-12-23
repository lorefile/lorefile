//! Words, metrics and search (screen-gaps batch 5), end to end with the real binary: the Words
//! list and its filters, a metric's page and the metric filters, the jump list narrowed by kind,
//! area, severity and grade, "See all N" as the List's rows, and areas, sub-areas, field sets and
//! owners as hits; each with its MCP twin, giving the same names as the page.
//!
//! The space is imported from sheets, as the airport example was (every definition proposed,
//! "imported by drafting agent"), then given a field set. Two areas with sub-areas; a metric that
//! a tool gives, so it counts no entity and is in no area.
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
    let d = std::env::temp_dir().join(format!("lorefile-words-search-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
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

/// An MCP tool call through the server's tool runner (the same code `lorefile mcp` runs): the reply's text.
fn tool(port: u16, name: &str, args: Json) -> String {
    let r = http(port, "POST", "/api/tool", &[("X-Lorefile", "write")], Some(&json!({ "name": name, "arguments": args }))).1;
    r["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn enc(s: &str) -> String {
    s.replace('%', "%25").replace(' ', "%20").replace('/', "%2F").replace('&', "%26").replace('"', "%22")
}

// ---------------------------------------------------------------------------
// The space: Baggage (Screening, Arrival and reclaim) and Passengers (Security)
// ---------------------------------------------------------------------------

const SHEETS: [(&str, &str); 11] = [
    ("space.csv", "name,version,description\nterminal,0.1.0,A small terminal for testing words metrics and search.\n"),
    ("areas.csv", "area,sub_area,description,owner,reviewer\nBaggage,,Bags.,Baggage operations manager,\nBaggage,Screening,Bags screened under the terminal.,,\nBaggage,Arrival and reclaim,Bags back to their passengers.,,\nPassengers,,People.,,\nPassengers,Security,The checkpoints.,,\n"),
    ("sources.csv", "connection,kind,description\nbhs,postgres,The baggage handling system.\nqueues,postgres,The queue sensors.\n"),
    ("entities.csv", "name,area,description,owner,source,table,key\nBag,Baggage / Screening,One checked bag.,Baggage lead,bhs,bags,bag_tag\nReclaimBelt,Baggage / Arrival and reclaim,One belt bags come back on. It can stop.,Baggage lead,bhs,belts,belt_id\nCheckpoint,Passengers / Security,One security checkpoint.,Head of passenger services,queues,checkpoints,checkpoint_id\n"),
    ("fields.csv", "entity,field,type,description,key\nBag,bag_tag,string,The bag's tag number,true\nBag,weight_kg,number,Weight in kg,\nReclaimBelt,belt_id,string,The belt's number,true\nReclaimBelt,stop_reason,string,Why the belt stopped,\nCheckpoint,checkpoint_id,string,The checkpoint's code,true\nCheckpoint,wait_minutes,number,The wait now,\n"),
    ("links.csv", "from,name,to,cardinality,description\nBag,claimed_at,ReclaimBelt,many-to-one,The belt it comes back on\n"),
    ("guardrails.csv", "id,applies_to,name,rule,severity,rationale,owner\nBAG-001,Bag,A stopped bag is screened again,weight_kg > 0,block,A bag that stops is not cleared.,Baggage lead\nBAG-002,ReclaimBelt,A belt that stops says why,\"stop_reason != \"\"\"\"\",warn,Passengers ask.,Baggage lead\nPAX-001,Checkpoint,Stop the queue at an hour,wait_minutes < 60,warn,Nobody waits an hour.,Head of passenger services\n"),
    ("actions.csv", "name,description,inputs,approval\nstop_belt,Stop one reclaim belt.,belt: ReclaimBelt,Baggage operations manager\n"),
    ("words.csv", "term,means,description\ncarousel,ReclaimBelt,What passengers call a reclaim belt.\nbelt,ReclaimBelt,\nhold bag,Bag,A bag that travels in the hold.\nsuitcase,Bag,\nlane,Checkpoint,A checkpoint's lane.\n"),
    ("metrics.csv", "name,description,connection,table_or_tool,filter,measure,grain,basis,owner\nbags_screened,\"Bags screened, per day.\",bhs,bags,,count(*),day,transactional,Baggage lead\nbelt_stops,\"Times a belt stopped, per hour.\",bhs,belts,stop_reason != '',count(*),hour,transactional,Baggage lead\nbags_forecast,\"Bags expected, per day.\",bhs,bags,,count(*),day,modelled,Baggage planning lead\nqueue_wait,\"The wait at each checkpoint, per hour.\",queues,checkpoints,,avg(wait_minutes),hour,transactional,Head of passenger services\n"),
    ("instances.csv", "entity,row,field,value\n"),
];

/// The sheets imported into a new folder, then a field set the bags include and a metric a tool
/// gives (a forecast: it counts no entity, so it is in no area).
fn space(s: &Path) -> PathBuf {
    let sh = s.join("sheets");
    fs::create_dir_all(&sh).unwrap();
    for (f, t) in SHEETS {
        fs::write(sh.join(f), t).unwrap();
    }
    let into = s.join("terminal");
    let (ok, out, err) = lorefile(&["import", "--from-sheets", sh.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "drafting agent"]);
    assert!(ok, "{}{}", out, err);
    for d in ["fields", "sources", "logic"] {
        fs::create_dir_all(into.join(d)).unwrap();
    }
    fs::write(into.join("fields/audit.yaml"), "field_set: audit\ndescription: Who wrote a record and when.\nproperties:\n  recorded_at: { type: datetime, description: When the record was written }\n  recorded_by: { type: string, description: Who wrote it }\n").unwrap();
    let path = find_type(&into, "Bag");
    let bag = fs::read_to_string(&path).unwrap();
    assert!(bag.contains("properties:"), "{}", bag);
    fs::write(&path, bag.replacen("properties:", "includes: [audit]\nproperties:", 1)).unwrap();
    fs::write(into.join("sources/passenger_forecast.yaml"), "connection: passenger_forecast\nkind: mcp\ndescription: The passenger flow forecast.\nserver: passenger-forecast\n").unwrap();
    fs::write(
        into.join("logic/forecast.yaml"),
        "metrics:\n  - metric: forecast_wait\n    description: The wait the model expects at each checkpoint.\n    source: { connection: passenger_forecast, tool: forecast_queue_wait }\n    grain: hour\n    owner: Passenger flow planning lead\n    caveats: A model output. Never add it to queue_wait.\n    basis: modelled\n",
    )
    .unwrap();
    let (ok, out, err) = lorefile(&["validate", "--dir", into.to_str().unwrap(), "--no-examples"]);
    assert!(ok, "the space must be valid:\n{}{}", out, err);
    into
}

/// The file an entity is in, wherever the importer put it.
fn find_type(dir: &Path, name: &str) -> PathBuf {
    let mut stack = vec![dir.join("types")];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if fs::read_to_string(&p).map(|t| t.contains(&format!("entity: {}\n", name))).unwrap_or(false) {
                return p;
            }
        }
    }
    panic!("no file for {}", name)
}

/// The names one page of `/api/list` gives (every row: limit 500).
fn page_names(port: u16, kind: &str, q: &str) -> Vec<String> {
    let j = get(port, &format!("/api/list?kind={}&limit=500{}", kind, q));
    let key = match kind {
        "word" => "term",
        _ => "name",
    };
    j["rows"].as_array().unwrap_or_else(|| panic!("{}: {}", q, j)).iter().map(|r| r[key].as_str().or_else(|| r["metric"].as_str()).unwrap_or("").to_string()).collect()
}

/// The names MCP's `list` gives: each line's name (a word in its quotes), every page.
fn mcp_names(port: u16, args: Json) -> Vec<String> {
    let mut a = args;
    a["limit"] = json!(200);
    let text = tool(port, "list", a);
    text.lines()
        .filter_map(|l| l.strip_prefix("- "))
        .map(|l| {
            if let Some(rest) = l.strip_prefix('"') {
                rest.split('"').next().unwrap_or("").to_string()
            } else {
                l.split([' ', '(', ':']).next().unwrap_or("").to_string()
            }
        })
        .collect()
}

/// MCP `search`'s hits as (kind, name), every one (a large limit; a narrowed search answers as JSON).
fn mcp_hits(port: u16, args: Json) -> Vec<(String, String)> {
    let mut a = args;
    a["limit"] = json!(500);
    let text = tool(port, "search", a.clone());
    if text.starts_with("No matches") {
        return vec![];
    }
    let j: Json = serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON for {}: {}", a, text));
    let hits = if j.is_array() { j.clone() } else { j["hits"].clone() };
    hits.as_array().unwrap().iter().map(|h| (h["kind"].as_str().unwrap().to_string(), h["name"].as_str().unwrap().to_string())).collect()
}

/// The page's narrowed search: (total, counts, hits as (kind, name)), the fields left out unless asked.
fn page_hits(port: u16, q: &str, narrow: &str) -> (u64, Json, Vec<(String, String)>) {
    let j = get(port, &format!("/api/search?q={}&fields=1&wrap=1&limit=500{}", enc(q), narrow));
    let hits = j["hits"].as_array().unwrap_or_else(|| panic!("{}{}: {}", q, narrow, j)).iter().map(|h| (h["kind"].as_str().unwrap().to_string(), h["name"].as_str().unwrap().to_string())).collect();
    (j["total"].as_u64().unwrap(), j["counts"].clone(), hits)
}

fn without_fields(h: &[(String, String)]) -> Vec<(String, String)> {
    h.iter().filter(|(k, _)| k != "field").cloned().collect()
}

// ---------------------------------------------------------------------------
// The Words screen (Logic #1)
// ---------------------------------------------------------------------------

#[test]
fn the_words_list_narrows_by_area_grade_and_entity_as_mcp_list_does() {
    let s = scratch("words");
    let dir = space(&s);
    let srv = serve(&dir, 7934, &[]);
    let port = srv.port;

    // every word, each with the entity it means and that entity's area
    let all = get(port, "/api/list?kind=word&limit=500&choices=1");
    assert_eq!(all["total"], 5, "{}", all);
    let carousel = all["rows"].as_array().unwrap().iter().find(|r| r["term"] == "carousel").unwrap().clone();
    assert_eq!((carousel["entity"].as_str(), carousel["area"].as_str(), carousel["grade"]["grade"].as_str()), (Some("ReclaimBelt"), Some("Baggage / Arrival and reclaim"), Some("proposed")), "{}", carousel);
    // the choices: each area with how many words, a top area counting its sub-areas'
    let areas = all["choices"]["area"].as_array().unwrap().clone();
    assert!(areas.contains(&json!(["Baggage", 4])) && areas.contains(&json!(["Baggage / Screening", 2])) && areas.contains(&json!(["Passengers / Security", 1])), "{:?}", areas);
    assert_eq!(all["choices"]["grade"], json!([["proposed", 5]]), "{}", all["choices"]);

    // each narrowing: the page's rows are the names MCP's list gives, in the same order
    for (q, args, want) in [
        ("&area=Baggage", json!({ "kind": "word", "area": "Baggage" }), vec!["carousel", "belt", "hold bag", "suitcase"]),
        ("&area=Baggage%20%2F%20Screening", json!({ "kind": "word", "area": "Baggage / Screening" }), vec!["hold bag", "suitcase"]),
        ("&about=ReclaimBelt", json!({ "kind": "word", "about": "ReclaimBelt" }), vec!["carousel", "belt"]),
        ("&area=Passengers&grade=proposed", json!({ "kind": "word", "area": "Passengers", "grade": "proposed" }), vec!["lane"]),
        ("&grade=accepted", json!({ "kind": "word", "grade": "accepted" }), vec![]),
    ] {
        let p = page_names(port, "word", q);
        assert_eq!(p, want, "page {}", q);
        assert_eq!(mcp_names(port, args.clone()), p, "MCP {} gives the page's names", args);
    }
    // `entity` is another word for `about` on MCP's list
    assert_eq!(mcp_names(port, json!({ "kind": "word", "entity": "Bag" })), vec!["hold bag", "suitcase"]);
    // A to Z, the same set
    assert_eq!(page_names(port, "word", "&sort=name&area=Baggage"), vec!["belt", "carousel", "hold bag", "suitcase"]);
    // MCP search narrowed to words gives the words of the area too
    let w = mcp_hits(port, json!({ "query": "bag", "kind": "word", "area": "Baggage" }));
    let (_, _, ph) = page_hits(port, "bag", "&kind=word&area=Baggage");
    assert_eq!(w, ph, "search(kind=word, area=…) is the page's");
    assert_eq!(w.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), vec!["hold bag"]);

    // a word a person accepted is the only one "accepted", on both
    if has_git() {
        drop(srv);
        let srv = serve(&dir, 7935, &["--allow-edit"]);
        let r = http(srv.port, "POST", "/api/trust", &[("X-Lorefile", "page"), ("X-Lorefile-Me", "Priya")], Some(&json!({ "op": "accept", "kind": "term", "name": "carousel", "by": "Priya" }))).1;
        assert_eq!(r["written"], true, "{}", r);
        assert_eq!(page_names(srv.port, "word", "&grade=accepted"), vec!["carousel"]);
        assert_eq!(mcp_names(srv.port, json!({ "kind": "word", "grade": "accepted" })), vec!["carousel"]);
        let c = get(srv.port, "/api/list?kind=word&limit=1&choices=1&area=Baggage");
        assert_eq!(c["choices"]["grade"], json!([["accepted", 1], ["proposed", 3]]), "{}", c["choices"]);
    }
}

// ---------------------------------------------------------------------------
// A metric's page (Logic #2) and the metric filters (Logic #5)
// ---------------------------------------------------------------------------

#[test]
fn a_metrics_page_says_what_it_counts_and_mcp_describe_says_the_same() {
    let s = scratch("metric");
    let dir = space(&s);
    let srv = serve(&dir, 7936, &[]);
    let port = srv.port;

    let d = get(port, "/api/describe?name=belt_stops");
    assert_eq!(d["kind"], "metric", "{}", d);
    assert_eq!((d["counts"].clone(), d["areas"].clone()), (json!(["ReclaimBelt"]), json!(["Baggage / Arrival and reclaim"])), "{}", d);
    assert_eq!((d["basis"].as_str(), d["grain"].as_str(), d["owner"].as_str()), (Some("transactional"), Some("hour"), Some("Baggage lead")), "{}", d);
    assert_eq!(d["trust"]["grade"], "proposed", "{}", d);
    // the list row the page draws it from: its label and the recipe in words
    let row = get(port, "/api/list?kind=metric&name=belt_stops");
    assert_eq!(row["rows"][0]["label"], "Belt stops", "{}", row);
    assert!(row["rows"][0]["sentence"].as_str().is_some(), "{}", row);

    // a model's output counts no entity, so it is in no area; its caveat comes along
    let f = get(port, "/api/describe?name=forecast_wait");
    assert_eq!((f["counts"].clone(), f["areas"].clone(), f["basis"].as_str()), (json!([]), json!([]), Some("modelled")), "{}", f);
    assert!(f["caveats"].as_str().unwrap().contains("Never add it"), "{}", f);

    // MCP describe answers the same
    for name in ["belt_stops", "forecast_wait", "bags_screened"] {
        let page = get(port, &format!("/api/describe?name={}", name));
        let mcp: Json = serde_json::from_str(&tool(port, "describe", json!({ "name": name }))).unwrap();
        for k in ["counts", "areas", "basis", "grain", "owner", "caveats"] {
            assert_eq!(page[k], mcp[k], "{} {}", name, k);
        }
        assert_eq!(page["trust"]["grade"], mcp["trust"]["grade"], "{}", name);
    }
}

#[test]
fn the_metric_filters_narrow_by_area_basis_grain_owner_and_grade_as_mcp_list_does() {
    let s = scratch("metric-filters");
    let dir = space(&s);
    let srv = serve(&dir, 7937, &[]);
    let port = srv.port;

    for (q, args, want) in [
        ("&basis=modelled", json!({ "kind": "metric", "basis": "modelled" }), vec!["forecast_wait", "bags_forecast"]),
        ("&basis=modelled&area=Baggage", json!({ "kind": "metric", "basis": "modelled", "area": "Baggage" }), vec!["bags_forecast"]),
        ("&basis=modelled&area=Passengers", json!({ "kind": "metric", "basis": "modelled", "area": "Passengers" }), vec![]),
        ("&basis=modelled&area=none", json!({ "kind": "metric", "basis": "modelled", "area": "none" }), vec!["forecast_wait"]),
        ("&grain=hour", json!({ "kind": "metric", "grain": "hour" }), vec!["forecast_wait", "belt_stops", "queue_wait"]),
        ("&grain=HOUR&area=Baggage", json!({ "kind": "metric", "grain": "Hour", "area": "Baggage" }), vec!["belt_stops"]),
        ("&owner=baggage%20lead", json!({ "kind": "metric", "owner": "baggage lead" }), vec!["bags_screened", "belt_stops"]),
        ("&basis=transactional,modelled&area=Passengers", json!({ "kind": "metric", "basis": "transactional,modelled", "area": "Passengers" }), vec!["queue_wait"]),
        ("&grade=proposed&area=Passengers%20%2F%20Security", json!({ "kind": "metric", "grade": "proposed", "area": "Passengers / Security" }), vec!["queue_wait"]),
    ] {
        let p = page_names(port, "metric", q);
        assert_eq!(p, want, "page {}", q);
        assert_eq!(mcp_names(port, args.clone()), p, "MCP {} gives the page's names", args);
    }

    // the choices: every value something has, counted with the other filters on (0 stays)
    let c = get(port, "/api/list?kind=metric&limit=1&choices=1&basis=modelled")["choices"].clone();
    let areas = c["area"].as_array().unwrap().clone();
    assert!(areas.contains(&json!(["Baggage", 1])) && areas.contains(&json!(["Passengers", 0])) && areas.contains(&json!(["none", 1])), "{:?}", areas);
    assert_eq!(c["basis"], json!([["transactional", 3], ["modelled", 2]]), "basis counts without the basis filter: {}", c);
    let c2 = get(port, "/api/list?kind=metric&limit=1&choices=1&area=Passengers")["choices"].clone();
    assert_eq!(c2["basis"], json!([["transactional", 1], ["modelled", 0]]), "{}", c2);
    assert!(c2["grain"].as_array().unwrap().contains(&json!(["hour", 1])) && c2["grain"].as_array().unwrap().contains(&json!(["day", 0])), "{}", c2);
    assert!(c2["owner"].as_array().unwrap().contains(&json!(["Head of passenger services", 1])), "{}", c2);

    // a filter a kind cannot have is said in words, on both
    let (status, e) = http(port, "GET", "/api/list?kind=metric&basis=guessed", &[], None);
    assert_eq!(status, 400);
    assert!(e["error"].as_str().unwrap().contains("basis is one of transactional, attributed, modelled, experimental"), "{}", e);
    let (status, e) = http(port, "GET", "/api/list?kind=entity&grain=day", &[], None);
    assert_eq!(status, 400);
    assert!(e["error"].as_str().unwrap().contains("grain applies to metrics"), "{}", e);
    assert!(tool(port, "list", json!({ "kind": "word", "basis": "modelled" })).contains("basis applies to metrics, not to words"));
    // MCP's metric lines say the grain and the owner
    let lines = tool(port, "list", json!({ "kind": "metric", "area": "Passengers" }));
    assert!(lines.contains("queue_wait [transactional]") && lines.contains("· per hour · owner Head of passenger services"), "{}", lines);
}

// ---------------------------------------------------------------------------
// The header search (Find #3, #4, #5)
// ---------------------------------------------------------------------------

#[test]
fn the_jump_list_narrows_by_kind_area_severity_and_grade_with_the_names_mcp_search_gives() {
    let s = scratch("narrow");
    let dir = space(&s);
    let srv = serve(&dir, 7938, &[]);
    let port = srv.port;

    // "stop": guardrails, entities, a link, an action, fields; MCP's hits are the page's without the fields
    let (total, counts, all) = page_hits(port, "stop", "");
    assert_eq!(total as usize, all.len());
    assert!(all.iter().any(|(k, n)| k == "field" && n == "ReclaimBelt.stop_reason"), "{:?}", all);
    assert_eq!(counts["constraint"], 3, "{}", counts);
    assert_eq!(mcp_hits(port, json!({ "query": "stop", "offset": 0 })), without_fields(&all));

    for (narrow, args) in [
        ("&area=Baggage", json!({ "query": "stop", "area": "Baggage" })),
        ("&area=Baggage&severity=block", json!({ "query": "stop", "area": "Baggage", "severity": "block" })),
        ("&kind=guardrail", json!({ "query": "stop", "kind": "guardrail" })),
        ("&kind=guardrail&severity=warn", json!({ "query": "stop", "kind": "guardrail", "severity": "warn" })),
        ("&grade=proposed", json!({ "query": "stop", "grade": "proposed" })),
        ("&area=Passengers", json!({ "query": "stop", "area": "Passengers" })),
        ("&kind=entity&area=Baggage%20%2F%20Arrival%20and%20reclaim", json!({ "query": "stop", "kind": "entity", "area": "Baggage / Arrival and reclaim" })),
    ] {
        let (total, _, page) = page_hits(port, "stop", narrow);
        assert_eq!(total as usize, page.len(), "{}", narrow);
        assert_eq!(mcp_hits(port, args.clone()), without_fields(&page), "MCP {} gives the page's names", args);
    }
    // the narrowings do narrow
    let (_, _, block) = page_hits(port, "stop", "&area=Baggage&severity=block");
    assert_eq!(block, vec![("constraint".to_string(), "BAG-001".to_string())]);
    let (_, _, pax) = page_hits(port, "stop", "&area=Passengers");
    assert_eq!(pax, vec![("constraint".to_string(), "PAX-001".to_string())]);
    // a grade or a severity leaves the fields out; an area keeps those of its entities
    assert!(page_hits(port, "stop", "&grade=proposed").2.iter().all(|(k, _)| k != "field"));
    let (_, _, inbag) = page_hits(port, "stop", "&area=Baggage");
    assert!(inbag.contains(&("field".to_string(), "ReclaimBelt.stop_reason".to_string())), "{:?}", inbag);
    // fields alone
    let (_, _, fields) = page_hits(port, "stop", "&kind=field");
    assert_eq!(fields, vec![("field".to_string(), "ReclaimBelt.stop_reason".to_string())]);
    // a narrowing that cannot apply is said, on both
    let (status, e) = http(port, "GET", "/api/search?q=stop&fields=1&kind=link&grade=accepted", &[], None);
    assert_eq!(status, 400, "{}", e);
    assert!(e["error"].as_str().unwrap().contains("grade applies to"), "{}", e);
    assert!(tool(port, "search", json!({ "query": "stop", "kind": "link", "grade": "accepted" })).contains("grade applies to"));
    assert!(tool(port, "search", json!({ "query": "stop", "kind": "planet" })).contains("kind is one of entity, link, guardrail, action, metric, function, source, word, area, field_set or owner"));
    // the old shape stays for a caller that asks the old way
    assert!(get(port, "/api/search?q=stop&fields=1").is_array());
    assert!(get(port, "/api/search?q=stop").is_array());
}

#[test]
fn see_all_opens_the_list_with_every_hit_of_the_search_as_it_was_narrowed() {
    let s = scratch("see-all");
    let dir = space(&s);
    let srv = serve(&dir, 7939, &[]);
    let port = srv.port;

    for narrow in ["", "&area=Baggage", "&area=Baggage&severity=block", "&kind=word", "&kind=field"] {
        let (total, _, hits) = page_hits(port, "stop", narrow);
        let l = get(port, &format!("/api/plane?list=1&found=stop&limit=500{}", narrow));
        assert_eq!(l["found"], true, "{}", l);
        assert_eq!(l["total"].as_u64(), Some(total), "See all {} is the search's N: {}", narrow, l);
        let rows = l["rows"].as_array().unwrap();
        assert_eq!(rows.len(), hits.len());
        // best first: the same hits in the same order, each opening where the jump list would
        for (r, (k, n)) in rows.iter().zip(hits.iter()) {
            match k.as_str() {
                "type" => assert_eq!(r["key"], format!("e:{}", n), "{}", r),
                "constraint" => assert_eq!(r["key"], format!("c:{}", n), "{}", r),
                "relationship" => assert_eq!(r["key"], format!("l:{}", n), "{}", r),
                "action" => assert_eq!(r["key"], format!("x:{}", n), "{}", r),
                "metric" => assert_eq!(r["key"], format!("m:{}", n), "{}", r),
                _ => assert_eq!((r["hit"]["kind"].as_str(), r["hit"]["name"].as_str()), (Some(k.as_str()), Some(n.as_str())), "{}", r),
            }
        }
    }
    // a guardrail row carries its severity and its area; a field its entity's area
    let l = get(port, "/api/plane?list=1&found=stop&area=Baggage&limit=500");
    let b1 = l["rows"].as_array().unwrap().iter().find(|r| r["key"] == "c:BAG-001").unwrap().clone();
    assert_eq!((b1["severity"].as_str(), b1["area"].as_str(), b1["kind"].as_str()), (Some("block"), Some("Baggage / Screening"), Some("guardrail")), "{}", b1);
    let f = l["rows"].as_array().unwrap().iter().find(|r| r["kind"] == "field").unwrap().clone();
    assert_eq!((f["name"].as_str(), f["area"].as_str(), f["hit"]["entity"].as_str()), (Some("ReclaimBelt.stop_reason"), Some("Baggage / Arrival and reclaim"), Some("ReclaimBelt")), "{}", f);
    // sorted and paged by the server, the same rows
    let by_name = get(port, "/api/plane?list=1&found=stop&sort=name&limit=500");
    let mut names: Vec<String> = by_name["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_lowercase()).collect();
    let sorted = {
        let mut x = names.clone();
        x.sort();
        x
    };
    assert_eq!(names, sorted);
    let first = get(port, "/api/plane?list=1&found=stop&limit=2");
    let second = get(port, "/api/plane?list=1&found=stop&limit=2&offset=2");
    assert_eq!(first["rows"].as_array().unwrap().len(), 2);
    let all = get(port, "/api/plane?list=1&found=stop&limit=500");
    assert_eq!(second["rows"][0], all["rows"][2]);
    names.clear();
}

#[test]
fn areas_sub_areas_field_sets_and_owners_are_hits_on_the_page_and_in_mcp_search() {
    let s = scratch("more-hits");
    let dir = space(&s);
    let srv = serve(&dir, 7928, &[]);
    let port = srv.port;

    // "reclaim": the sub-area, which flies to it on the page; MCP says the call that opens it
    let (_, _, hits) = page_hits(port, "reclaim", "&kind=area");
    assert_eq!(hits, vec![("area".to_string(), "Baggage / Arrival and reclaim".to_string())]);
    let m: Json = serde_json::from_str(&tool(port, "search", json!({ "query": "reclaim", "kind": "area" }))).unwrap();
    assert_eq!(m["hits"][0]["name"], "Baggage / Arrival and reclaim", "{}", m);
    assert_eq!(m["hits"][0]["next"], "summary(area=\"Baggage / Arrival and reclaim\")", "{}", m);
    assert!(m["hits"][0]["snippet"].as_str().unwrap().starts_with("sub-area of Baggage · 1 entity"), "{}", m);
    // a top area by its name
    let (_, _, top) = page_hits(port, "passengers", "&kind=area");
    assert_eq!(top.first(), Some(&("area".to_string(), "Passengers".to_string())), "{:?}", top);
    // an area narrows areas to itself and its sub-areas
    let mut inbag: Vec<String> = page_hits(port, "a", "&kind=area&area=Baggage").2.into_iter().map(|(_, n)| n).collect();
    inbag.sort();
    assert_eq!(inbag, vec!["Baggage", "Baggage / Arrival and reclaim", "Baggage / Screening"]);

    // "audit": the field set, with its fields and who includes it
    let (_, _, fs) = page_hits(port, "audit", "&kind=field_set");
    assert_eq!(fs, vec![("field_set".to_string(), "audit".to_string())]);
    let m: Json = serde_json::from_str(&tool(port, "search", json!({ "query": "audit", "kind": "field_set" }))).unwrap();
    assert_eq!((m["hits"][0]["next"].as_str(), m["hits"][0]["file"].as_str()), (Some("describe(\"audit\")"), Some("fields/audit.yaml")), "{}", m);
    assert!(m["hits"][0]["snippet"].as_str().unwrap().contains("2 fields · included by 1 entity"), "{}", m);
    let d = get(port, "/api/describe?name=audit");
    assert_eq!((d["kind"].as_str(), d["included_by"].clone()), (Some("field_set"), json!(["Bag"])), "{}", d);
    // a field set is in the areas of the entities that include it
    assert_eq!(page_hits(port, "audit", "&kind=field_set&area=Baggage").2.len(), 1);
    assert_eq!(page_hits(port, "audit", "&kind=field_set&area=Passengers").2.len(), 0);

    // "passenger services": the owner, and what they own; the calls that list it
    let (_, _, owners) = page_hits(port, "passenger services", "&kind=owner");
    // the whole name first, then a name with one of the words
    assert_eq!(owners, vec![("owner".to_string(), "Head of passenger services".to_string()), ("owner".to_string(), "Passenger flow planning lead".to_string())]);
    let m: Json = serde_json::from_str(&tool(port, "search", json!({ "query": "passenger services", "kind": "owner" }))).unwrap();
    let h = &m["hits"][0];
    assert!(h["snippet"].as_str().unwrap().contains("owns 1 metric · 1 guardrail · 1 entity"), "{}", h);
    assert!(h["next"].as_str().unwrap().contains("list(kind=\"metric\", owner=\"Head of passenger services\")"), "{}", h);
    // an owner is in the areas of what they own, review or approve
    let leads = |area: &str| page_hits(port, "manager", &format!("&kind=owner&area={}", enc(area))).2.into_iter().map(|(_, n)| n).collect::<Vec<_>>();
    assert_eq!(leads("Baggage"), vec!["Baggage operations manager"], "owns the area and approves stop_belt");
    assert!(leads("Passengers").is_empty());
    assert_eq!(mcp_hits(port, json!({ "query": "manager", "kind": "owner", "area": "Baggage" })), page_hits(port, "manager", "&kind=owner&area=Baggage").2);
    // a grade or a severity has no field sets or owners
    assert!(page_hits(port, "audit", "&grade=proposed").2.iter().all(|(k, _)| k != "field_set"));
    let (status, e) = http(port, "GET", "/api/search?q=lead&fields=1&kind=owner&severity=block", &[], None);
    assert_eq!(status, 400);
    assert!(e["error"].as_str().unwrap().contains("severity applies to guardrails, not to owners"), "{}", e);

    // in an unnarrowed search they come with the rest, on the page and in MCP and the CLI
    let (_, counts, all) = page_hits(port, "baggage", "");
    assert!(counts["area"].as_u64().unwrap() >= 1 && counts["owner"].as_u64().unwrap() >= 1, "{}", counts);
    assert_eq!(mcp_hits(port, json!({ "query": "baggage", "offset": 0 })), without_fields(&all));
    let (ok, out, _) = lorefile(&["search", "reclaim", "--dir", dir.to_str().unwrap(), "--no-examples"]);
    assert!(ok && out.lines().any(|l| l.starts_with("area") && l.contains("Baggage / Arrival and reclaim")), "{}", out);
}
