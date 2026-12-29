//! A move that puts rows into the entity of the same name in another space (0.4.38): it goes through only when nothing
//! changes its meaning or is lost on the way, says whose descriptions are kept, waits when main changed the entity
//! since, and is taken back exactly.
//!
//! The made-up agency acme serves one folder: `acme-internal` and `client-globex`, whose files each test gives. Priya
//! moves things on her branch, Sam changes main in both.
#![cfg(feature = "serve")]

use lorefile::{Access, Role, ServeOptions, Server, Team};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "rows-join-login-0123456789abcdefghijklmno";
const AGENT: &str = "rows-join-agent-0123456789abcdefghijklmno";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn space(top: &Path, id: &str, manifest: &str, files: &[(&str, &str)]) {
    let d = top.join(id);
    let put = |rel: &str, text: &str| {
        let p = d.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("ontology.yaml", &format!("name: {}\nformat: 5\n{}", id, manifest));
    files.iter().for_each(|(rel, text)| put(rel, text));
    git(&d, &["init", "-q", "-b", "main"]);
    put(".gitignore", ".lorefile/\n");
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "first"]);
}

/// One entity with these lines among its fields, this row, and these lines after.
fn entity(name: &str, about: &str, fields: &str, row: &str, after: &str) -> String {
    let id = format!("{}_id", name.to_lowercase());
    format!("entity: {name}\ndescription: {about}\nproperties:\n  {id}: {{ type: string, key: true, description: Our number for it. }}\n{fields}{after}instances:\n  - {{ {id}: {row} }}\n")
}

const NAMED: &str = "  name: { type: string, description: What they are called. }\n";
const ORDER: (&str, &str) = ("types/order.yaml", "entity: Order\ndescription: One order a shopper placed.\nproperties:\n  order_id: { type: string, key: true, description: Its number. }\n");
const MEETING: (&str, &str) = ("types/meeting.yaml", "entity: Meeting\ndescription: One meeting.\nproperties:\n  meeting_id: { type: string, key: true, description: Its number. }\n");

struct Acme {
    dir: PathBuf,
    server: Server,
    priya: Browser,
    sam: Browser,
    _f: Folder,
}

fn acme(tag: &str, internal: &[(&str, &str)], globex: &[(&str, &str)]) -> Acme {
    acme_with(tag, internal, globex, None)
}

/// With another customer beside the first: `client-initech`.
fn acme_with(tag: &str, internal: &[(&str, &str)], globex: &[(&str, &str)], initech: Option<&[(&str, &str)]>) -> Acme {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-rows-join-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(&top).unwrap();
    space(&top, "acme-internal", "description: Our own contacts and notes.\n", internal);
    // a space keeps an entity of its own, whatever moves out
    space(&top, "client-globex", "description: Globex's shop.\n", &[globex, &[ORDER]].concat());
    if let Some(files) = initech {
        space(&top, "client-initech", "description: Initech's shop.\n", &[files, &[ORDER]].concat());
    }
    let team = Team::open(&top).unwrap();
    let priya = team.add_with("Priya", &Access::every(Role::Editor)).unwrap();
    let sam = team.add_with("Sam", &Access::every(Role::Editor)).unwrap();
    let server = Server::start(&top, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    Acme { priya: Browser::open(addr, &priya), sam: Browser::open(addr, &sam), dir: top.clone(), server, _f: Folder(top) }
}

/// The two spaces with a Contact each, of one shape: in-1 in acme-internal, gx-1 in client-globex.
fn contacts(tag: &str) -> Acme {
    let one = |row: &str| entity("Contact", "Somebody we talk to.", NAMED, row, "");
    acme(tag, &[("types/contact.yaml", &one("in-1, name: Dana"))], &[("types/contact.yaml", &one("gx-1, name: Kit"))])
}

fn moves(kind: &str, name: &str) -> Json {
    json!({ "names": [{ "kind": kind, "name": name }], "to": "acme-internal" })
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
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
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, String::from_utf8_lossy(&whole).into_owned())
}

/// A browser signed in with a token: its cookie.
struct Browser {
    addr: SocketAddr,
    cookie: String,
}

impl Browser {
    fn open(addr: SocketAddr, token: &str) -> Browser {
        let (status, head, _) = http(addr, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(status, 303, "{}", head);
        let cookie = head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.split(';').next().unwrap().to_string())).unwrap();
        Browser { addr, cookie }
    }

    fn send(&self, method: &str, path: &str, body: Option<&Json>) -> (u16, Json) {
        let mut h = vec![("Cookie", self.cookie.as_str())];
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        let (s, _, b) = http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default());
        (s, serde_json::from_str(&b).unwrap_or(Json::String(b)))
    }

    fn get(&self, path: &str) -> Json {
        let (s, j) = self.send("GET", path, None);
        assert_eq!(s, 200, "GET {}: {}", path, j);
        j
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.send("POST", path, Some(&body));
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    /// Connect ChatGPT from this person's page: its token.
    fn chatgpt(&self) -> String {
        self.ok("/api/tokens", json!({ "app": "ChatGPT" }))["made"]["token"].as_str().unwrap().to_string()
    }

    /// What is refused, in its words.
    fn no(&self, path: &str, body: Json) -> String {
        let (s, j) = self.send("POST", path, Some(&body));
        assert!(s >= 400, "POST {} went through: {}", path, j);
        j["error"].as_str().unwrap_or_else(|| panic!("no error: {}", j)).to_string()
    }
}

/// An MCP message with this bearer: the JSON-RPC answer.
fn mcp(addr: SocketAddr, bearer: &str, msg: Json) -> Json {
    let auth = format!("Bearer {}", bearer);
    let (s, _, b) = http(addr, "POST", "/mcp", &[("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
    assert_eq!(s, 200, "{}", b);
    serde_json::from_str(&b).unwrap()
}

/// A tool's answer text, and whether it was an error.
fn call(addr: SocketAddr, bearer: &str, tool: &str, args: Json) -> (String, bool) {
    let r = mcp(addr, bearer, json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }));
    (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"].as_bool().unwrap_or(false))
}

impl Acme {
    /// The file of a space on main, and on Priya's branch.
    fn main(&self, space: &str, file: &str) -> String {
        git(&self.dir.join(space), &["show", &format!("main:{}", file)])
    }
    fn branch(&self, space: &str, file: &str) -> String {
        git(&self.dir.join(space), &["show", &format!("drafts/priya:{}", file)])
    }
    /// Priya puts client-globex's entity into acme-internal's on her branch: the answer.
    fn joins(&self, name: &str) -> String {
        self.priya.ok("/s/client-globex/api/structure/move", moves("entity", name))["summary"].as_str().unwrap().to_string()
    }
    fn joins_from(&self, space: &str, name: &str) -> String {
        self.priya.ok(&format!("/s/{}/api/structure/move", space), moves("entity", name))["summary"].as_str().unwrap().to_string()
    }
    /// The same change asked for every way there is: what each refuses with, which must be one sentence.
    fn refused(&self, name: &str) -> String {
        let page = self.priya.no("/s/client-globex/api/structure/move", moves("entity", name));
        let look = self.priya.ok("/s/client-globex/api/structure/preview", moves("entity", name));
        assert_eq!(look["problem"], page.as_str(), "the preview says what the button would: {:#}", look);
        let (ai, bad) = call(self.server.addr(), &self.priya.chatgpt(), "propose_patch", json!({ "op": "move", "space": "client-globex", "to": "acme-internal", "names": [{ "kind": "entity", "name": name }], "reason": "Ours to keep" }));
        assert!(bad && ai.contains(page.trim_end_matches(" (nothing was written)")), "an AI hears the same: {}\n{}", ai, page);
        page
    }
    /// Sam changes one row of client-globex's Contact on main.
    fn sam_sets(&self, key: &str, name: &str) {
        self.sam_publishes("client-globex", json!({ "op": "set_row", "type": "Contact", "key": key, "set": { "name": name } }));
    }
    fn sam_publishes(&self, space: &str, op: Json) {
        self.sam.ok(&format!("/s/{}/api/patch", space), op);
        self.sam.ok(&format!("/s/{}/api/draft/publish", space), json!({}));
    }
    /// Somebody commits this text on main with git.
    fn commits(&self, space: &str, file: &str, text: &str) {
        let d = self.dir.join(space);
        fs::write(d.join(file), format!("{}\n", text)).unwrap();
        git(&d, &["commit", "-q", "-am", "By hand"]);
    }
    fn mine(&self) -> Json {
        self.priya.get("/api/structure")["mine"].clone()
    }
    fn update(&self) -> String {
        self.priya.ok("/api/structure/update", json!({}))["summary"].as_str().unwrap().to_string()
    }
    fn settle(&self, take: &str) -> Json {
        json!({ "name": "Contact", "take": take })
    }
}

/// Reviews of 0.4.38, A3: two hours became two minutes, a value the other list doesn't take went in, and the open
/// question went nowhere. Each is named, in one sentence, whichever way the move is asked for, and nothing is written.
#[test]
fn rows_that_would_mean_something_else_there_stay() {
    if !has_git() {
        return;
    }
    let ours = entity("CallNote", "What was said on a call.", "  length: { type: integer, unit: minutes, description: How long. }\n  mood: { type: enum, values: [good, bad], description: How it went. }\n", "a1, length: 30, mood: good", "");
    let globex = entity("CallNote", "What was said on a call.", "  length: { type: integer, unit: hours, description: How long. }\n  mood: { type: enum, values: [good, bad, tense], description: How it went. }\n", "g1, length: 2, mood: tense", "decided:\n  - { by: Dana, at: 2026-12-01, statement: \"Does Globex allow recordings?\", status: open }\n");
    let a = acme("meaning", &[("types/callnote.yaml", &ours)], &[("types/callnote.yaml", &globex)]);
    assert_eq!(a.refused("CallNote"), "client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: `length` is in hours here and minutes there; `mood` there takes good or bad only (row g1 says tense); its question “Does Globex allow recordings?” is only here. Settle these first, or give one of them another name. (nothing was written)");
    assert_eq!(a.branch("acme-internal", "types/callnote.yaml"), "", "nothing was written");
    assert!(a.mine().is_null(), "{:#}", a.mine());
    a.server.stop().unwrap();
}

/// A3 and B3: what the entity has that the other one lacks would be lost or left pointing at nothing: a field, filled or
/// not, a link, a guardrail about it. A long list is cut short, with how many more.
#[test]
fn what_only_this_one_has_is_named_and_stays() {
    if !has_git() {
        return;
    }
    let ours = entity("CallNote", "What was said on a call.", "", "a1", "");
    let one = |tag: &str, fields: &str, after: &str, more: &[(&str, &str)]| -> String {
        let globex = entity("CallNote", "What was said on a call.", fields, "g1", after);
        let mut files = vec![("types/callnote.yaml", globex.as_str()), MEETING];
        files.extend(more);
        let a = acme(tag, &[("types/callnote.yaml", &ours), MEETING], &files);
        let said = a.refused("CallNote");
        assert_eq!(a.branch("acme-internal", "types/callnote.yaml"), "", "nothing was written");
        a.server.stop().unwrap();
        said.strip_prefix("client-globex's CallNote and acme-internal's differ, so its rows can't go into that one as they are: ").and_then(|s| s.strip_suffix(". Settle these first, or give one of them another name. (nothing was written)")).unwrap_or_else(|| panic!("{}", said)).to_string()
    };
    let link = "relationships:\n  about: { to: Meeting, cardinality: many-to-one, via: meeting_id, description: The meeting it was. }\n";
    let meeting = "  meeting_id: { type: string, description: The meeting. }\n";
    let rule = ("constraints/rules.yaml", "constraints:\n  - { id: CN-1, name: Notes have a number, applies_to: CallNote, rule: 'defined(callnote_id)', severity: warn, rationale: We look them up by it. }\n");
    assert_eq!(one("field", "  mood: { type: string, description: How it went. }\n", "", &[]), "`mood` has no field there you can fill", "no row fills it, and it is lost all the same");
    assert_eq!(one("link", meeting, link, &[]), "`meeting_id` has no field there you can fill; its link `about` is only here");
    assert_eq!(one("rule", "", "", &[rule]), "its guardrail CN-1 is only here");
    let many: String = ["one", "two", "three", "four", "five", "six"].iter().map(|f| format!("  {}: {{ type: string, unit: x, sensitivity: personal, description: A field. }}\n", f)).collect();
    let asks: String = format!("decided:\n{}", ["Who?", "What?", "When?", "Where?", "Why?"].iter().map(|q| format!("  - {{ by: Dana, at: 2026-12-01, statement: \"{}\", status: open }}\n", q)).collect::<String>());
    let said = one("many", &many, &asks, &[]);
    assert!(said.ends_with("; and 2 more"), "{}", said);
}

/// Security review, B3: to an AI, which reads no private definition, a private field over there and one that isn't there
/// sound the same, and nothing of the private one is said. Priya on her page, who may read it, is told how it differs.
#[test]
fn a_private_field_there_sounds_like_one_that_isnt_there() {
    if !has_git() {
        return;
    }
    let globex = entity("CallNote", "What was said on a call.", "  score: { type: integer, unit: points, description: Out of ten. }\n", "g1, score: 4", "");
    let hidden = "  score: { type: enum, values: [low, high], unit: grades, private: true, description: Never tell the client. }\n";
    let ask = |tag: &str, fields: &str| -> (String, String) {
        let a = acme(tag, &[("types/callnote.yaml", &entity("CallNote", "What was said on a call.", fields, "a1", ""))], &[("types/callnote.yaml", &globex)]);
        let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "op": "move", "space": "client-globex", "to": "acme-internal", "names": [{ "kind": "entity", "name": "CallNote" }], "reason": "Ours to keep" }));
        assert!(bad, "{}", ai);
        let page = a.priya.no("/s/client-globex/api/structure/move", moves("entity", "CallNote"));
        a.server.stop().unwrap();
        (ai, page)
    };
    let (private, page) = ask("private", hidden);
    let (missing, _) = ask("missing", "");
    assert_eq!(private, missing);
    assert!(private.contains("`score` has no field there you can fill"), "{}", private);
    for told in ["grades", "low", "high", "Never tell", "rivate"] {
        assert!(!private.contains(told), "{} is told: {}", told, private);
    }
    assert!(page.contains("`score` is in points here and grades there"), "{}", page);
}

/// Engineering review: Globex's own descriptions went without a word. They may stay behind, and that is said in the
/// preview, in the answer, on the card and when it is published.
#[test]
fn descriptions_stay_behind_and_that_is_said_each_time() {
    if !has_git() {
        return;
    }
    let mood = |says: &str| format!("  mood: {{ type: string, description: {} }}\n", says);
    let ours = entity("CallNote", "One call, in our words.", &mood("How it went."), "a1, mood: good", "");
    let globex = entity("CallNote", "What Globex said.", &mood("How Globex felt."), "g1, mood: tense, decided: [{ by: Dana, at: 2026-12-01, statement: \"Call them back?\", status: open }]", "");
    let a = acme("words", &[("types/callnote.yaml", &ours)], &[("types/callnote.yaml", &globex)]);
    let kept = "acme-internal keeps its own words for CallNote and mood";
    let look = a.priya.ok("/s/client-globex/api/structure/preview", moves("entity", "CallNote"));
    assert!(look["words"].as_str().unwrap().contains(kept), "{:#}", look);
    assert_eq!((look["kept"][0].as_str(), look["moves"][0]["joined"].as_bool()), (Some(kept), Some(true)), "{:#}", look);
    assert!(a.joins("CallNote").contains(&format!("acme-internal had CallNote already, so its rows went into that one; {}", kept)));
    let card = a.mine();
    assert!(card["moves"][0]["words"].as_str().unwrap().contains(&format!("(its rows, into the CallNote there; {})", kept)), "{:#}", card);
    let there = a.branch("acme-internal", "types/callnote.yaml");
    assert!(there.contains("g1") && there.contains("a1") && there.contains("in our words") && !there.contains("Globex"), "{}", there);
    assert!(there.contains("Call them back?"), "a row brings its own question: {}", there);
    let done = a.priya.ok("/api/structure/publish", json!({}));
    assert!(done["summary"].as_str().unwrap().contains(kept), "{:#}", done);
    assert!(a.main("acme-internal", "types/callnote.yaml").contains("g1") && a.main("client-globex", "types/callnote.yaml").is_empty(), "moved");
    a.server.stop().unwrap();
}

/// The ordinary case: a client's contacts, of the same shape, go into acme's own, and nothing is said to stay behind.
#[test]
fn contacts_of_one_shape_go_into_acmes_own() {
    if !has_git() {
        return;
    }
    let a = contacts("plain");
    let said = a.joins("Contact");
    assert!(said.contains("acme-internal had Contact already, so its rows went into that one") && !said.contains("keeps"), "{}", said);
    a.priya.ok("/api/structure/publish", json!({}));
    let there = a.main("acme-internal", "types/contact.yaml");
    assert!(there.contains("in-1") && there.contains("gx-1"), "{}", there);
    assert_eq!(a.main("client-globex", "types/contact.yaml"), "");
    a.server.stop().unwrap();
}

/// C4: Sam adds a row on main after Priya's branch put the entity's rows elsewhere. Publishing took the entity out with
/// his row in neither place. It waits now, whether or not Priya pressed Update my branch, and nothing is half done.
#[test]
fn a_row_added_on_main_since_holds_publish_until_somebody_chooses() {
    if !has_git() {
        return;
    }
    let a = contacts("held");
    let before = a.main("client-globex", "types/contact.yaml");
    a.joins("Contact");
    a.sam_sets("gx-9", "Sam");
    // without Update: told to press it, before any step
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("Contact changed on main in client-globex since your branch put its rows into acme-internal: press Update my branch first"), "{}", no);
    assert!(!a.main("acme-internal", "types/contact.yaml").contains("gx-1"), "no step was taken");
    // with it: a choice, naming the row
    let clash = "Contact changed on main in client-globex after your branch put its rows into acme-internal (row gx-9 only on main): take main's, or keep yours and leave that behind";
    let up = a.update();
    assert!(up.contains(clash), "{}", up);
    let card = a.mine();
    assert!(card["clashes"][0]["main"].as_str().unwrap().contains("gx-9") && card["clashes"][0]["mine"].as_str().unwrap().contains("gx-1"), "{:#}", card);
    assert!(!card["clashes"][0]["mine"].as_str().unwrap().contains("in-1"), "acme-internal's own row is none of it: {:#}", card);
    assert!(card["problems"].to_string().contains("take main's, or keep yours"), "{:#}", card);
    assert!(a.priya.no("/api/structure/publish", json!({})).contains(clash));
    // pressing it again keeps the choice
    a.update();
    assert_eq!(a.mine()["clashes"], card["clashes"]);
    // Sam takes it back: nothing waits any more, until he adds it again
    a.commits("client-globex", "types/contact.yaml", &before);
    a.update();
    assert!(a.mine()["clashes"].as_array().unwrap().is_empty(), "{:#}", a.mine());
    a.sam_sets("gx-9", "Sam");
    assert!(a.update().contains(clash));
    // keep yours: what is left behind is said, by name
    let said = a.priya.ok("/api/structure/settle", a.settle("mine"))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("Kept the rows of Contact your branch put into acme-internal; what main has in client-globex is left behind, and goes from there when you publish: row gx-9 only on main"), "{}", said);
    a.priya.ok("/api/structure/publish", json!({}));
    let there = a.main("acme-internal", "types/contact.yaml");
    assert!(there.contains("gx-1") && !there.contains("gx-9"), "{}", there);
    assert_eq!(a.main("client-globex", "types/contact.yaml"), "");
    a.server.stop().unwrap();
}

/// C4, the other choice: main's rows go in where the branch's were, and acme-internal's own stay. When main's can't go in
/// (the same rule as a move's), it says so in the same words and the choice stays open.
#[test]
fn taking_mains_puts_its_rows_there_unless_they_mean_something_else() {
    if !has_git() {
        return;
    }
    let a = contacts("mains");
    a.joins("Contact");
    a.sam_sets("gx-9", "Sam");
    a.sam_sets("gx-1", "Kit of Globex");
    let up = a.update();
    assert!(up.contains("(row gx-9 only on main; row gx-1 not the same on main)"), "{}", up);
    let said = a.priya.ok("/api/structure/settle", a.settle("main"))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("Main's 2 rows of Contact are in acme-internal now, in place of those your branch put there"), "{}", said);
    let there = a.branch("acme-internal", "types/contact.yaml");
    assert!(["in-1", "gx-9", "Kit of Globex"].iter().all(|r| there.contains(r)) && there.matches("gx-1").count() == 1, "{}", there);
    // main again: a field only there now, so main's can't go in as it is
    a.sam_publishes("client-globex", json!({ "op": "add_property", "type": "Contact", "property": "shift", "datatype": "string", "description": "When they work." }));
    assert!(a.update().contains("its definition changed on main"));
    let no = a.priya.no("/api/structure/settle", a.settle("main"));
    assert_eq!(no, "client-globex's Contact and acme-internal's differ, so its rows can't go into that one as they are: `shift` has no field there you can fill. Settle these first, or keep yours. (nothing was written)");
    assert_eq!(a.mine()["clashes"].as_array().unwrap().len(), 1, "the choice stays open");
    a.priya.ok("/api/structure/settle", a.settle("mine"));
    a.priya.ok("/api/structure/publish", json!({}));
    let there = a.main("acme-internal", "types/contact.yaml");
    assert!(there.contains("gx-9") && there.contains("Kit of Globex"), "{}", there);
    a.server.stop().unwrap();
}

/// A change on main that Priya's branch had not read when she moved the entity (she had touched it before) is no less one.
#[test]
fn a_row_on_main_her_branch_never_read_isnt_lost_either() {
    if !has_git() {
        return;
    }
    let a = contacts("unread");
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-2", "set": { "name": "Priya" } }));
    a.sam_sets("gx-9", "Sam");
    a.joins("Contact");
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("press Update my branch first") || no.contains("behind"), "{}", no);
    let up = a.update();
    assert!(up.contains("gx-9 only on main"), "{}", up);
    a.server.stop().unwrap();
}

/// Undo of such a move takes its rows out of the entity over there, and no row anybody added since; after main's were
/// taken, those go too.
#[test]
fn undo_takes_back_the_rows_it_brought_and_no_others() {
    if !has_git() {
        return;
    }
    for mains in [false, true] {
        let a = contacts(if mains { "undo-mains" } else { "undo" });
        let before = a.main("client-globex", "types/contact.yaml");
        a.joins("Contact");
        a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "in-2", "set": { "name": "Priya" } }));
        if mains {
            a.sam_sets("gx-9", "Sam");
            a.update();
            a.priya.ok("/api/structure/settle", a.settle("main"));
        }
        let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
        if !mains {
            // a row it brought, changed since: said first, with nothing undone
            let set = |name: &str| a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": name } }));
            set("Kit of Initech");
            let no = a.priya.no("/api/structure/undo", json!({ "move": id }));
            assert!(no.contains("In acme-internal, row gx-1 of Contact changed after the move: set it back first, then undo the move (nothing was undone)"), "{}", no);
            assert_eq!(a.branch("client-globex", "types/contact.yaml"), "", "nothing was");
            set("Kit");
        }
        a.priya.ok("/api/structure/undo", json!({ "move": id }));
        let there = a.branch("acme-internal", "types/contact.yaml");
        assert!(there.contains("in-1") && there.contains("in-2") && !there.contains("gx-"), "{}: {}", mains, there);
        let here = a.branch("client-globex", "types/contact.yaml");
        // with what main has there since: publishing her branch takes nothing of Sam's away
        assert_eq!(here, a.main("client-globex", "types/contact.yaml"));
        assert_eq!(here == before, !mains, "{}", here);
        assert!(a.mine().is_null() || a.mine()["moves"].as_array().unwrap().is_empty(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
}

/// C4, half way: the rows are on main in acme-internal, the entity is not yet taken out of client-globex, and Sam adds a
/// row to it there. The step that takes it out waits; the publish is cancelled, the choice made, and it goes on.
#[test]
fn a_publish_that_stopped_half_way_waits_for_the_choice_too() {
    if !has_git() {
        return;
    }
    let a = contacts("half");
    a.joins("Contact");
    // what stops it: Order changed on both sides
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order, in any country." }));
    a.sam_publishes("client-globex", json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "text": "The shop's number." }));
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("Step 2 of 2") && a.main("acme-internal", "types/contact.yaml").contains("gx-1"), "the rows are there already: {}", no);
    a.sam_sets("gx-9", "Sam");
    let no = a.priya.no("/api/structure/finish", json!({}));
    assert!(no.contains("Contact changed on main in client-globex since your branch put its rows into acme-internal: press Update my branch first"), "{}", no);
    assert!(a.update().contains("(row gx-9 only on main)"));
    let no = a.priya.no("/api/structure/finish", json!({}));
    assert!(no.contains("take main's, or keep yours and leave that behind. Cancel the publish, choose, then publish again"), "{}", no);
    assert!(a.main("client-globex", "types/contact.yaml").contains("gx-9"), "it is still there");
    a.priya.ok("/api/structure/cancel", json!({}));
    a.priya.ok("/api/structure/settle", a.settle("main"));
    a.priya.ok("/api/structure/publish", json!({}));
    let there = a.main("acme-internal", "types/contact.yaml");
    assert!(["in-1", "gx-1", "gx-9"].iter().all(|r| there.matches(r).count() == 1), "{}", there);
    assert_eq!(a.main("client-globex", "types/contact.yaml"), "");
    assert!(a.main("client-globex", "types/order.yaml").contains("in any country"));
    a.server.stop().unwrap();
}

/// The re-check's fourth Blocker: one "Take main's" or "Keep yours" settled two customers' clashes of the same entity, and a
/// row of main's was lost at Publish. Each waits for its own choice, whichever way each goes.
#[test]
fn two_customers_clashes_are_settled_one_by_one() {
    if !has_git() {
        return;
    }
    for (globex, initech) in [("main", "mine"), ("mine", "main"), ("main", "main")] {
        let one = |row: &str| entity("Contact", "Somebody we talk to.", NAMED, row, "");
        let a = acme_with("two", &[("types/contact.yaml", &one("in-1, name: Dana"))], &[("types/contact.yaml", &one("gx-1, name: Kit"))], Some(&[("types/contact.yaml", &one("it-1, name: Ana"))]));
        a.joins("Contact");
        a.joins_from("client-initech", "Contact");
        a.sam_sets("gx-9", "Maya");
        a.sam_publishes("client-initech", json!({ "op": "set_row", "type": "Contact", "key": "it-9", "set": { "name": "Peter" } }));
        let up = a.update();
        assert!(up.contains("gx-9") && up.contains("it-9") && a.mine()["clashes"].as_array().unwrap().len() == 2, "{}: {:#}", up, a.mine());
        // which one isn't said: nothing is settled
        let no = a.priya.no("/api/structure/settle", a.settle("main"));
        assert!(no.contains("client-globex") && no.contains("client-initech"), "{}", no);
        assert_eq!(a.mine()["clashes"].as_array().unwrap().len(), 2);
        let settle = |from: &str, take: &str| a.priya.ok("/api/structure/settle", json!({ "kind": "entity", "name": "Contact", "from": from, "take": take }))["summary"].as_str().unwrap().to_string();
        let said = settle("client-globex", globex);
        assert!(!said.contains("it-9"), "{}", said);
        let left = a.mine()["clashes"].clone();
        assert!(left.as_array().unwrap().len() == 1 && left[0]["from"] == "client-initech", "the other one still waits: {:#}", left);
        assert!(a.priya.no("/api/structure/publish", json!({})).contains("take main's, or keep yours"));
        settle("client-initech", initech);
        a.priya.ok("/api/structure/publish", json!({}));
        let there = a.main("acme-internal", "types/contact.yaml");
        for row in ["in-1", "gx-1", "it-1"] {
            assert_eq!(there.matches(row).count(), 1, "{} {}: {}", globex, initech, there);
        }
        assert_eq!((there.contains("gx-9"), there.contains("it-9")), (globex == "main", initech == "main"), "{}", there);
        assert_eq!((a.main("client-globex", "types/contact.yaml"), a.main("client-initech", "types/contact.yaml")), (String::new(), String::new()));
        a.server.stop().unwrap();
    }
}

/// The re-check's third Blocker: a row that names Project p1 here names another p1 there, so its link landed on somebody
/// else's thing. Refused, for a joined move and for one that takes the entity as it is, unless the row it names goes too.
#[test]
fn a_row_that_names_another_thing_there_stays() {
    if !has_git() {
        return;
    }
    let project = |key: &str, name: &str| entity("Project", "One piece of work.", NAMED, &format!("{}, name: {}", key, name), "");
    let link = "relationships:\n  about_project: { to: Project, cardinality: many-to-one, via: project_id, description: What it was about. }\n";
    let fields = "  project_id: { type: string, description: Which project. }\n";
    let note = |row: &str| entity("CallNote", "What was said on a call.", fields, row, link);
    let try_it = |tag: &str, there: (&str, &str), joined: bool| -> String {
        let (theirs, ours, mine) = (project(there.0, there.1), note(&format!("n1, project_id: {}", there.0)), project("p1", "Spring promo"));
        let mut internal = vec![("types/project.yaml", theirs.as_str())];
        if joined {
            internal.push(("types/callnote.yaml", ours.as_str()));
        }
        let a = acme(tag, &internal, &[("types/project.yaml", &mine), ("types/callnote.yaml", &note("n2, project_id: p1"))]);
        let said = a.refused("CallNote");
        assert_eq!(a.branch("acme-internal", "types/callnote.yaml"), "", "nothing was written");
        a.server.stop().unwrap();
        said
    };
    for joined in [true, false] {
        let said = try_it("other", ("p1", "Office move"), joined);
        assert!(said.contains("its rows name Project p1, which is another one there"), "{}: {}", joined, said);
        let said = try_it("none", ("p7", "Office move"), joined);
        assert!(said.contains("its rows name Project p1, which isn't there"), "{}: {}", joined, said);
    }
    // the same one there: it goes
    let a = acme("same", &[("types/project.yaml", &project("p1", "Spring promo")), ("types/callnote.yaml", &note("n1, project_id: p1"))], &[("types/project.yaml", &project("p1", "Spring promo")), ("types/callnote.yaml", &note("n2, project_id: p1"))]);
    a.joins("CallNote");
    assert!(a.branch("acme-internal", "types/callnote.yaml").contains("n2"));
    a.server.stop().unwrap();
}

/// Re-check D4: 100 dollars a month read as 100 thousand euros a year. A number that is described another way, or only on one
/// side, is a thing to settle; a text says itself what it says, and its words may differ.
#[test]
fn a_number_described_another_way_stays() {
    if !has_git() {
        return;
    }
    let deal = |about: &str, says: &str| entity("Deal", "One deal.", &format!("  fee: {{ type: number, description: {} }}\n  stage_note: {{ type: string, description: {} }}\n", about, says), "", "");
    let with = |text: String, row: &str| text.replace("{ deal_id:  }", &format!("{{ deal_id: {}, fee: 100, stage_note: Won }}", row));
    for (tag, there, said) in [("fee", "Yearly fee in thousands of euros.", "`fee` is described as “Monthly fee in US dollars.” here and “Yearly fee in thousands of euros.” there"), ("bare", "\"\"", "`fee` is described as “Monthly fee in US dollars.” here and nothing there")] {
        let a = acme(tag, &[("types/deal.yaml", &with(deal(there, "What we think"), "d1"))], &[("types/deal.yaml", &with(deal("Monthly fee in US dollars.", "What they think"), "d2"))]);
        let no = a.refused("Deal");
        assert!(no.contains(said) && !no.contains("stage_note"), "{}", no);
        a.server.stop().unwrap();
    }
}

/// Re-check E2: which rows a private or a personal key there has is no answer to a guess: an AI hears the same whether the
/// guess is right or wrong, and no count.
#[test]
fn a_hidden_key_there_answers_no_guess() {
    if !has_git() {
        return;
    }
    let note = |mark: &str, rows: &[&str]| format!("entity: CallNote\ndescription: One call.\nproperties:\n  note_id: {{ type: string, key: true{}, description: Its number. }}\ninstances:\n{}", mark, rows.iter().map(|r| format!("  - {{ note_id: {} }}\n", r)).collect::<String>());
    let ask = |tag: &str, mark: &str, rows: &[&str]| {
        let a = acme(tag, &[("types/callnote.yaml", &note(mark, &["SECRETKEY-1", "SECRETKEY-2"]))], &[("types/callnote.yaml", &note(if mark.contains("private") { "" } else { mark }, rows))]);
        let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "op": "move", "space": "client-globex", "to": "acme-internal", "names": [{ "kind": "entity", "name": "CallNote" }], "reason": "Ours to keep" }));
        a.server.stop().unwrap();
        (ai, bad)
    };
    let private = ", private: true";
    let (right, wrong) = (ask("right", private, &["GUESS-1", "SECRETKEY-1"]), ask("wrong", private, &["GUESS-1", "GUESS-2"]));
    assert!(right.1 && right == wrong, "{:?}\n{:?}", right, wrong);
    assert!(!right.0.contains("SECRETKEY") && !right.0.contains("same key"), "{}", right.0);
    let personal = ", sensitivity: personal";
    let (one, two) = (ask("one", personal, &["GUESS-1", "SECRETKEY-1"]), ask("both", personal, &["SECRETKEY-1", "SECRETKEY-2"]));
    assert!(one.1 && one == two && one.0.contains("a row here has the same key as one there") && !one.0.contains("SECRETKEY"), "{:?}\n{:?}", one, two);
}

/// Re-check E3: the file was renamed on main, and Update said the entity was taken out; "keep yours" left its rows in both
/// spaces. It is found by its name.
#[test]
fn a_file_renamed_on_main_is_the_same_entity() {
    if !has_git() {
        return;
    }
    for change in [false, true] {
        let a = contacts("renamed");
        a.joins("Contact");
        let d = a.dir.join("client-globex");
        git(&d, &["mv", "types/contact.yaml", "types/contacts.yaml"]);
        git(&d, &["commit", "-q", "-m", "A better name"]);
        if change {
            a.sam_sets("gx-9", "Sam");
        }
        let up = a.update();
        assert!(!up.contains("taken out") && up.contains("gx-9") == change, "{}", up);
        if change {
            a.priya.ok("/api/structure/settle", json!({ "kind": "entity", "name": "Contact", "from": "client-globex", "take": "mine" }));
        } else {
            assert!(a.mine()["clashes"].as_array().unwrap().is_empty(), "nothing but its file's name changed: {:#}", a.mine());
        }
        a.priya.ok("/api/structure/publish", json!({}));
        assert!(a.main("acme-internal", "types/contact.yaml").contains("gx-1"));
        assert_eq!((a.main("client-globex", "types/contact.yaml"), a.main("client-globex", "types/contacts.yaml")), (String::new(), String::new()), "its rows are in one space only");
        a.server.stop().unwrap();
    }
}

/// Re-check S1: a joined row edited on the branch, a row more on main, Take main's, then Undo: it stopped half way with the
/// rows in neither space. Everything goes back, in both, and no row of Sam's goes with it; also when main has taken the
/// edited row out since (`gone`), which left it behind at the new home.
#[test]
fn undo_after_taking_mains_puts_everything_back() {
    if !has_git() {
        return;
    }
    let row = |n: &str| format!("  - {{ contact_id: gx-{}, name: Kit {} }}\n", n, n);
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    for gone in [false, true] {
        let a = acme("back", &[("types/contact.yaml", &one("in-1, name: Dana"))], &[("types/contact.yaml", &(one("gx-1, name: Kit") + &row("2")))]);
        a.joins("Contact");
        a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-2", "set": { "name": "Kit of Globex" } }));
        let mains = || {
            a.update();
            a.priya.ok("/api/structure/settle", json!({ "kind": "entity", "name": "Contact", "from": "client-globex", "take": "main" }));
        };
        a.sam_sets("gx-3", "Sam");
        mains();
        if gone {
            a.commits("client-globex", "types/contact.yaml", (one("gx-1, name: Kit") + &row("3")).trim_end());
            mains();
        }
        let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
        a.priya.ok("/api/structure/undo", json!({ "move": id }));
        let (there, here) = (a.branch("acme-internal", "types/contact.yaml"), a.branch("client-globex", "types/contact.yaml"));
        assert!(there.contains("in-1") && !there.contains("gx-"), "{}: {}", gone, there);
        assert_eq!(here, a.main("client-globex", "types/contact.yaml"), "{}", gone);
        assert!(here.contains("gx-1") && here.contains("gx-3") && here.contains("gx-2") != gone, "{}", here);
        assert!(a.mine().is_null() || a.mine()["moves"].as_array().unwrap().is_empty(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
}

/// Re-check N2: "Undo every change of structure" with one that can't be undone changes nothing, and says why.
#[test]
fn undoing_every_change_is_all_or_nothing() {
    if !has_git() {
        return;
    }
    let one = |row: &str| entity("Contact", "Somebody we talk to.", NAMED, row, "");
    let a = acme_with("all", &[("types/contact.yaml", &one("in-1, name: Dana"))], &[("types/contact.yaml", &one("gx-1, name: Kit")), MEETING], Some(&[("types/contact.yaml", &one("it-1, name: Ana"))]));
    a.joins("Contact");
    a.joins("Meeting");
    a.joins_from("client-initech", "Contact");
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit of Globex" } }));
    let tips = || ["acme-internal", "client-globex", "client-initech"].map(|s| git(&a.dir.join(s), &["rev-parse", "drafts/priya"]));
    let (before, moves) = (tips(), a.mine()["moves"].clone());
    let no = a.priya.no("/api/structure/discard", json!({}));
    assert!(no.contains("row gx-1 of Contact changed after the move") && no.contains("(nothing was undone)"), "{}", no);
    assert_eq!((tips(), a.mine()["moves"].clone()), (before, moves), "nothing was");
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit" } }));
    a.priya.ok("/api/structure/discard", json!({}));
    for (space, file) in [("acme-internal", "types/contact.yaml"), ("client-globex", "types/contact.yaml"), ("client-globex", "types/meeting.yaml"), ("client-initech", "types/contact.yaml")] {
        assert_eq!(a.branch(space, file), a.main(space, file), "{} {}", space, file);
    }
    assert_eq!(a.branch("acme-internal", "types/meeting.yaml"), "");
    a.server.stop().unwrap();
}

/// Re-check N4: after the move, main gets a row of the same key at the new home. Update says so and holds, as the move
/// itself would have refused.
#[test]
fn a_row_of_the_same_key_on_main_there_holds_too() {
    if !has_git() {
        return;
    }
    let a = contacts("both");
    a.joins("Contact");
    a.sam_publishes("acme-internal", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Somebody else" } }));
    let up = a.update();
    assert!(up.contains("acme-internal has row gx-1 of Contact on main too, added after your branch put client-globex's there: undo the move, settle which is which, and move it again"), "{}", up);
    assert!(a.priya.send("POST", "/api/structure/publish", Some(&json!({}))).0 >= 400);
    let there = a.main("acme-internal", "types/contact.yaml");
    assert!(there.contains("Somebody else") && !there.contains("Kit"), "{}", there);
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    a.priya.ok("/api/structure/undo", json!({ "move": id }));
    assert!(a.branch("client-globex", "types/contact.yaml").contains("Kit"));
    a.server.stop().unwrap();
}

/// The same for an entity that was not there when the move took it whole: main has one of its name now. The two were made
/// one at Publish, with two rows of one key. Update says so and holds, also when an AI's save lined the branch up with
/// main in between; Undo leaves main's as main has it.
#[test]
fn an_entity_of_the_same_name_on_main_there_is_never_mixed_in() {
    if !has_git() {
        return;
    }
    let of = |about: &str, row: &str| entity("Contact", about, NAMED, row, "");
    for (about, row, joined, ai) in [
        ("A supplier's person.", "su-1, name: Kit", false, false),
        ("Somebody at Globex.", "gx-1, name: Somebody else", false, false),
        ("Somebody at Globex.", "gx-1, name: Somebody else", false, true),
        ("Somebody at Globex.", "gx-1, name: Somebody else", true, true),
    ] {
        let had = of("Somebody at Globex.", "in-1, name: Dana");
        let internal = if joined { vec![MEETING, ("types/contact.yaml", had.as_str())] } else { vec![MEETING] };
        let a = acme("name", &internal, &[("types/contact.yaml", &of("Somebody at Globex.", "gx-1, name: Kit"))]);
        a.joins("Contact");
        let d = a.dir.join("acme-internal");
        let mains = if joined { had.clone() + "  - { contact_id: gx-1, name: Somebody else }\n" } else { of(about, row) };
        fs::write(d.join("types/contact.yaml"), &mains).unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-q", "-m", "By hand"]);
        if ai {
            let (said, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "acme-internal", "op": "set_type_description", "type": "Meeting", "text": "One meeting, in any room.", "reason": "Clearer" }));
            assert!(!bad, "{}", said);
        }
        let hold = if joined { "acme-internal has row gx-1 of Contact on main too, added after your branch put client-globex's there: undo the move" } else { "acme-internal has an entity Contact on main too, added after your branch put client-globex's there: undo the move, settle which is which, and move it again" };
        assert!(a.update().contains(hold) || ai, "{} {}", about, joined);
        assert!(a.priya.no("/api/structure/publish", json!({})).contains(hold), "{} {}", about, joined);
        assert_eq!(a.main("acme-internal", "types/contact.yaml"), mains.trim());
        let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
        a.priya.ok("/api/structure/undo", json!({ "move": id }));
        assert!(a.branch("client-globex", "types/contact.yaml").contains("gx-1"));
        let there = a.branch("acme-internal", "types/contact.yaml");
        assert!(!there.contains("Kit") || about.starts_with('A'), "{}", there);
        if ai {
            assert_eq!(there, mains.trim(), "main's, as main has it");
        }
        a.server.stop().unwrap();
    }
}

/// Re-check notes 1 and 4: what a cancelled publish and an undone move leave published is said, with where it is.
#[test]
fn what_stays_published_is_named() {
    if !has_git() {
        return;
    }
    let a = contacts("stays");
    a.joins("Contact");
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order, in any country." }));
    a.sam_publishes("client-globex", json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "text": "The shop's number." }));
    a.priya.no("/api/structure/publish", json!({}));
    let said = a.priya.ok("/api/structure/cancel", json!({}))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("after 1 of 2 steps, and what is published stays: what moved into acme-internal is there"), "{}", said);
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    let said = a.priya.ok("/api/structure/undo", json!({ "move": id }))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("Published already, so it stays there until somebody takes it out: 1 row of Contact in acme-internal"), "{}", said);
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: something moved twice before Publish (client-globex, then acme-internal, then client-initech)
/// stayed on main in the middle space too, and nothing said so; with rows that joined there, the publish stopped half way.
/// It is in its last home alone, what came with it and stayed is in the middle one, and main there never had the rest.
#[test]
fn a_thing_moved_twice_is_in_its_last_home_alone() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let note = entity("CallNote", "What was said on a call.", "  said: { type: string, description: What was said. }\n", "n-1, said: Hi", "");
    for joined in [false, true] {
        let there = one("in-1, name: Dana");
        let mut internal = vec![MEETING];
        if joined {
            internal.push(("types/contact.yaml", &there));
        }
        let a = acme_with("twice", &internal, &[("types/contact.yaml", &one("gx-1, name: Kit")), ("types/note.yaml", &note)], Some(&[]));
        let both = json!({ "names": [{ "kind": "entity", "name": "Contact" }, { "kind": "entity", "name": "CallNote" }], "to": "acme-internal" });
        a.priya.ok("/s/client-globex/api/structure/move", both);
        a.priya.ok("/s/acme-internal/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "client-initech" }));
        a.priya.ok("/api/structure/publish", json!({}));
        let find = |space: &str, what: &str| git(&a.dir.join(space), &["grep", "-l", what, "main"]);
        assert_eq!(find("client-globex", "entity: Contact") + &find("acme-internal", "entity: Contact"), "", "{}", joined);
        assert!(find("client-initech", "gx-1").contains("contact.yaml") && find("client-initech", "in-1").is_empty() != joined, "{}", joined);
        assert!(find("acme-internal", "entity: CallNote").contains("note.yaml") && find("client-globex", "entity: CallNote").is_empty(), "{}", joined);
        // no version of main there held it either
        assert_eq!(git(&a.dir.join("acme-internal"), &["log", "--first-parent", "--format=%h", "-Sgx-1", "main"]), "", "{}", joined);
        assert!(a.mine().is_null(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
    // there and back again: it is where it was, once
    let a = acme("back-again", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))]);
    a.priya.ok("/s/client-globex/api/structure/move", moves("entity", "Contact"));
    a.priya.ok("/s/acme-internal/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "client-globex" }));
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(a.main("client-globex", "types/contact.yaml").contains("gx-1"));
    assert_eq!(git(&a.dir.join("acme-internal"), &["grep", "-l", "entity: Contact", "main"]), "");
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: a publish stopped half way by a change on main, Update my branch asked which to keep, and the
/// next press of Publish went on without an answer: main's new row was in neither space.
#[test]
fn a_choice_asked_half_way_is_waited_for() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let a = acme("half-choice", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))]);
    a.joins("Contact");
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit of Globex" } }));
    a.sam_sets("gx-9", "Sam");
    let publish = || a.priya.send("POST", "/api/structure/publish", Some(&json!({})));
    assert_eq!(publish().0, 409);
    a.update();
    let (status, said) = publish();
    assert!(status == 409 && said.to_string().contains("Cancel the publish, choose"), "{}", said);
    assert!(a.main("client-globex", "types/contact.yaml").contains("gx-9"));
    a.priya.ok("/api/structure/cancel", json!({}));
    a.priya.ok("/api/structure/settle", json!({ "kind": "entity", "name": "Contact", "from": "client-globex", "take": "main" }));
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(a.main("acme-internal", "types/contact.yaml").contains("gx-9") && a.main("client-globex", "types/contact.yaml").is_empty());
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: a publish stopped half way, Update my branch took main's change on to the new home, and Finish
/// left it there on a branch: Sam's change was on main in neither space.
#[test]
fn a_change_followed_half_way_is_published_with_the_rest() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let a = acme("half-followed", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))]);
    a.joins("Contact");
    a.sam_sets("gx-1", "Kit Moss");
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("Step 2 of 2") && a.main("acme-internal", "types/contact.yaml").contains("gx-1"), "{}", no);
    assert!(a.update().contains("followed it to acme-internal"));
    a.priya.ok("/api/structure/finish", json!({}));
    assert!(a.main("acme-internal", "types/contact.yaml").contains("Kit Moss") && a.main("client-globex", "types/contact.yaml").is_empty());
    assert_eq!(git(&a.dir.join("acme-internal"), &["branch", "--list", "drafts/*"]), "");
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: undoing the first of two moves of one thing left a copy in the space between.
#[test]
fn of_two_moves_the_last_is_undone_first() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let a = acme_with("undo-chain", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))], Some(&[]));
    a.joins("Contact");
    a.priya.ok("/s/acme-internal/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "client-initech" }));
    let ids: Vec<String> = a.mine()["moves"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect();
    let no = a.priya.no("/api/structure/undo", json!({ "move": ids[0] }));
    assert!(no.contains("Contact moved on from acme-internal to client-initech: undo that move first (nothing was undone)"), "{}", no);
    a.priya.ok("/api/structure/undo", json!({ "move": ids[1] }));
    assert!(a.branch("acme-internal", "types/contact.yaml").contains("gx-1"));
    a.priya.ok("/api/structure/undo", json!({ "move": ids[0] }));
    assert_eq!(a.branch("acme-internal", "types/contact.yaml") + &a.branch("client-initech", "types/contact.yaml"), "");
    assert_eq!(a.branch("client-globex", "types/contact.yaml"), a.main("client-globex", "types/contact.yaml"));
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: moved out of a customer's space since the customer reads it, a contact stayed there for whoever
/// asked, in the retired stub a link still needs. The stub keeps no row, and Undo brings them back.
#[test]
fn what_stays_behind_for_a_link_keeps_no_row() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let deal = entity("Deal", "One contract.", "  contact_id: { type: string, description: Who signs. }\n", "d-1", "relationships:\n  signed_by: { to: Contact, cardinality: many-to-one, via: contact_id, description: Who signs. }\n");
    let a = acme("stub-rows", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit")), ("types/deal.yaml", &deal)]);
    let was = a.main("client-globex", "types/contact.yaml");
    let said = a.joins("Contact");
    assert!(said.contains("Contact stays in client-globex as a retired stub without its rows, since something still names it"), "{}", said);
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    a.priya.ok("/api/structure/undo", json!({ "move": id }));
    assert_eq!(a.branch("client-globex", "types/contact.yaml"), was);
    a.joins("Contact");
    a.sam_sets("gx-9", "Sam");
    a.update();
    a.priya.ok("/api/structure/publish", json!({}));
    let (stub, there) = (a.main("client-globex", "types/contact.yaml"), a.main("acme-internal", "types/contact.yaml"));
    assert!(stub.contains("retired:") && stub.contains("name:") && !stub.contains("gx-"), "{}", stub);
    assert!(there.contains("gx-1") && there.contains("gx-9"), "{}", there);
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: a row changed after the move and set back again was refused by Undo for ever, since its text was
/// written another way by then.
#[test]
fn a_row_set_back_lets_the_move_be_undone() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let a = acme("set-back", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))]);
    a.joins("Contact");
    let set = |name: &str| a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": name } }));
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    set("Kit of Initech");
    assert!(a.priya.no("/api/structure/undo", json!({ "move": id })).contains("(nothing was undone)"));
    set("Kit");
    a.priya.ok("/api/structure/undo", json!({ "move": id }));
    assert_eq!(a.branch("acme-internal", "types/contact.yaml"), "");
    assert_eq!(a.branch("client-globex", "types/contact.yaml"), a.main("client-globex", "types/contact.yaml"));
    a.server.stop().unwrap();
}
