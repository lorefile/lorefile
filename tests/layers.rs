//! The Layers (readiness spec, Part 5 and work package 6), end to end with the real binary.
//!
//! One narrowing is one question, asked the same way of the Overview (`/api/layers` tiles and
//! the guardrails on each tile), the Graph (`/api/layers?about=` around its centre), the List
//! (`/api/plane?list=1`), `/api/list` and MCP's `list`: they all narrow with
//! `Ontology::select`, so they give the same names. The readiness check: "Guardrails only ·
//! Baggage · not yet accepted".
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use serde_json::{json, Value as Json};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16, edit: bool) -> Server {
    let mut args = vec!["serve", "--no-examples", "--no-auth", "--host", "127.0.0.1"];
    if edit {
        args.push("--allow-edit");
    }
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(&args)
        .args(["--port", &port.to_string(), "--dir"])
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

fn http(port: u16, method: &str, path: &str, body: &str) -> (u16, Json) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nContent-Length: {}\r\n\r\n{}",
        method,
        path,
        port,
        body.len(),
        body
    );
    s.write_all(req.as_bytes()).unwrap();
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
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, serde_json::from_slice(&body).unwrap_or(Json::Null))
}

fn get(port: u16, path: &str) -> Json {
    let (status, j) = http(port, "GET", path, "");
    assert_eq!(status, 200, "{}: {}", path, j);
    j
}

/// Every name a paged `/api/list` gives for one kind and narrowing.
fn api_names(port: u16, kind: &str, query: &str) -> Vec<String> {
    let key = if kind == "guardrail" { "id" } else { "name" };
    let mut out = Vec::new();
    let mut offset = 0;
    loop {
        let j = get(port, &format!("/api/list?kind={}&{}&offset={}&limit=500", kind, query, offset));
        let rows = j["rows"].as_array().unwrap();
        out.extend(rows.iter().map(|r| r[key].as_str().unwrap_or("").to_string()));
        match j["next"].as_u64() {
            Some(n) => offset = n as usize,
            None => break,
        }
    }
    out
}

/// Every name the List view gives (its rows' keys, `c:ID` for a guardrail), all pages.
fn list_view_names(port: u16, query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut offset = 0;
    loop {
        let j = get(port, &format!("/api/plane?list=1&{}&offset={}&limit=500", query, offset));
        let rows = j["rows"].as_array().unwrap();
        out.extend(rows.iter().map(|r| r["key"].as_str().unwrap_or("").to_string()));
        offset += rows.len();
        if rows.is_empty() || offset >= j["total"].as_u64().unwrap() as usize {
            break;
        }
    }
    out
}

/// MCP's `list` over stdio, every page: the names its lines start with.
fn mcp_names(dir: &Path, args: Json) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for _ in 0..200 {
        let mut a = args.clone();
        a["offset"] = json!(out.len());
        a["limit"] = json!(200);
        let text = mcp_text(dir, "list", a);
        let page: Vec<String> = text.lines().filter(|l| l.starts_with("- ")).map(|l| l[2..].split([' ', '(']).next().unwrap_or("").to_string()).collect();
        if page.is_empty() {
            assert!(out.is_empty() || text.contains("past the last") || !text.contains("more not shown"), "{}", text);
            break;
        }
        out.extend(page);
        if !text.contains("more not shown") {
            break;
        }
    }
    out
}

fn mcp_text(dir: &Path, tool: &str, args: Json) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":args}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let line = String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").to_string();
    let j: Json = serde_json::from_str(&line).unwrap();
    assert!(j["result"]["isError"] != json!(true), "{} {}: {}", tool, args, j);
    j["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// A value for the address, as the page sends it.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn set(v: &[String]) -> BTreeSet<String> {
    v.iter().cloned().collect()
}

/// The synthetic airport (a large space, "Top / Sub" areas) with some Baggage guardrails graded:
/// two accepted through the page, two that an agent wrote (proposed). Returns the space and the
/// accepted and proposed ids.
fn graded_airport(seed: u64, port: u16) -> (synth::Made, Vec<String>, Vec<String>) {
    let made = synth::airport(0.3, seed);
    let srv = serve(&made.dir, port, true);
    let ids = api_names(port, "guardrail", "area=Baggage");
    assert!(ids.len() >= 8, "Baggage has guardrails to grade: {:?}", ids);
    let picked: Vec<String> = ids.iter().step_by(ids.len() / 4).take(4).cloned().collect();
    for id in &picked {
        let (status, r) = http(port, "POST", "/api/trust", &json!({ "op": "accept", "kind": "guardrail", "name": id, "by": "Test" }).to_string());
        assert!(status == 200 && r["written"] == true, "accept {}: {} {}", id, status, r);
    }
    drop(srv);
    // two of them as an agent's direct save leaves them: written, nobody reviewed
    let path = made.dir.join("trust.yaml");
    let text = fs::read_to_string(&path).unwrap();
    let proposed: Vec<String> = picked[2..].to_vec();
    let text: String = text
        .lines()
        .map(|l| if proposed.iter().any(|id| l.trim_start().starts_with(&format!("{}:", id))) { l.replace("grade: accepted", "grade: proposed") } else { l.to_string() })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&path, text + "\n").unwrap();
    (made, picked[..2].to_vec(), proposed)
}

#[test]
fn guardrails_only_baggage_not_yet_accepted_is_one_set_on_every_view_and_over_mcp() {
    let port = 7961;
    let (made, accepted, proposed) = graded_airport(61, port);
    let srv = serve(&made.dir, port, false);
    let narrow = "area=Baggage&grade=not_accepted";

    // /api/list (every list screen) and MCP's list
    let api = api_names(port, "guardrail", narrow);
    let all_baggage = api_names(port, "guardrail", "area=Baggage");
    let mcp = mcp_names(&made.dir, json!({ "kind": "guardrail", "area": "Baggage", "grade": "not_accepted" }));
    assert!(!api.is_empty(), "the narrowing has something in it");
    assert_eq!(set(&api), set(&mcp), "the page's /api/list and MCP's list give the same names");
    assert_eq!(api.len(), all_baggage.len() - accepted.len(), "every Baggage guardrail but the two a person accepted");
    for id in &accepted {
        assert!(!api.contains(id), "{} was accepted: not in 'not yet accepted'", id);
    }
    for id in &proposed {
        assert!(api.contains(id), "{} an agent wrote: still not accepted", id);
    }
    // the sub-areas are inside their top area: Baggage is "Baggage / …"
    let sub = get(port, "/api/layers?show=guardrail&area=Baggage")["areas"].as_array().unwrap().iter().filter(|a| a[0].as_str().unwrap().starts_with("Baggage / ") && a[1].as_u64().unwrap() > 0).count();
    assert!(sub >= 3, "Baggage's sub-areas carry its guardrails");

    // the List: Layers → Guardrails only, the same narrowing
    let list = list_view_names(port, &format!("show=guardrail&{}", narrow));
    assert!(list.iter().all(|k| k.starts_with("c:")), "guardrails only: {:?}", &list[..list.len().min(5)]);
    assert_eq!(set(&list.iter().map(|k| k[2..].to_string()).collect::<Vec<_>>()), set(&api), "the List shows the same set");

    // the Overview: the count, and the guardrails on each tile (what Notes lists when it is clicked)
    let lay = get(port, &format!("/api/layers?show=guardrail&tiles=1&{}", narrow));
    assert_eq!(lay["counts"]["guardrail"], json!(api.len()), "{}", lay["counts"]);
    assert!(lay["counts"]["entity"].as_u64().is_some());
    let tiles: HashMap<String, Json> = lay["tiles"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    assert!(tiles.values().all(|t| t[0] == 0), "entities are not shown: no tile passes as an entity");
    let mut on_tiles: BTreeSet<String> = BTreeSet::new();
    let mut lit = 0;
    for (e, t) in &tiles {
        let n = t[1].as_u64().unwrap() as usize;
        if n == 0 {
            continue;
        }
        lit += 1;
        let here = api_names(port, "guardrail", &format!("{}&on={}", narrow, enc(e)));
        assert_eq!(here.len(), n, "{}'s tile counts what Notes lists", e);
        assert!(["block", "warn", "info"].contains(&t[4].as_str().unwrap()), "the worst severity: {}", t);
        on_tiles.extend(here);
    }
    assert!(lit > 0);
    assert_eq!(on_tiles, set(&api), "the tiles together show the same set");

    // the Graph: around each centre, the narrowing keeps list(about=centre) with the same filters
    for e in tiles.keys().take(4) {
        let g = get(port, &format!("/api/layers?names=1&about={}&show=entity,guardrail&{}", enc(e), narrow));
        let around: Vec<String> = g["names"]["guardrail"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
        let agent = mcp_names(&made.dir, json!({ "kind": "guardrail", "area": "Baggage", "grade": "not_accepted", "about": e }));
        assert_eq!(set(&around), set(&agent), "the Graph around {} keeps what list(about) gives", e);
        assert!(set(&around).is_subset(&set(&api)), "and nothing outside the set");
    }
    drop(srv);
}

#[test]
fn the_other_filters_narrow_the_same_way_and_each_narrows_the_others_choices() {
    let made = synth::readiness(220, 62);
    let port = 7962;
    let _srv = serve(&made.dir, port, false);
    // kind of: an entity and its kinds, at any depth; agents ask the same
    let parents = get(port, "/api/layers?show=entity")["parents"].as_array().unwrap().clone();
    assert!(!parents.is_empty(), "the space has kinds");
    let p = parents[0][0].as_str().unwrap().to_string();
    let fam = api_names(port, "entity", &format!("kind_of={}", enc(&p)));
    assert!(fam.contains(&p) && fam.len() >= 2, "{} and its kinds: {:?}", p, fam);
    assert_eq!(set(&fam), set(&mcp_names(&made.dir, json!({ "kind": "entity", "kind_of": p }))));
    let guards = api_names(port, "guardrail", &format!("kind_of={}", enc(&p)));
    assert_eq!(set(&guards), set(&mcp_names(&made.dir, json!({ "kind": "guardrail", "kind_of": p }))));

    // owner: the choices are the owners who have something with the other filters on
    let area = get(port, "/api/list?kind=area&limit=1")["rows"][0]["name"].as_str().unwrap().to_string();
    let lay = get(port, &format!("/api/layers?show=entity,guardrail&area={}", enc(&area)));
    let owners: Vec<String> = lay["owners"].as_array().unwrap().iter().map(|o| o[0].as_str().unwrap().to_string()).collect();
    assert!(!owners.is_empty());
    let everywhere = get(port, "/api/layers?show=entity,guardrail")["owners"].as_array().unwrap().len();
    assert!(owners.len() <= everywhere);
    let o = &owners[0];
    let mine = api_names(port, "entity", &format!("area={}&owner={}", enc(&area), enc(o)));
    assert!(!mine.is_empty(), "{} owns something in {}", o, area);
    assert_eq!(set(&mine), set(&mcp_names(&made.dir, json!({ "kind": "entity", "area": area, "owner": o }))));

    // a filter a kind cannot carry: none of that kind, and the reason in words
    let g = get(port, "/api/layers?grade=not_accepted");
    assert_eq!(g["counts"]["action"], json!(0));
    assert!(g["why"]["action"].as_str().unwrap().contains("grade"), "{}", g["why"]);
    assert_eq!(g["counts"]["entity"], json!(220), "no data binding is graded: every entity is not yet accepted");

    // the light: what needs a look, as the drawing shows it
    let look = api_names(port, "entity", "light=look");
    let plane = get(port, "/api/plane?list=1&show=entity&sort=name&limit=500");
    let drawn: BTreeSet<String> = plane["rows"].as_array().unwrap().iter().filter(|r| r["light"] == "red" || r["light"] == "amber").map(|r| r["key"].as_str().unwrap()[2..].to_string()).collect();
    assert_eq!(set(&look), drawn, "needs a look = red or amber on the drawing");
    let (status, bad) = http(port, "GET", "/api/list?kind=guardrail&light=purple", "");
    assert_eq!(status, 400, "{}", bad);
    let (status, bad) = http(port, "GET", "/api/layers?area=Nowhere", "");
    assert_eq!(status, 400, "a mistyped area is said, not answered as nothing: {}", bad);
    assert!(bad["error"].as_str().unwrap().contains("Nearest"));

    // changed this week: nothing is in git here, and nothing was accepted: nothing changed
    assert_eq!(get(port, "/api/layers?changed=1")["counts"]["entity"], json!(0));
}

#[test]
fn a_small_space_draws_as_before_when_nothing_narrows() {
    // the List without `show` keeps its rows; with every kind shown it adds guardrails, actions and links
    let dir: PathBuf = std::env::temp_dir().join(format!("lorefile-layers-small-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    synth::copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("ecommerce"), &dir);
    let port = 7963;
    let srv = serve(&dir, port, false);
    let before = get(port, "/api/plane?list=1&limit=500");
    let kinds: BTreeSet<String> = before["rows"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap().to_string()).collect();
    assert!(kinds.iter().all(|k| ["space", "entity", "metric", "source", "agent"].contains(&k.as_str())), "{:?}", kinds);
    let all = get(port, "/api/plane?list=1&limit=500&show=entity,guardrail,link,action,metric,source,agent");
    let n = |k: &str| all["rows"].as_array().unwrap().iter().filter(|r| r["kind"] == k).count();
    let s = get(port, "/api/summary");
    assert_eq!(n("guardrail"), s["constraints"].as_array().unwrap().len());
    assert_eq!(n("action"), s["actions"].as_array().unwrap().len());
    assert_eq!(n("link"), s["relationships"].as_array().unwrap().len());
    assert_eq!(n("entity"), s["types"].as_array().unwrap().len());
    // the layers' counts with nothing narrowing are the space's own
    let lay = get(port, "/api/layers");
    assert_eq!(lay["narrowed"], json!(false));
    assert_eq!(lay["counts"]["guardrail"], json!(n("guardrail")));
    assert_eq!(lay["counts"], lay["of"].as_object().map(|o| { let mut c = o.clone(); c.insert("area".into(), lay["counts"]["area"].clone()); json!(c) }).unwrap(), "nothing narrows: every count is the whole");
    drop(srv);
    let _ = fs::remove_dir_all(&dir);
}
