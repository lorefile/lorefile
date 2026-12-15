//! MCP at size (specs/2026-11-28-readiness-build-spec.md, Part 4, work package 4), end to end
//! over stdio on a synthetic 500-entity space: `summary` is a map, every answer stays under the
//! ceiling, and every answer that stops early names the exact call for the rest, which works.
//! A shipped example still answers the way it always did.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use serde_json::{json, Value as Json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

/// About 6,000 tokens: no answer is longer.
const CEILING: usize = 24 * 1024;

/// A 500-entity space in a folder of this test's own: the generator writes one folder per size,
/// so it runs one test at a time and its space is copied before the next one starts.
struct Space {
    dir: PathBuf,
    hub: String,
    typical: String,
    entities: usize,
    actions: usize,
}

impl Drop for Space {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn a500(tag: &str) -> Space {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let made = synth::readiness(500, 7);
    let dir = std::env::temp_dir().join(format!("lorefile-size-{}-{}", tag, std::process::id()));
    synth::copy_dir(&made.dir, &dir);
    Space { dir, hub: made.hub.clone(), typical: made.typical.clone(), entities: made.entities, actions: made.actions }
}

/// One agent talking to `lorefile mcp` over stdio, a request at a time.
struct Agent {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    id: u64,
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Agent {
    fn start(dir: &Path) -> Agent {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .args(["mcp", "--no-examples", "--dir"])
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("binary starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Agent { child, stdin, stdout, id: 0 }
    }

    fn rpc(&mut self, method: &str, params: Json) -> Json {
        self.id += 1;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params })).unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, line))
    }

    /// A tool's text, and whether it was an error.
    fn call(&mut self, name: &str, args: Json) -> (String, bool) {
        let r = self.rpc("tools/call", json!({ "name": name, "arguments": args }));
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text: {}", r)).to_string();
        assert!(text.len() <= CEILING, "{}({}) answered {} bytes, over the ceiling:\n{}", name, args, text.len(), &text[..2000.min(text.len())]);
        (text, r["result"]["isError"].as_bool().unwrap_or(false))
    }

    fn tool(&mut self, name: &str, args: Json) -> String {
        let (text, error) = self.call(name, args.clone());
        assert!(!error, "{}({}) failed: {}", name, args, text);
        text
    }
}

/// The "more" sentence of an answer: its `more` field when it is JSON, else the text itself.
fn more_of(text: &str) -> String {
    match serde_json::from_str::<Json>(text) {
        Ok(j) => j["more"].as_str().unwrap_or("").to_string(),
        Err(_) => text.to_string(),
    }
}

/// `Next: tool(key="text", key=12)` → the tool and its arguments, as an agent would read it.
fn next_call(text: &str) -> Option<(String, Json)> {
    let more = more_of(text);
    let at = more.find("Next: ")? + "Next: ".len();
    let rest = &more[at..];
    let open = rest.find('(')?;
    let name = rest[..open].to_string();
    let mut s = &rest[open + 1..];
    let mut args = serde_json::Map::new();
    loop {
        s = s.trim_start_matches([',', ' ']);
        if s.starts_with(')') || s.is_empty() {
            break;
        }
        let eq = s.find('=')?;
        let key = s[..eq].trim().to_string();
        let v = &s[eq + 1..];
        let end = if v.starts_with('"') {
            // the closing quote that is not escaped
            let b = v.as_bytes();
            let mut i = 1;
            while i < b.len() && !(b[i] == b'"' && b[i - 1] != b'\\') {
                i += 1;
            }
            i + 1
        } else {
            v.find([',', ')']).unwrap_or(v.len())
        };
        args.insert(key, serde_json::from_str(&v[..end]).ok()?);
        s = &v[end..];
    }
    Some((name, Json::Object(args)))
}

/// Follow "Next:" from a first answer until an answer says no more; every page, in order.
fn pages(agent: &mut Agent, name: &str, args: Json) -> Vec<String> {
    let mut out = vec![agent.tool(name, args)];
    while let Some((tool, args)) = next_call(out.last().unwrap()) {
        assert_eq!(tool, name, "the next part comes from the same tool: {}", out.last().unwrap());
        out.push(agent.tool(&tool, args));
        assert!(out.len() < 200, "paging never ends");
    }
    out
}

fn json(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text))
}

/// The names in `list` lines: "- Name (…": the word after the dash.
fn listed(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.split([' ', '(']).next().unwrap_or("").trim_matches('"').to_string()).collect()
}

#[test]
fn a_large_space_gets_a_map_and_every_answer_fits() {
    let made = a500("map");
    let mut a = Agent::start(&made.dir);
    let init = a.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } }));
    assert!(init["result"]["instructions"].as_str().unwrap().contains("In a large space `summary` is a map"), "the instructions say how to drill down");
    let tools = a.rpc("tools/list", json!({}));
    let list_tool = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "list").expect("a list tool");
    assert_eq!(list_tool["annotations"]["readOnlyHint"], true);

    let map = a.tool("summary", json!({}));
    assert!(map.contains("— ontology map") && map.contains("500 entities") && map.contains("## Areas (12)") && map.contains("## Start here") && map.contains("## How to go deeper"), "{}", map);
    assert!(map.contains(&format!("{} (", made.hub)), "the most linked entity is named: {}", map);
    // every area the map points at answers, and fits
    let areas: Vec<String> = map.lines().filter_map(|l| l.split("→ summary(area=").nth(1)).map(|a| serde_json::from_str::<String>(a.trim_end_matches(')')).unwrap()).collect();
    assert_eq!(areas.len(), 12, "{}", map);
    for area in &areas {
        let text = a.tool("summary", json!({ "area": area }));
        assert!(text.starts_with(&format!("# airport-synth-500 — {}\n", area)), "{}", &text[..200]);
        assert!(text.contains("## Types") && text.contains("## Rules"), "{}", text);
    }
    // an unknown area: the nearest names, not an error with nothing
    let (text, error) = a.call("summary", json!({ "area": "Airsid" }));
    assert!(error && text.contains("Nearest: Airside"), "{}", text);

    // the answers Part 1 measured, now under the ceiling (Agent::call checks each)
    for (tool, args) in [
        ("search", json!({ "query": "gate" })),
        ("search", json!({ "query": "a", "limit": 5000 })),
        ("describe", json!({ "name": made.hub })),
        ("describe", json!({ "name": made.typical })),
        ("neighbors", json!({ "name": made.hub })),
        ("neighbors", json!({ "name": made.hub, "depth": 3 })),
        ("constraints_for", json!({ "name": made.hub })),
        ("list", json!({ "kind": "guardrail" })),
        ("list", json!({ "kind": "link", "limit": 200 })),
    ] {
        a.tool(tool, args);
    }
    // a wrong action: the 8 nearest names, not all 150
    let (text, error) = a.call("validate", json!({ "action": "reasign_gate", "inputs": {} }));
    assert!(error && text.contains("Nearest of the") && text.matches(", ").count() <= 8, "{}", text);
}

#[test]
fn every_part_of_a_long_answer_is_one_named_call_away() {
    let made = a500("pages");
    let mut a = Agent::start(&made.dir);

    // describe of a hub, in pages (at this size it would just fit whole): fields in full, 30 links
    // a page, most linked first, every link once
    let first = json(&a.tool("describe", json!({ "name": made.hub, "limit": 30 })));
    assert!(first["properties"].as_array().unwrap().len() > 2, "the fields are all there");
    let total = first["links"]["total"].as_u64().unwrap() as usize;
    assert!(total > 60 && first["links"]["shown"] == 30 && first["links"]["by_area"].as_object().unwrap().len() > 3, "{}", first["links"]);
    let mut seen: Vec<String> = Vec::new();
    for p in pages(&mut a, "describe", json!({ "name": made.hub, "limit": 30 })) {
        let j = json(&p);
        for r in j["relationships"].as_array().unwrap() {
            seen.push(format!("out {} {}", r["name"], r["to"]));
        }
        for r in j["incoming"].as_array().unwrap() {
            seen.push(format!("in {} {}", r["name"], r["from"]));
        }
    }
    assert_eq!(seen.len(), total, "the pages hold every link");
    assert_eq!(seen.iter().collect::<HashSet<_>>().len(), total, "and none twice");

    // neighbors at depth 2: the first ring in pages, the second counted by area
    let ring = json(&a.tool("neighbors", json!({ "name": made.hub, "depth": 2 })));
    let total = ring["total"].as_u64().unwrap() as usize;
    assert!(ring["further"][0]["entities"].as_u64().unwrap() > 0, "{}", ring["further"]);
    let mut names: Vec<String> = Vec::new();
    for p in pages(&mut a, "neighbors", json!({ "name": made.hub, "depth": 2 })) {
        names.extend(json(&p)["nodes"].as_array().unwrap().iter().filter(|n| n["depth"] == 1).map(|n| n["name"].as_str().unwrap().to_string()));
    }
    assert_eq!(names.len(), total);
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), total);
    // narrowed by area: only neighbours there
    let area = ring["by_area"].as_object().unwrap().keys().next().unwrap().clone();
    let there = json(&a.tool("neighbors", json!({ "name": made.hub, "area": area })));
    assert_eq!(there["total"], ring["by_area"][&area], "{}", there);

    // list pages through every guardrail of an area, and the count matches its head line
    let pages_of = pages(&mut a, "list", json!({ "kind": "guardrail", "area": "Airside", "limit": 20 }));
    let head: usize = pages_of[0].split(':').nth(1).unwrap().split_whitespace().next().unwrap().replace(',', "").parse().unwrap();
    let all: Vec<String> = pages_of.iter().flat_map(|p| listed(p)).collect();
    assert_eq!(all.len(), head, "{}", pages_of[0]);
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), head);

    // search: a page, then the next, never the same hit twice
    let hits: Vec<String> = pages(&mut a, "search", json!({ "query": "gate", "limit": 40 })).iter().flat_map(|p| json(p)["hits"].as_array().unwrap().iter().map(|h| h["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()).collect();
    let total = json(&a.tool("search", json!({ "query": "gate" })))["total"].as_u64().unwrap() as usize;
    assert_eq!(hits.len(), total);
    assert_eq!(hits.iter().collect::<HashSet<_>>().len(), total);

    // resources/list: pages under the ceiling with MCP's cursor, every entity and action once
    let mut uris: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let r = a.rpc("resources/list", match &cursor { Some(c) => json!({ "cursor": c }), None => json!({}) });
        assert!(r["result"].to_string().len() <= CEILING, "a page fits");
        uris.extend(r["result"]["resources"].as_array().unwrap().iter().map(|x| x["uri"].as_str().unwrap().to_string()));
        match r["result"]["nextCursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
    }
    assert_eq!(uris.len(), 2 + made.entities + made.actions, "summary, glossary, every entity and every action");
    let bad = a.rpc("resources/list", json!({ "cursor": "soon" }));
    assert_eq!(bad["error"]["code"], -32602);
}

#[test]
fn list_and_search_narrow_by_kind_area_owner_grade_and_what_a_thing_is_about() {
    let made = a500("filters");
    let mut a = Agent::start(&made.dir);
    // only blocking guardrails of one area
    let text = a.tool("list", json!({ "kind": "guardrail", "area": "Baggage", "severity": "block", "limit": 200 }));
    assert!(text.starts_with("guardrails · area Baggage · severity block:"), "{}", text);
    assert!(text.lines().filter(|l| l.starts_with("- ")).all(|l| l.contains("[block]")), "{}", text);
    // what is about the hub: its neighbours, as many as neighbors counts
    let about = a.tool("list", json!({ "kind": "entity", "about": made.hub, "limit": 200 }));
    let ring = json(&a.tool("neighbors", json!({ "name": made.hub, "limit": 1 })));
    let head: usize = about.split(':').nth(1).unwrap().split_whitespace().next().unwrap().replace(',', "").parse().unwrap();
    assert_eq!(head, ring["total"].as_u64().unwrap() as usize, "{}", about);
    // the areas, each with the call that opens it
    let areas = a.tool("list", json!({ "kind": "area" }));
    assert!(areas.contains("areas: 12 in all") && areas.contains("→ summary(area=\"Airside\")"), "{}", areas);
    // owners: part of a name is enough
    let owned = a.tool("list", json!({ "kind": "entity", "owner": "okoro", "limit": 200 }));
    assert!(listed(&owned).len() > 3, "{}", owned);
    // a filter that does not apply to the kind, or a kind that does not exist, says what does
    let (text, error) = a.call("list", json!({ "kind": "link", "grade": "proposed" }));
    assert!(error && text.contains("grade applies to guardrails, metrics, words and entities"), "{}", text);
    let (text, error) = a.call("list", json!({ "kind": "frogs" }));
    assert!(error && text.contains("entity, link, guardrail"), "{}", text);
    let (text, error) = a.call("list", json!({ "kind": "action", "about": "Nobody" }));
    assert!(error && text.contains("No entity named 'Nobody'. Nearest:"), "{}", text);

    // search narrowed by kind and area
    let j = json(&a.tool("search", json!({ "query": "gate", "kind": "guardrail", "limit": 100 })));
    assert!(j["total"].as_u64().unwrap() > 0 && j["hits"].as_array().unwrap().iter().all(|h| h["kind"] == "constraint"), "{}", j);
    let j = json(&a.tool("search", json!({ "query": "airport", "kind": "entity", "area": "Terminal", "limit": 100 })));
    assert!(j["total"].as_u64().unwrap() > 5, "{}", j);
    for h in j["hits"].as_array().unwrap() {
        let d = json(&a.tool("describe", json!({ "name": h["name"] })));
        assert_eq!(d["domain"], "Terminal", "{}", h);
    }
    // in a large space, a tie goes to the more linked entity
    let j = json(&a.tool("search", json!({ "query": "airport", "kind": "entity", "limit": 3 })));
    let first = j["hits"][0]["name"].as_str().unwrap();
    assert_eq!(first, made.hub, "every entity's description says 'at the airport'; the hub is first: {}", j);
}

#[test]
fn a_shipped_example_answers_as_it_always_did() {
    // a copy, so nothing the server keeps lands in the repository
    let dir = std::env::temp_dir().join(format!("lorefile-size-ecommerce-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    synth::copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &dir);
    let cli = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["summary", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
    let whole = String::from_utf8_lossy(&cli.stdout).to_string();
    let mut a = Agent::start(&dir);
    // over MCP the summary has one more line near its top, the numbers a chat card draws (0.4.20)
    let summary = a.tool("summary", json!({}));
    assert!(summary.lines().nth(2).is_some_and(|l| l.starts_with("At a glance: ")), "{}", summary);
    let summary: String = summary.split_inclusive('\n').enumerate().filter(|(i, _)| !(2..=3).contains(i)).map(|(_, l)| l).collect();
    assert!(summary.starts_with(&whole) && !summary.contains("ontology map"), "the full summary, as `lorefile summary` prints it:\n{}", summary);
    // search answers with the bare list, describe and neighbors with no paging fields
    assert!(json(&a.tool("search", json!({ "query": "order" }))).is_array());
    let d = json(&a.tool("describe", json!({ "name": "Order" })));
    assert!(d.get("links").is_none() && d.get("more").is_none(), "{}", d);
    let n = json(&a.tool("neighbors", json!({ "name": "Order", "depth": 2 })));
    assert!(n.get("total").is_none() && n["nodes"].as_array().unwrap()[0].get("links").is_none(), "{}", n);
    // asking for a page works in a small space too
    let p = json(&a.tool("describe", json!({ "name": "Order", "limit": 2 })));
    assert_eq!(p["links"]["shown"], 2, "{}", p);
    drop(a);
    let _ = std::fs::remove_dir_all(&dir);
}
