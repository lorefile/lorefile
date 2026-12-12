//! The page loads in pages (readiness spec, work package 5), end to end with the real binary.
//! A space of more than 150 entities gets a small first answer, every list from `/api/list`
//! (filtered, sorted and paged by the server), the plane by area, and gzip when asked. A small
//! space keeps its whole first answer and plane, and its lists come from the same `/api/list`
//! with the same rows the page drew before.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use flate2::read::GzDecoder;
use serde_json::Value as Json;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child, Option<PathBuf>);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        if let Some(d) = &self.1 {
            let _ = fs::remove_dir_all(d);
        }
    }
}

fn serve(dir: &Path, port: u16, cleanup: Option<PathBuf>) -> Server {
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
    Server(child, cleanup)
}

/// GET; (status, headers in lower case, body bytes, chunks joined).
fn get(port: u16, path: &str, headers: &[(&str, &str)]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n", path, port);
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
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
    (status, head, body)
}

fn json(port: u16, path: &str) -> Json {
    let (status, _, body) = get(port, path, &[]);
    assert_eq!(status, 200, "{}: {}", path, String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

fn names(j: &Json, key: &str) -> Vec<String> {
    j["rows"].as_array().unwrap().iter().map(|r| r[key].as_str().unwrap_or("").to_string()).collect()
}

#[test]
fn a_large_space_answers_small_first_and_lists_in_pages() {
    let made = synth::readiness(240, 5);
    let port = 7381;
    let _srv = serve(&made.dir, port, None);

    // the first answer: counts and facts, no long lists
    let (_, _, raw) = get(port, "/api/summary", &[]);
    let o: Json = serde_json::from_slice(&raw).unwrap();
    assert!(raw.len() < 60 * 1024, "the first answer is {} bytes", raw.len());
    assert_eq!(o["paged"]["counts"]["entities"], 240);
    assert_eq!(o["paged"]["counts"]["links"], made.links);
    assert_eq!(o["paged"]["counts"]["guardrails"], made.guardrails);
    for k in ["types", "relationships", "constraints", "actions", "glossary", "metrics", "functions", "files"] {
        assert_eq!(o[k], serde_json::json!([]), "{} is left for /api/list", k);
    }
    assert_eq!(o["trust"]["items"], serde_json::json!([]));
    assert!(o["paged"]["facts"]["ready"].is_i64());
    let areas_listed: usize = o["domains"].as_array().unwrap().iter().map(|d| d["count"].as_u64().unwrap() as usize).sum();
    assert_eq!(areas_listed, 240, "every entity counts in one area");

    // entities, a page at a time, by area and then under their parents
    let p1 = json(port, "/api/list?kind=entity");
    assert_eq!((p1["total"].as_u64(), p1["rows"].as_array().unwrap().len(), p1["next"].as_u64()), (Some(240), 100, Some(100)));
    let p3 = json(port, "/api/list?kind=entity&offset=200");
    assert_eq!((p3["rows"].as_array().unwrap().len(), p3["next"].clone()), (40, Json::Null));
    let all: Vec<Json> = (0..3).flat_map(|i| json(port, &format!("/api/list?kind=entity&offset={}", i * 100))["rows"].as_array().unwrap().clone()).collect();
    let seen: HashSet<&str> = all.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(seen.len(), 240, "the pages hold every entity once");
    let order: Vec<&str> = o["domains"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    let places: Vec<usize> = all.iter().map(|r| order.iter().position(|a| *a == r["group"].as_str().unwrap()).unwrap()).collect();
    assert!(places.windows(2).all(|w| w[0] <= w[1]), "entities come area by area, in the areas' order");
    let first = &all[0];
    for k in ["name", "domain", "fields", "described", "has_source", "extends", "kinds", "depth", "grade"] {
        assert!(first.get(k).is_some(), "an entity row has {}", k);
    }
    // the filters MCP's list takes
    let q = json(port, &format!("/api/list?kind=entity&q={}", made.typical));
    assert!(names(&q, "name").contains(&made.typical));
    let area = first["group"].as_str().unwrap().to_string();
    let in_area = json(port, &format!("/api/list?kind=entity&area={}&limit=500", area.replace(' ', "%20")));
    assert!(names(&in_area, "group").iter().all(|g| *g == area));
    let out = json(port, &format!("/api/list?kind=entity&not_area={}&limit=500", area.replace(' ', "%20")));
    assert_eq!(in_area["total"].as_u64().unwrap() + out["total"].as_u64().unwrap(), 240);
    assert_eq!(json(port, "/api/list?kind=entity&count=1"), serde_json::json!({ "kind": "entity", "total": 240 }));
    // a search hit opens the page a row is on (screen gaps B5): where it sits, as listed
    let far = all[173]["name"].as_str().unwrap();
    assert_eq!(json(port, &format!("/api/list?kind=entity&count=1&at={}", far))["at"], 173);
    let around = json(port, &format!("/api/list?kind=entity&offset=123&at={}", far));
    assert_eq!(around["rows"][50]["name"], far, "the page from at - 50 has it at its middle");
    let by_name = json(port, "/api/list?kind=entity&sort=name&limit=500");
    let ns = names(&by_name, "name");
    assert!(ns.windows(2).all(|w| w[0].to_lowercase() <= w[1].to_lowercase()), "sort=name");
    // one entity's page: the words, the grades and what the Graph needs
    let d = json(port, &format!("/api/list?kind=entity&name={}&detail=1", made.hub));
    let row = &d["rows"][0];
    for k in ["terms", "grades", "advice", "guardrails", "actions", "action_rules", "functions"] {
        assert!(row.get(k).is_some(), "the detail row has {}", k);
    }

    // links under the entity they start at; guardrails under what they are checked on
    let links = json(port, "/api/list?kind=link&limit=500");
    assert_eq!(links["total"].as_u64(), Some(made.links as u64));
    let froms = names(&links, "from");
    let mut groups: Vec<&String> = froms.iter().collect();
    groups.dedup();
    assert_eq!(groups.len(), groups.iter().collect::<HashSet<_>>().len(), "each entity's links come together");
    let rules = json(port, "/api/list?kind=guardrail&limit=500");
    let at: Vec<String> = names(&rules, "applies_to");
    let mut runs: Vec<&String> = at.iter().collect();
    runs.dedup();
    assert_eq!(runs.len(), runs.iter().collect::<HashSet<_>>().len(), "each target's guardrails come together");
    let r0 = &rules["rows"][0];
    assert!(r0["when"].as_str().unwrap().starts_with("when") && r0["group"].is_string() && r0["grade"]["kind"] == "guardrail");
    let sev = &rules["by_severity"];
    assert_eq!(sev["block"].as_u64().unwrap() + sev["warn"].as_u64().unwrap() + sev["info"].as_u64().unwrap(), made.guardrails as u64);
    let blocks = json(port, "/api/list?kind=guardrail&severity=block&count=1");
    assert_eq!(blocks["total"], sev["block"]);
    // the jump list's rows come from the search answer, not from lists the page no longer holds (screen gaps B4)
    let id = r0["id"].as_str().unwrap();
    let hits = json(port, &format!("/api/search?q={}&limit=30&fields=1", id));
    let hit = hits.as_array().unwrap().iter().find(|h| h["kind"] == "constraint" && h["name"] == id).unwrap();
    assert_eq!((&hit["title"], &hit["severity"], &hit["grade"]["kind"]), (&r0["name"], &r0["severity"], &serde_json::json!("guardrail")), "{}", hit);
    let ehits = json(port, &format!("/api/search?q={}&limit=30&fields=1", made.typical));
    let ehit = ehits.as_array().unwrap().iter().find(|h| h["kind"] == "type" && h["name"] == made.typical.as_str()).unwrap();
    assert!(ehit["area"].is_string(), "{}", ehit);

    // files, root first; problems; sources with who uses them
    let files = json(port, "/api/list?kind=file&limit=500");
    let fs_: Vec<String> = files["rows"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect();
    assert!(!fs_[0].contains('/') && fs_.iter().skip_while(|f| !f.contains('/')).all(|f| f.contains('/')), "root files first");
    // nothing but W127 and W172: the synthetic space has rules no action's check runs (screen-gaps
    // batch 2), and links whose rows name nothing of the other end (0.4.14)
    let total = |q: &str| json(port, &format!("/api/list?kind=diagnostic{}", q))["total"].as_u64().unwrap();
    assert_eq!(total(""), total("&code=W127") + total("&code=W172"));
    // and the first answer lists a few of each, not hundreds
    let firsts = o["diagnostics"].as_array().unwrap();
    assert!(firsts.iter().filter(|d| d["code"] == "W172").count() <= 20 && firsts.iter().filter(|d| d["code"] == "W127").count() <= 20, "{}", firsts.len());
    let src = json(port, "/api/list?kind=source&limit=1");
    assert!(src["rows"][0]["used_count"].as_u64().unwrap() > 0);
    let (status, _, body) = get(port, "/api/list?kind=frog", &[]);
    assert_eq!(status, 400, "{}", String::from_utf8_lossy(&body));
    let (status, _, _) = get(port, "/api/list?kind=guardrail&grade=sideways", &[]);
    assert_eq!(status, 400);
}

#[test]
fn a_large_space_draws_by_area() {
    // sizes differ from test to test: the generator's folder is named by its size
    let made = synth::readiness(250, 9);
    let port = 7382;
    let _srv = serve(&made.dir, port, None);
    let far = json(port, "/api/plane");
    assert_eq!(far["partial"], true);
    assert_eq!(far["counts"]["entities"], 250);
    assert_eq!(far["counts"]["links"], made.links);
    // every entity has its place, in exactly one area
    let order = far["order"].as_object().unwrap();
    let placed: Vec<&str> = order.values().flat_map(|v| v.as_array().unwrap().iter().map(|n| n.as_str().unwrap())).collect();
    assert_eq!(placed.len(), 250);
    assert_eq!(placed.iter().collect::<HashSet<_>>().len(), 250);
    // the first plane carries each area's first places, and links only between what it carries
    let sent: HashSet<&str> = far["entities"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert!(sent.len() < 250 && sent.len() >= 3 * order.len().min(80), "{} entities sent", sent.len());
    for (_, o) in order {
        assert!(sent.contains(o[0].as_str().unwrap()), "an area's first place is sent");
    }
    let n = far["entities"].as_array().unwrap().len() as u64;
    for l in far["links"].as_array().unwrap() {
        assert!(l[0].as_u64().unwrap() < n && l[1].as_u64().map(|i| i < n).unwrap_or(true));
    }
    assert!(far["area_links"].as_array().map(|v| !v.is_empty()).unwrap_or(false), "the far view's bundles");

    // entities by name and by area, with every link that touches them
    let one = json(port, &format!("/api/plane?names={}", made.hub));
    assert_eq!(one["entities"].as_array().unwrap().len(), 1);
    assert_eq!(one["version"], far["version"]);
    assert!(one["links"].as_array().unwrap().iter().all(|l| l["from"] == made.hub.as_str() || l["to"] == made.hub.as_str()));
    let (area, members) = order.iter().next().unwrap();
    let a = json(port, &format!("/api/plane?area={}", area.replace(' ', "%20")));
    assert_eq!(a["entities"].as_array().unwrap().len(), members.as_array().unwrap().len());

    // the List's rows: entities, metrics, sources and agents, sorted and paged by the server
    let list = json(port, "/api/plane?list=1&limit=50");
    assert_eq!(list["total"].as_u64(), Some(250 + made.metrics as u64 + made.sources as u64));
    assert_eq!(list["rows"].as_array().unwrap().len(), 50);
    let by_name = json(port, "/api/plane?list=1&sort=name&limit=500");
    let ns: Vec<String> = names(&by_name, "name");
    assert!(ns.windows(2).all(|w| w[0].to_lowercase() <= w[1].to_lowercase() || w[0].contains('_') || w[1].contains('_')), "sorted by name");
    let none = json(port, "/api/plane?list=1&light=red");
    assert_eq!(none["total"], 0, "a clean space has nothing red");

    // nothing changed: the version answers alone
    let same = json(port, &format!("/api/plane?version={}", far["version"].as_str().unwrap()));
    assert_eq!(same["same"], true);
}

#[test]
fn answers_are_gzipped_when_the_client_asks() {
    let made = synth::readiness(200, 3);
    let port = 7383;
    let _srv = serve(&made.dir, port, None);
    let (_, plain_head, plain) = get(port, "/api/plane", &[]);
    assert!(!plain_head.contains("content-encoding"));
    let (status, head, packed) = get(port, "/api/plane", &[("Accept-Encoding", "gzip, deflate, br")]);
    assert_eq!(status, 200);
    assert!(head.contains("content-encoding: gzip") && head.contains("vary: accept-encoding"), "{}", head);
    assert!(packed.len() * 4 < plain.len(), "gzip: {} bytes for {}", packed.len(), plain.len());
    let mut out = Vec::new();
    GzDecoder::new(&packed[..]).read_to_end(&mut out).unwrap();
    assert_eq!(out, plain, "the same answer, packed");
    let (_, page_head, _) = get(port, "/", &[("Accept-Encoding", "gzip")]);
    assert!(page_head.contains("content-encoding: gzip"), "the page itself");
    // small answers go as they are
    let (_, small_head, _) = get(port, "/api/list?kind=entity&count=1", &[("Accept-Encoding", "gzip")]);
    assert!(!small_head.contains("content-encoding"));
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

#[test]
fn a_small_space_keeps_its_whole_answer_and_lists_the_same_rows() {
    let dir = std::env::temp_dir().join(format!("lorefile-pages-small-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain"), &dir);
    let port = 7384;
    let _srv = serve(&dir, port, Some(dir.clone()));
    let o = json(port, "/api/summary");
    assert!(o.get("paged").is_none(), "a small space has no paged first answer");
    let types = o["types"].as_array().unwrap();
    assert!(!types.is_empty());
    assert!(json(port, "/api/plane").get("partial").is_none(), "nor a plane by area");
    // the list's rows are the first answer's, plus what a row needs on its own
    let list = json(port, "/api/list?kind=entity&limit=500");
    assert_eq!(list["total"].as_u64(), Some(types.len() as u64));
    for row in list["rows"].as_array().unwrap() {
        let t = types.iter().find(|t| t["name"] == row["name"]).unwrap();
        for (k, v) in t.as_object().unwrap() {
            assert_eq!(&row[k], v, "{}.{}", row["name"], k);
        }
    }
    // in the order the Entities index has always shown: by area, as the first answer lists them
    let by_area: Vec<String> = o["domains"].as_array().unwrap().iter().flat_map(|d| {
        let mut ns: Vec<String> = d["types"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        ns.sort_by_key(|n| n.to_lowercase());
        ns
    }).collect();
    let listed = names(&list, "name");
    let flat: Vec<String> = types.iter().filter(|t| t["extends"].is_null()).map(|t| t["name"].as_str().unwrap().to_string()).collect();
    if flat.len() == types.len() {
        assert_eq!(listed, by_area, "no kinds: by area, then by name");
    }
    let links = json(port, "/api/list?kind=link&limit=500");
    assert_eq!(links["total"].as_u64(), Some(o["relationships"].as_array().unwrap().len() as u64));
    let rules = json(port, "/api/list?kind=guardrail&limit=500");
    assert_eq!(rules["total"].as_u64(), Some(o["constraints"].as_array().unwrap().len() as u64));
    let files = json(port, "/api/list?kind=file&limit=500");
    assert_eq!(files["total"].as_u64(), Some(o["files"].as_array().unwrap().len() as u64));
}
