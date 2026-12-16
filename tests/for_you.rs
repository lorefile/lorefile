//! Tell owners (specs/2026-12-16-releases-and-email.md, Part B, core): what waits for one person, worked out once
//! (`needs::for_person`) and read three ways: the page's For you, `GET /api/needs?for=me` (what an app mails from),
//! and the events' `for` and `page`, end to end with the real binary. Lorefile itself sends no mail. The made-up
//! team: Dana Reyes owns the server and reviews Ads, Sam Lee owns `weekly_impressions`, Priya Shah owns Ads; Globex's
//! agent suggests.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LOGIN: &str = "for-you-test-login-0123456789-abcdefghijk";
const AGENT: &str = "for-you-test-agent-0123456789-abcdefghijk";
const METRICS: &str = "metrics:\n  - metric: weekly_impressions\n    description: Impressions in a week.\n    owner: Sam Lee\n    sql: select count(*) from impressions\n    decided:\n      - { by: Globex, at: 2026-12-15, statement: \"Is a week Monday to Sunday here?\", status: open }\n  - metric: leads_per_week\n    description: Leads in a week.\n    owner: Growth team\n    sql: select count(*) from leads\n    decided:\n      - { by: Globex, at: 2026-12-15, statement: \"Does a lead count twice?\", status: open }\n";
const CAMPAIGN: &str = "entity: Campaign\ndescription: One ad campaign.\nproperties:\n  campaign_id: { type: string, key: true, description: Its id. }\n";

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A folder of spaces with Acme in it.
fn acme(tag: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("lorefile-for-you-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("acme");
    for d in ["types", "logic"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("ontology.yaml"), "name: acme\nformat: 5\ndescription: Acme's ads.\nareas:\n  - name: Ads\n    owner: Priya Shah\n    reviewer: Dana Reyes\n    entities: [Campaign]\n  - name: Growth\n    owner: Growth team\n    entities: [Lead]\n").unwrap();
    fs::write(dir.join("types/campaign.yaml"), CAMPAIGN).unwrap();
    fs::write(dir.join("types/lead.yaml"), "entity: Lead\ndescription: Somebody who may buy.\nproperties:\n  lead_id: { type: string, key: true, description: Its id. }\n").unwrap();
    fs::write(dir.join("logic/metrics.yaml"), METRICS).unwrap();
    (root, dir)
}

struct Server {
    child: Child,
    port: u16,
    log: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.log);
    }
}

/// A server of this test's own, once it says itself that it listens.
fn serve(root: &Path, extra: &[&str]) -> Server {
    let args = [extra, &["--token", LOGIN, "--agent-token", AGENT]].concat();
    loop {
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let log = root.with_extension(format!("{}.log", port));
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lorefile"));
        cmd.args(["serve", "--dir", root.to_str().unwrap(), "--port", &port.to_string(), "--no-examples"]).args(&args).stdout(Stdio::null()).stderr(fs::File::create(&log).unwrap());
        let child = cmd.env_remove("LOREFILE_TOKEN").env_remove("LOREFILE_AGENT_TOKEN").env_remove("LOREFILE_PUBLIC_URL").spawn().unwrap();
        let mut srv = Server { child, port, log };
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            let said = fs::read_to_string(&srv.log).unwrap_or_default();
            let ended = srv.child.try_wait().unwrap().is_some();
            if !ended && said.lines().any(|l| l.starts_with("Edit ")) {
                return srv;
            }
            assert!(Instant::now() < until && (!ended || said.contains("cannot bind")), "the server did not start: {}", said);
            if ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// One request: (status, body).
fn raw(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n", method, path, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), String::from_utf8_lossy(&whole).into_owned())
}

/// A browser: its cookie, and the name somebody typed into it (none for a person of the team, who has one).
struct Browser {
    port: u16,
    cookie: String,
    typed: &'static str,
}

impl Browser {
    fn open(port: u16, token: &str, typed: &'static str) -> Browser {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\n\r\n", token, port).as_bytes()).unwrap();
        let mut head = String::new();
        let _ = s.read_to_string(&mut head);
        let set = head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie")).map(|(_, v)| v.trim().to_string())).unwrap_or_else(|| panic!("no cookie: {}", head));
        Browser { port, cookie: set.split(';').next().unwrap().to_string(), typed }
    }

    fn send(&self, method: &str, path: &str, typed: Option<&str>, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        let typed = typed.unwrap_or(self.typed);
        if !typed.is_empty() {
            h.push(("X-Lorefile-Me", typed));
        }
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        let (s, b) = raw(self.port, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, None, None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.send("POST", path, None, Some(&body));
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    /// What waits for this person, as an app reads it (nothing private).
    fn for_me(&self) -> Json {
        self.get("/api/needs?for=me")
    }
}

/// An MCP tool call with this bearer: the answer's text.
fn mcp(port: u16, bearer: &str, tool: &str, args: Json) -> String {
    let auth = format!("Bearer {}", bearer);
    let (_, b) = raw(port, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
    let j: Json = serde_json::from_str(&b).unwrap_or_default();
    j["result"]["content"][0]["text"].as_str().unwrap_or(&b).to_string()
}

fn queued(text: &str) -> String {
    serde_json::from_str::<Json>(text).ok().and_then(|j| j["queued"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("not queued: {}", text))
}

/// The events log's lines of one kind, once at least `n` are there: a request's events are told after its answer.
fn told(log: &Path, kind: &str, n: usize) -> Vec<Json> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let lines: Vec<Json> = fs::read_to_string(log).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<Json>(l).ok()).filter(|j| j["kind"] == kind).collect();
        if lines.len() >= n || Instant::now() > until {
            assert!(lines.len() >= n, "{} {} events, not {}: {}", lines.len(), kind, n, fs::read_to_string(log).unwrap_or_default());
            return lines;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn kinds(j: &Json) -> Vec<String> {
    j["items"].as_array().unwrap_or_else(|| panic!("no items: {}", j)).iter().map(|i| format!("{} {}", i["kind"].as_str().unwrap(), i["on"].as_str().unwrap())).collect()
}

#[test]
fn what_waits_for_each_person_is_theirs_alone_and_every_wait_is_one_event() {
    if !has_git() {
        return;
    }
    let (root, dir) = acme("story");
    let events = root.with_extension("events.jsonl");
    let srv = serve(&root, &["--allow-edit", "--require-review", "--events-log", events.to_str().unwrap()]);
    let port = srv.port;
    let dana = Browser::open(port, LOGIN, "Dana Reyes");
    let add = |name: &str| dana.ok("/api/team", json!({ "name": name }))["added"]["token"].as_str().unwrap().to_string();
    let (sam_token, priya_token) = (add("Sam Lee"), add("Priya Shah"));
    let (sam, priya) = (Browser::open(port, &sam_token, ""), Browser::open(port, &priya_token, ""));

    // overnight, Globex's agent suggests a change to Sam's metric, and one to Campaign, which nobody owns (Ads: Priya)
    let on_sams = queued(&mcp(port, AGENT, "propose_change", json!({ "file": "logic/metrics.yaml", "content": METRICS.replace("Impressions in a week.", "Impressions in a week, Monday to Sunday."), "reason": "a week" })));
    let on_campaign = queued(&mcp(port, AGENT, "propose_change", json!({ "file": "types/campaign.yaml", "content": CAMPAIGN.replace("One ad campaign.", "One ad campaign, on one network."), "reason": "networks" })));
    let created = told(&events, "proposal_created", 2);
    let of = |id: &str| created.iter().find(|e| e["id"] == id).cloned().unwrap();
    assert_eq!((of(&on_sams)["for"].clone(), of(&on_sams)["page"].as_str()), (json!(["Sam Lee"]), Some(format!("#review/{}", on_sams).as_str())), "{}", of(&on_sams));
    assert_eq!(of(&on_campaign)["for"], json!(["Priya Shah", "Dana Reyes"]), "falls to the area's owner and reviewer");

    // Sam's: two things, each with why
    let sams = sam.for_me();
    assert_eq!((sams["person"].as_str(), sams["total"].as_u64(), sams["split"].as_bool()), (Some("Sam Lee"), Some(2), Some(true)), "{:#}", sams);
    assert_eq!(kinds(&sams), ["suggestion weekly_impressions", "open_question weekly_impressions"]);
    assert_eq!((sams["items"][0]["why"].as_str(), sams["items"][0]["page"].as_str()), (Some("you own it"), Some(format!("#review/{}", on_sams).as_str())));
    assert_eq!(sams["items"][1]["words"], "Is a week Monday to Sunday here?");
    // the Growth team's metric's question is nobody's: counted, never anyone's
    assert_eq!(sams["nobody"]["open_questions"], 1, "{:#}", sams["nobody"]);
    // Priya's: the suggestion on Campaign. Not Dana's, though she reviews Ads: with a required review, what came in
    // with the owner's agent token counts as hers, and another person accepts it
    let priyas = priya.for_me();
    assert_eq!((kinds(&priyas), priyas["items"][0]["why"].as_str()), (vec!["suggestion Campaign".to_string()], Some("you own its area, Ads")));
    let danas = dana.for_me();
    assert_eq!((danas["person"].as_str(), danas["total"].as_u64()), (Some("Dana Reyes"), Some(0)), "{:#}", danas);

    // nobody reads another's: no for= but me, and a person of the team is who they signed in as, whatever they type
    for asked in ["/api/needs", "/api/needs?for=Sam%20Lee", "/api/needs?for=sam"] {
        let (s, j) = priya.send("GET", asked, None, None);
        assert_eq!(s, 400, "{}: {}", asked, j);
    }
    let (_, typed) = priya.send("GET", "/api/needs?for=me", Some("Sam Lee"), None);
    assert_eq!((typed["person"].as_str(), kinds(&typed)), (Some("Priya Shah"), vec!["suggestion Campaign".to_string()]), "{:#}", typed);
    // the owner with no name typed: nobody to split for (one unnamed owner sees Needs you as before)
    let unnamed = Browser::open(port, LOGIN, "").for_me();
    assert_eq!((unnamed["person"].clone(), unnamed["split"].as_bool()), (Json::Null, Some(false)), "{:#}", unnamed);
    // an agent's token is no person
    let (_, agent) = raw(port, "GET", "/api/needs?for=me", &[("Authorization", &format!("Bearer {}", AGENT))], "");
    assert!(agent.contains("\"person\":null") || agent.contains("error"), "{}", agent);

    // Sam's Claude saves to his branch; he asks Priya and Dana for a review: one event, and it waits for them, not him
    let claude = sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    let saved = mcp(port, &claude, "propose_patch", json!({ "op": "add_term", "term": "reach", "means": "Campaign", "reason": "the word the team uses" }));
    assert!(saved.contains("your branch"), "{}", saved);
    sam.ok("/api/draft/ask", json!({ "says": "The word for the board pack." }));
    let asked = told(&events, "review_asked", 1).remove(0);
    let review = asked["id"].as_str().unwrap().to_string();
    assert_eq!((asked["person"].as_str(), asked["by"]["name"].as_str(), asked["saves"].as_u64(), asked["says"].as_str(), asked["for"].clone()), (Some("Sam Lee"), Some("Sam Lee"), Some(1), Some("The word for the board pack."), json!([])), "{}", asked);
    assert_eq!(asked["page"].as_str(), Some(format!("#publish/of:{}", review.trim_start_matches("draft-")).as_str()));
    let priyas = priya.for_me();
    assert_eq!(kinds(&priyas)[0], "review_asked Sam Lee", "{:#}", priyas);
    assert_eq!((priyas["items"][0]["words"].as_str(), priyas["items"][0]["says"].as_str()), (Some("Sam Lee asks you to review 1 save"), Some("The word for the board pack.")));
    assert!(!kinds(&sam.for_me()).iter().any(|k| k.starts_with("review_asked")), "never one's own");

    // Priya says Not now: it waits for Sam
    let (s, j) = priya.send("POST", "/api/proposals/dismiss", None, Some(&json!({ "id": review, "why": "Say which network first." })));
    assert_eq!(s, 200, "{}", j);
    let answered = told(&events, "review_answered", 1).remove(0);
    assert_eq!((answered["answer"].as_str(), answered["for"].clone(), answered["why"].as_str(), answered["by"]["name"].as_str(), answered["page"].as_str()), (Some("not_now"), json!(["Sam Lee"]), Some("Say which network first."), Some("Priya Shah"), Some("#publish")), "{}", answered);
    let back = sam.for_me();
    assert_eq!(kinds(&back)[0], "came_back your branch", "{:#}", back);
    assert_eq!(back["items"][0]["words"], "Priya Shah said not now on your branch");

    // he asks again, and she accepts all of it: one more answer, to History
    sam.ok("/api/draft/ask", json!({}));
    told(&events, "review_asked", 2);
    let seen = priya.get(&format!("/api/draft/saves?draft={}", review.trim_start_matches("draft-")))["seen"].clone();
    let (s, j) = priya.send("POST", "/api/proposals/accept", None, Some(&json!({ "id": review, "seen": seen })));
    assert_eq!(s, 200, "{}", j);
    let all = told(&events, "review_answered", 2);
    assert_eq!((all[1]["answer"].as_str(), all[1]["for"].clone(), all[1]["page"].as_str(), all[1]["left"].as_u64()), (Some("accepted"), json!(["Sam Lee"]), Some("#history"), Some(0)), "{}", all[1]);
    assert!(fs::read_to_string(dir.join("glossary.yaml")).unwrap().contains("reach"));

    // Priya accepts the suggestion on Sam's metric: it is off his next answer
    let fp = priya.get(&format!("/api/proposals/{}/review", on_sams))["fingerprint"].clone();
    let (s, j) = priya.send("POST", "/api/proposals/accept", None, Some(&json!({ "id": on_sams, "seen": fp })));
    assert_eq!(s, 200, "{}", j);
    assert_eq!(kinds(&sam.for_me()), ["open_question weekly_impressions"]);
    drop(srv);
    let _ = fs::remove_file(&events);
    let _ = fs::remove_dir_all(&root);
}

/// The engineer's review (0.4.23): a person's own AI hears what waits for them over MCP (`needs_you`'s `for_you`),
/// in a space that keeps a private definition too, where it reads the public view; and nothing private is said.
#[test]
fn a_persons_ai_hears_for_you_in_a_space_with_a_private_definition() {
    if !has_git() {
        return;
    }
    let (root, dir) = acme("mcp");
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/pay.yaml"), "entity: PayBand\ndescription: The pay bands, agreed at the quokka review.\nproperties:\n  band_id: { type: string, key: true, description: Its id. }\n").unwrap();
    // Globex's question on Sam's metric names the private entity
    fs::write(dir.join("logic/metrics.yaml"), METRICS.replace("Is a week Monday to Sunday here?", "Is a week Monday to Sunday here, as in PayBand?")).unwrap();
    let srv = serve(&root, &["--allow-edit", "--require-review"]);
    let port = srv.port;
    let dana = Browser::open(port, LOGIN, "Dana Reyes");
    let sam_token = dana.ok("/api/team", json!({ "name": "Sam Lee" }))["added"]["token"].as_str().unwrap().to_string();
    let sam = Browser::open(port, &sam_token, "");
    let claude = sam.ok("/api/tokens", json!({ "app": "Claude" }))["made"]["token"].as_str().unwrap().to_string();
    let said = mcp(port, &claude, "needs_you", json!({}));
    let j: Json = serde_json::from_str(&said).unwrap_or_else(|_| panic!("not JSON: {}", said));
    assert_eq!((j["for_you"]["person"].as_str(), j["for_you"]["split"].as_bool()), (Some("Sam Lee"), Some(true)), "{:#}", j);
    // the question names a private definition: held back and counted, never said
    assert_eq!((j["for_you"]["total"].as_u64(), j["for_you"]["held_back"].as_u64()), (Some(0), Some(1)), "{:#}", j["for_you"]);
    assert!(!said.contains("PayBand") && !said.contains("quokka"), "{}", said);
    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
