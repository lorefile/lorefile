//! A move of a definition to another space (0.4.38): never into an entity that is there already; what its rows name there
//! is said; main's changes since go along or wait for a choice, one by one; and it is taken back whole or not at all.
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

const LOGIN: &str = "moves-login-0123456789abcdefghijklmno";
const AGENT: &str = "moves-agent-0123456789abcdefghijklmno";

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
const TEAM: (&str, &str) = ("types/team.yaml", "entity: Team\ndescription: One team of ours.\nproperties:\n  team_id: { type: string, key: true, description: Its number. }\n");
const MEETING: (&str, &str) = ("types/meeting.yaml", "entity: Meeting\ndescription: One meeting.\nproperties:\n  meeting_id: { type: string, key: true, description: Its number. }\n");

struct Acme {
    dir: PathBuf,
    server: Server,
    priya: Browser,
    sam: Browser,
    links: [String; 2],
    _f: Folder,
}

fn acme(tag: &str, internal: &[(&str, &str)], globex: &[(&str, &str)]) -> Acme {
    acme_with(tag, internal, globex, None)
}

/// With another customer beside the first, `client-initech`, and another space of acme's own, `acme-sales`.
fn acme_with(tag: &str, internal: &[(&str, &str)], globex: &[(&str, &str)], initech: Option<&[(&str, &str)]>) -> Acme {
    acme_on(tag, "", internal, globex, initech)
}

/// With acme-internal and client-globex on `acme-base`, where Project is, when `uses` says so.
fn acme_on(tag: &str, uses: &str, internal: &[(&str, &str)], globex: &[(&str, &str)], initech: Option<&[(&str, &str)]>) -> Acme {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-moves-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(&top).unwrap();
    space(&top, "acme-internal", &format!("description: Our own contacts and notes.\n{}", uses), internal);
    if !uses.is_empty() {
        space(&top, "acme-base", "description: What every customer's space shares.\n", &[("types/project.yaml", &entity("Project", "One piece of work.", NAMED, "p1, name: Office move", ""))]);
    }
    // a space keeps an entity of its own, whatever moves out
    space(&top, "client-globex", &format!("description: Globex's shop.\n{}", uses), &[globex, &[ORDER]].concat());
    if let Some(files) = initech {
        space(&top, "client-initech", "description: Initech's shop.\n", &[files, &[ORDER]].concat());
        space(&top, "acme-sales", "description: Who we sell to.\n", &[MEETING]);
    }
    let team = Team::open(&top).unwrap();
    let priya = team.add_with("Priya", &Access::every(Role::Editor)).unwrap();
    let sam = team.add_with("Sam", &Access::every(Role::Editor)).unwrap();
    let server = Server::start(&top, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    Acme { priya: Browser::open(addr, &priya), sam: Browser::open(addr, &sam), links: [priya, sam], dir: top.clone(), server, _f: Folder(top) }
}

/// One Contact in client-globex, gx-1, and none in acme-internal.
fn contacts(tag: &str) -> Acme {
    acme(tag, &[MEETING], &[("types/contact.yaml", &entity("Contact", "Somebody we talk to.", NAMED, "gx-1, name: Kit", ""))])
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
    /// Priya moves client-globex's entity to acme-internal on her branch: the answer.
    fn moved(&self, name: &str) -> String {
        self.priya.ok("/s/client-globex/api/structure/move", moves("entity", name))["summary"].as_str().unwrap().to_string()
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
    fn mine(&self) -> Json {
        self.priya.get("/api/structure")["mine"].clone()
    }
    /// Priya moves this one from a space to another on her branch.
    fn goes(&self, name: &str, from: &str, to: &str) {
        self.priya.ok(&format!("/s/{}/api/structure/move", from), json!({ "names": [{ "kind": "entity", "name": name }], "to": to }));
    }
    fn publishes(&self) -> String {
        self.priya.ok("/api/structure/publish", json!({}))["summary"].as_str().unwrap().to_string()
    }
    /// Which files of a space's main hold this.
    fn holds(&self, space: &str, what: &str) -> String {
        git(&self.dir.join(space), &["grep", "-l", what, "main"])
    }
    /// The texts of a file on a space's main, one after the other, from the first: what whoever read it at each moment got.
    fn each(&self, space: &str, file: &str) -> Vec<String> {
        let d = self.dir.join(space);
        let mut all: Vec<String> = git(&d, &["rev-list", "--reverse", "--first-parent", "main"]).lines().map(|c| git(&d, &["show", &format!("{}:{}", c, file)])).collect();
        all.dedup();
        all
    }
    /// Which of `also` a space's main held in its first commit that had this.
    fn once(&self, space: &str, had: &str, also: &[&str]) -> Vec<bool> {
        let d = self.dir.join(space);
        let first = git(&d, &["rev-list", "--reverse", "--first-parent", "main"]).lines().find(|c| !git(&d, &["grep", "-l", had, c]).is_empty()).unwrap_or_else(|| panic!("{} never had {}", space, had)).to_string();
        also.iter().map(|x| !git(&d, &["grep", "-l", x, &first]).is_empty()).collect()
    }
    fn update(&self) -> String {
        self.priya.ok("/api/structure/update", json!({}))["summary"].as_str().unwrap().to_string()
    }
    fn settle(&self, take: &str) -> Json {
        json!({ "name": "Contact", "take": take })
    }
}

/// A choice of 2026-12-29: a move never puts rows into an entity that is there already, and nothing compares the two.
/// Refused in one sentence however it is asked for, with where the rows go instead, and with no row, key or value in it.
#[test]
fn an_entity_that_is_there_already_is_never_moved_into() {
    if !has_git() {
        return;
    }
    let one = |row: &str| entity("Contact", "Somebody we talk to.", NAMED, row, "");
    for there in ["in-1, name: Zebra", "gx-1, name: Quokka"] {
        let a = acme("there", &[("types/contact.yaml", &one(there))], &[("types/contact.yaml", &one("gx-1, name: Quokka"))]);
        assert_eq!(a.refused("Contact"), "acme-internal has an entity Contact already: rename one first, or merge the spaces and choose; or add its rows there as a normal save, each under a key nobody uses there (nothing was written)");
        assert!(a.branch("acme-internal", "types/contact.yaml").is_empty() && a.mine().is_null(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
}

/// A note about the project `website`, moved where a project of that key may be another customer's: it goes, since nothing
/// here reads the rows, and what to look at is said before, after and at Publish. In names alone, and never of what the
/// caller may not see: a private Project there, or a private field that names it.
#[test]
fn what_the_rows_name_there_is_said_and_never_refused() {
    if !has_git() {
        return;
    }
    let caution = "CallNote names Project, and acme-internal has a Project of its own: these rows will name the ones there";
    let link = "relationships:\n  about_project: { to: Project, cardinality: many-to-one, via: project_id, description: What it was about. }\n";
    let project = |mark: &str, name: &str| entity("Project", "One piece of work.", NAMED, &format!("website, name: {}", name), "").replace("description: One piece", &format!("{}description: One piece", mark));
    let note = |mark: &str| entity("CallNote", "What was said on a call.", &format!("  project_id: {{ type: string{}, description: Which project. }}\n", mark), "n-1, project_id: website", link);
    // the link may be Project's, which stays behind with it
    let theirs = (project("", "Quokka site") + &link.replace("about_project: { to: Project, cardinality: many-to-one, via: project_id", "notes: { to: CallNote, cardinality: one-to-many, via: proj"), entity("CallNote", "What was said on a call.", "  proj: { type: string, description: Which project. }\n", "n-1, proj: website", ""));
    for (tag, there, field, told) in [("open", "", "", true), ("theirs", "", "", true), ("private-there", "private: true\n", "", false), ("private-field", "", ", private: true", false)] {
        let (project_here, note) = if tag == "theirs" { theirs.clone() } else { (project("", "Quokka site"), note(field)) };
        let a = acme(tag, &[("types/project.yaml", &project(there, "Zebra site"))], &[("types/project.yaml", &project_here), ("types/callnote.yaml", &note)]);
        let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "op": "move", "space": "client-globex", "to": "acme-internal", "names": [{ "kind": "entity", "name": "CallNote" }], "reason": "Ours to keep" }));
        // the step that offers it says no more than the move does: its AI is asked about Project where it may see it
        for (space, purpose) in [("client-globex", "One customer's data and numbers"), ("acme-internal", "Our own business, for our team only")] {
            a.priya.ok(&format!("/s/{}/api/next-steps/answers", space), json!({ "answers": { "purpose": purpose } }));
        }
        let step = call(a.server.addr(), &a.priya.chatgpt(), "needs_you", json!({ "space": "client-globex" })).0;
        assert!(step.contains("belongs_elsewhere:CallNote") && step.contains(caution) == told, "{}: {}", tag, step);
        assert!(!bad && ai.contains(caution) == told && ["website", "Zebra", "Quokka"].iter().all(|x| !ai.contains(x)), "{}: {}", tag, ai);
        // Priya sees private definitions on the page, so there it is said each time
        let look = a.priya.ok("/s/client-globex/api/structure/preview", moves("entity", "CallNote"));
        assert_eq!(look["cautions"], json!([caution]), "{}: {:#}", tag, look);
        let said = a.moved("CallNote");
        assert!(said.contains(&format!("{}.", caution)) && !said.contains("website"), "{}", said);
        assert_eq!(a.mine()["cautions"], json!([caution]), "{:#}", a.mine());
        let done = a.priya.ok("/api/structure/publish", json!({}))["summary"].as_str().unwrap().to_string();
        assert!(done.contains(caution), "{}", done);
        assert!(a.main("acme-internal", "types/callnote.yaml").contains("website"));
        a.server.stop().unwrap();
    }
    // Project goes with it: the same ones, and nothing to say
    let a = acme("together", &[MEETING], &[("types/project.yaml", &project("", "Quokka site")), ("types/callnote.yaml", &note(""))]);
    let both = a.priya.ok("/s/client-globex/api/structure/preview", json!({ "names": [{ "kind": "entity", "name": "CallNote" }, { "kind": "entity", "name": "Project" }], "to": "acme-internal" }));
    assert_eq!((&both["ok"], &both["cautions"]), (&json!(true), &json!([])), "{:#}", both);
    a.server.stop().unwrap();
}

/// The same Project read from one shared base is the same one: nothing to say, until acme-internal adds rows of its own.
#[test]
fn a_shared_base_names_the_same_thing() {
    if !has_git() {
        return;
    }
    for (adds, said) in [(false, 0), (true, 1)] {
        let base = "uses:\n  - { space: acme-base }\n";
        let own = "entity: Project\nextend: true\ninstances:\n  - { project_id: website, name: Zebra site }\n";
        let note = entity("CallNote", "What was said on a call.", "  project_id: { type: string, description: Which project. }\n", "n-1, project_id: website", "");
        let a = acme_on(if adds { "adds" } else { "shares" }, base, &if adds { vec![MEETING, ("types/project.yaml", own)] } else { vec![MEETING] }, &[("types/callnote.yaml", &note)], None);
        let look = a.priya.ok("/s/client-globex/api/structure/preview", moves("entity", "CallNote"));
        assert_eq!((&look["ok"], look["cautions"].as_array().unwrap().len()), (&json!(true), said), "{:#}", look);
        a.server.stop().unwrap();
    }
}

/// Engineering N1, the same in 0.4.37: an entity split into a new space came back never, since the new space would hold
/// none ("no types found"). With nothing else saved there, it is the empty space it was; with something, it says so.
#[test]
fn a_split_is_undone_while_nothing_else_was_saved_there() {
    if !has_git() {
        return;
    }
    for all in [false, true] {
        let a = contacts("split");
        a.priya.ok("/s/client-globex/api/structure/split", json!({ "name": "globex-people", "names": [{ "kind": "entity", "name": "Contact" }] }));
        assert_eq!(a.branch("client-globex", "types/contact.yaml"), "");
        let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
        if all {
            a.priya.ok("/api/structure/discard", json!({}));
        } else {
            a.priya.ok("/api/structure/undo", json!({ "move": id }));
        }
        assert_eq!(a.branch("client-globex", "types/contact.yaml"), a.main("client-globex", "types/contact.yaml"));
        a.server.stop().unwrap();
    }
}

/// The re-check's fourth Blocker: one "Take main's" or "Keep yours" settled two customers' clashes of the same entity (each
/// moved to a home of its own), and a row of main's was lost at Publish. Each waits for its own choice.
#[test]
fn two_customers_clashes_are_settled_one_by_one() {
    if !has_git() {
        return;
    }
    for (globex, initech) in [("main", "mine"), ("mine", "main"), ("main", "main")] {
        let one = |row: &str| entity("Contact", "Somebody we talk to.", NAMED, row, "");
        let a = acme_with("two", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit"))], Some(&[("types/contact.yaml", &one("it-1, name: Ana"))]));
        a.moved("Contact");
        a.priya.ok("/s/client-initech/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "acme-sales" }));
        for (space, key) in [("acme-internal", "gx-1"), ("acme-sales", "it-1")] {
            a.priya.ok(&format!("/s/{}/api/patch", space), json!({ "op": "set_row", "type": "Contact", "key": key, "set": { "name": "Priya's words" } }));
        }
        a.sam_sets("gx-9", "Maya");
        a.sam_publishes("client-initech", json!({ "op": "set_row", "type": "Contact", "key": "it-9", "set": { "name": "Peter" } }));
        let up = a.update();
        assert!(up.contains("Contact was changed on main in client-globex and on your branch in acme-internal: keep yours, or take main's.") && a.mine()["clashes"].as_array().unwrap().len() == 2, "{}: {:#}", up, a.mine());
        // which one isn't said: nothing is settled
        let no = a.priya.no("/api/structure/settle", a.settle("main"));
        assert!(no.contains("client-globex") && no.contains("client-initech"), "{}", no);
        assert_eq!(a.mine()["clashes"].as_array().unwrap().len(), 2);
        let settle = |from: &str, take: &str| a.priya.ok("/api/structure/settle", json!({ "kind": "entity", "name": "Contact", "from": from, "take": take }))["summary"].as_str().unwrap().to_string();
        settle("client-globex", globex);
        let left = a.mine()["clashes"].clone();
        assert!(left.as_array().unwrap().len() == 1 && left[0]["from"] == "client-initech", "the other one still waits: {:#}", left);
        assert!(a.priya.no("/api/structure/publish", json!({})).contains("keep yours, or take main's"));
        settle("client-initech", initech);
        a.priya.ok("/api/structure/publish", json!({}));
        for (home, own, new, take) in [("acme-internal", "gx-1", "gx-9", globex), ("acme-sales", "it-1", "it-9", initech)] {
            let there = a.main(home, "types/contact.yaml");
            assert_eq!((there.matches(own).count(), there.contains(new), there.contains("Priya's words")), (1, take == "main", take == "mine"), "{}: {}", home, there);
        }
        assert_eq!((a.main("client-globex", "types/contact.yaml"), a.main("client-initech", "types/contact.yaml")), (String::new(), String::new()));
        a.server.stop().unwrap();
    }
}

/// Re-check E3: the file was renamed on main, and Update said the entity was taken out. It is found by its name, and what
/// changed in it follows.
#[test]
fn a_file_renamed_on_main_is_the_same_entity() {
    if !has_git() {
        return;
    }
    for change in [false, true] {
        let a = contacts("renamed");
        a.moved("Contact");
        let d = a.dir.join("client-globex");
        git(&d, &["mv", "types/contact.yaml", "types/contacts.yaml"]);
        git(&d, &["commit", "-q", "-m", "A better name"]);
        if change {
            a.sam_sets("gx-9", "Sam");
        }
        let up = a.update();
        assert!(!up.contains("taken out") && up.contains("The change on main to Contact in client-globex followed it to acme-internal") == change, "{}", up);
        assert!(a.mine()["clashes"].as_array().unwrap().is_empty(), "{:#}", a.mine());
        a.priya.ok("/api/structure/publish", json!({}));
        let there = a.main("acme-internal", "types/contact.yaml");
        assert!(there.contains("gx-1") && there.contains("gx-9") == change, "{}", there);
        assert_eq!((a.main("client-globex", "types/contact.yaml"), a.main("client-globex", "types/contacts.yaml")), (String::new(), String::new()), "its rows are in one space only");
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
    let a = acme_with("all", &[TEAM], &[("types/contact.yaml", &one("gx-1, name: Kit")), MEETING], Some(&[("types/contact.yaml", &one("it-1, name: Ana"))]));
    a.moved("Contact");
    a.moved("Meeting");
    a.priya.ok("/s/client-initech/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "acme-sales" }));
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit of Globex" } }));
    let tips = || ["acme-internal", "acme-sales", "client-globex", "client-initech"].map(|s| git(&a.dir.join(s), &["rev-parse", "drafts/priya"]));
    let (before, moves) = (tips(), a.mine()["moves"].clone());
    let no = a.priya.no("/api/structure/discard", json!({}));
    assert!(no.contains("Contact changed in acme-internal after the move") && no.contains("(nothing was undone)"), "{}", no);
    assert_eq!((tips(), a.mine()["moves"].clone()), (before, moves), "nothing was");
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit" } }));
    a.priya.ok("/api/structure/discard", json!({}));
    for (space, file) in [("client-globex", "types/contact.yaml"), ("client-globex", "types/meeting.yaml"), ("client-initech", "types/contact.yaml")] {
        assert_eq!(a.branch(space, file), a.main(space, file), "{} {}", space, file);
    }
    assert_eq!(a.branch("acme-internal", "types/meeting.yaml") + &a.branch("acme-internal", "types/contact.yaml") + &a.branch("acme-sales", "types/contact.yaml"), "");
    a.server.stop().unwrap();
}

/// An entity that was not there when the move took it: main has one of its name now. The two were made one at Publish, with
/// two rows of one key. Update says so and holds, also when an AI's save lined the branch up with
/// main in between; Undo leaves main's as main has it.
#[test]
fn an_entity_of_the_same_name_on_main_there_is_never_mixed_in() {
    if !has_git() {
        return;
    }
    let of = |about: &str, row: &str| entity("Contact", about, NAMED, row, "");
    for (about, row, ai) in [
        ("A supplier's person.", "su-1, name: Kit", false),
        ("Somebody at Globex.", "gx-1, name: Somebody else", false),
        ("Somebody at Globex.", "gx-1, name: Somebody else", true),
    ] {
        let a = acme("name", &[MEETING], &[("types/contact.yaml", &of("Somebody at Globex.", "gx-1, name: Kit"))]);
        a.moved("Contact");
        let d = a.dir.join("acme-internal");
        let mains = of(about, row);
        fs::write(d.join("types/contact.yaml"), &mains).unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-q", "-m", "By hand"]);
        if ai {
            let (said, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "acme-internal", "op": "set_type_description", "type": "Meeting", "text": "One meeting, in any room.", "reason": "Clearer" }));
            assert!(!bad, "{}", said);
        }
        let hold = "acme-internal has an entity Contact on main too, added after your branch put client-globex's there: undo the move, settle which is which, and move it again";
        assert!(a.update().contains(hold) || ai, "{}", about);
        assert!(a.priya.no("/api/structure/publish", json!({})).contains(hold), "{}", about);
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
    a.moved("Contact");
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order, in any country." }));
    a.sam_publishes("client-globex", json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "text": "The shop's number." }));
    a.priya.no("/api/structure/publish", json!({}));
    let said = a.priya.ok("/api/structure/cancel", json!({}))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("after 1 of 2 steps, and what is published stays: what moved into acme-internal is there"), "{}", said);
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    let said = a.priya.ok("/api/structure/undo", json!({ "move": id }))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("Published already, so it stays there until somebody takes it out: Contact in acme-internal"), "{}", said);
    a.server.stop().unwrap();
}

/// Fresh look at 0.4.38: something moved twice before Publish (client-globex, then acme-internal, then client-initech)
/// stayed on main in the middle space too, and nothing said so. It is in its last home alone, what came with it and stayed is in the middle one, and main there never had the rest.
#[test]
fn a_thing_moved_twice_is_in_its_last_home_alone() {
    if !has_git() {
        return;
    }
    let one = |r: &str| entity("Contact", "Somebody we talk to.", NAMED, r, "");
    let note = entity("CallNote", "What was said on a call.", "  said: { type: string, description: What was said. }\n", "n-1, said: Hi", "");
    let a = acme_with("twice", &[MEETING], &[("types/contact.yaml", &one("gx-1, name: Kit")), ("types/note.yaml", &note)], Some(&[]));
    let both = json!({ "names": [{ "kind": "entity", "name": "Contact" }, { "kind": "entity", "name": "CallNote" }], "to": "acme-internal" });
    a.priya.ok("/s/client-globex/api/structure/move", both);
    a.priya.ok("/s/acme-internal/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }], "to": "client-initech" }));
    a.priya.ok("/api/structure/publish", json!({}));
    let find = |space: &str, what: &str| git(&a.dir.join(space), &["grep", "-l", what, "main"]);
    assert_eq!(find("client-globex", "entity: Contact") + &find("acme-internal", "entity: Contact"), "");
    assert!(find("client-initech", "gx-1").contains("contact.yaml"));
    assert!(find("acme-internal", "entity: CallNote").contains("note.yaml") && find("client-globex", "entity: CallNote").is_empty());
    // no version of main there held it either
    assert_eq!(git(&a.dir.join("acme-internal"), &["log", "--first-parent", "--format=%h", "-Sgx-1", "main"]), "");
    assert!(a.mine().is_null(), "{:#}", a.mine());
    a.server.stop().unwrap();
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
    a.moved("Contact");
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
    a.moved("Contact");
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
    a.moved("Contact");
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
    let said = a.moved("Contact");
    assert!(said.contains("Contact stays in client-globex as a retired stub without its rows, since something still names it"), "{}", said);
    let id = a.mine()["moves"][0]["id"].as_str().unwrap().to_string();
    a.priya.ok("/api/structure/undo", json!({ "move": id }));
    assert_eq!(a.branch("client-globex", "types/contact.yaml"), was);
    a.moved("Contact");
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
    a.moved("Contact");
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

const SAID: &str = "  said: { type: string, description: What was said. }\n";

/// Fourth check of 0.4.38: a call note Priya's AI saved in the customer's space and she moved to acme-internal stayed on
/// main in the customer's space, when an ad table moved in there on the same branch, and Publish said it had worked. The
/// customer read the note. Now main there never holds it, not for a moment; what the same save made and she left is there.
#[test]
fn a_note_saved_in_a_customers_space_and_moved_out_is_never_on_main_there() {
    if !has_git() {
        return;
    }
    let ads = entity("GlobexAd", "One day of Globex's ads.", "  spend: { type: number, description: What it cost. }\n", "ad-1, spend: 5", "");
    let a = acme_with("note-out", &[MEETING], &[], Some(&[("types/globex_ad.yaml", &ads)]));
    let (addr, gpt) = (a.server.addr(), a.priya.chatgpt());
    let made = |name: &str, field: &str| json!({ "op": "add_type", "name": name, "description": "One of them.", "properties": { "id": { "type": "string", "key": true, "description": "Its number." }, field: { "type": "string", "description": "The words." } } });
    let (said, bad) = call(addr, &gpt, "propose_patch", json!({ "space": "client-globex", "reason": "From the call", "ops": [
        made("Campaign", "name"), { "op": "set_row", "type": "Campaign", "key": "c-1", "set": { "name": "Spring" } },
        made("CallNote", "said"), { "op": "set_row", "type": "CallNote", "key": "n-1", "set": { "said": "They may leave us" } } ] }));
    assert!(!bad, "{}", said);
    a.goes("CallNote", "client-globex", "acme-internal");
    a.goes("GlobexAd", "client-initech", "client-globex");
    let done = a.publishes();
    assert!(done.contains("4 steps"), "{}", done);
    assert_eq!(a.holds("client-globex", "CallNote") + &a.holds("client-initech", "GlobexAd"), "");
    assert!(a.holds("acme-internal", "They may leave us").contains("call_note") && a.holds("client-globex", "Spring").contains("campaign") && a.holds("client-globex", "ad-1").contains("globex_ad"));
    let globex = a.dir.join("client-globex");
    assert_eq!(git(&globex, &["log", "--first-parent", "-m", "--format=%s", "-SThey may leave us", "main"]), "", "no version of main there ever held it");
    // nor do its commits there say it
    assert!(!git(&globex, &["log", "--first-parent", "--format=%B", "main"]).contains("They may"), "nor its messages");
    let (told, bad) = call(addr, AGENT, "describe", json!({ "space": "client-globex", "name": "CallNote" }));
    assert!(bad, "{}", told);
    assert!(a.mine().is_null(), "{:#}", a.mine());
    a.server.stop().unwrap();
}

/// What leaves a space is on main there as main had it, word for word, until it goes: Priya's changes of it are in its new
/// home alone, and what stays behind for a link is a stub without a row.
#[test]
fn her_changes_of_what_leaves_are_never_on_main_in_the_old_home() {
    if !has_git() {
        return;
    }
    let deal = entity("Deal", "One contract.", "  contact_id: { type: string, description: Who signs. }\n", "d-1", "relationships:\n  signed_by: { to: Contact, cardinality: many-to-one, via: contact_id, description: Who signs. }\n");
    for (tag, more) in [("leaves", None), ("leaves-stub", Some(("types/deal.yaml", deal.as_str())))] {
        let contact = entity("Contact", "Somebody we talk to.", NAMED, "gx-1, name: Kit", "");
        let globex: Vec<(&str, &str)> = [("types/contact.yaml", contact.as_str())].into_iter().chain(more).collect();
        let a = acme_with(tag, &[MEETING], &globex, Some(&[("types/ad.yaml", &entity("Ad", "One ad.", NAMED, "ad-1", ""))]));
        let patch = |op: Json| a.priya.ok("/s/client-globex/api/patch", op);
        patch(json!({ "op": "set_row", "type": "Contact", "key": "gx-1", "set": { "name": "Kit, hard to deal with" } }));
        patch(json!({ "op": "set_row", "type": "Contact", "key": "gx-2", "set": { "name": "Nour" } }));
        patch(json!({ "op": "set_type_description", "type": "Order", "text": "One order, paid or not." }));
        a.goes("Contact", "client-globex", "acme-internal");
        a.goes("Ad", "client-initech", "client-globex");
        let done = a.publishes();
        assert!(done.contains("4 steps"), "{}", done);
        let was = contact.trim();
        let each = a.each("client-globex", "types/contact.yaml");
        assert_eq!((each.len(), each[0].as_str()), (2, was), "{}: as it was, then gone: {:#?}", tag, each);
        assert!(if more.is_some() { each[1].contains("retired:") && !each[1].contains("gx-") } else { each[1].is_empty() }, "{}: {}", tag, each[1]);
        let there = a.main("acme-internal", "types/contact.yaml");
        assert!(there.contains("hard to deal with") && there.contains("Nour"), "{}", there);
        assert!(a.main("client-globex", "types/order.yaml").contains("paid or not") && a.holds("client-globex", "ad-1").contains("ad.yaml"));
        assert!(a.mine().is_null(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
}

/// Two moved together, one changed in the space between and the other moved on: each is in its last home alone. And two
/// that swapped places with one that came and went: nothing is asked that nobody changed.
#[test]
fn each_of_two_moved_together_is_in_its_last_home() {
    if !has_git() {
        return;
    }
    let (visit, deal) = (entity("Visit", "One visit.", NAMED, "v-1", ""), entity("Deal", "One contract.", NAMED, "d-1", ""));
    let both = json!({ "names": [{ "kind": "entity", "name": "Visit" }, { "kind": "entity", "name": "Deal" }], "to": "client-initech" });
    let a = acme_with("together", &[MEETING], &[("types/visit.yaml", &visit), ("types/deal.yaml", &deal)], Some(&[]));
    a.priya.ok("/s/client-globex/api/structure/move", both);
    a.priya.ok("/s/client-initech/api/patch", json!({ "op": "set_row", "type": "Deal", "key": "d-1", "set": { "name": "Signed" } }));
    a.goes("Visit", "client-initech", "acme-internal");
    a.publishes();
    let where_is = |what: &str| ["acme-internal", "client-globex", "client-initech"].into_iter().filter(|s| !a.holds(s, what).is_empty()).collect::<Vec<_>>();
    assert_eq!((where_is("entity: Visit"), where_is("entity: Deal"), where_is("Signed")), (vec!["acme-internal"], vec!["client-initech"], vec!["client-initech"]));
    assert_eq!(a.each("client-initech", "types/visit.yaml"), [""], "never on main in the space between");
    a.server.stop().unwrap();
    // Contact goes to acme-internal and back home, where she writes about it; Deal, which she changed, goes there with it
    let one = entity("Contact", "Somebody we talk to.", NAMED, "gx-1, name: Kit", "");
    let a = acme_with("came-and-went", &[MEETING, ("types/deal.yaml", &deal)], &[("types/contact.yaml", &one), ("types/visit.yaml", &visit)], Some(&[]));
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }, { "kind": "entity", "name": "Visit" }], "to": "acme-internal" }));
    a.priya.ok("/s/acme-internal/api/patch", json!({ "op": "set_row", "type": "Deal", "key": "d-1", "set": { "name": "Signed" } }));
    a.priya.ok("/s/acme-internal/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Deal" }, { "kind": "entity", "name": "Contact" }], "to": "client-globex" }));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Contact", "text": "Hers." }));
    a.publishes();
    let where_is = |what: &str| ["acme-internal", "client-globex"].into_iter().filter(|s| !a.holds(s, what).is_empty()).collect::<Vec<_>>();
    assert_eq!((where_is("entity: Contact"), where_is("description: Hers."), where_is("Signed"), where_is("entity: Visit")), (vec!["client-globex"], vec!["client-globex"], vec!["client-globex"], vec!["acme-internal"]));
    a.server.stop().unwrap();
}

/// Several entities in one file: moved away and back home, it was refused for a second Visit; and one that leaves waits in
/// the file, as main has it, while another in it is published as she changed it.
#[test]
fn a_file_of_several_loses_one_at_the_last_step() {
    if !has_git() {
        return;
    }
    let one = |name: &str, about: &str| format!("  - entity: {name}\n    description: {about}\n    properties:\n      id: {{ type: string, key: true, description: Its number. }}\n      a: {{ type: string, description: One word. }}\n    instances:\n      - {{ id: {name}-1, a: one }}\n");
    let all = format!("entities:\n{}{}", one("Visit", "One visit."), one("Deal", "One contract."));
    let a = acme("several-back", &[MEETING], &[("types/all.yaml", &all)]);
    a.goes("Visit", "client-globex", "acme-internal");
    a.goes("Visit", "acme-internal", "client-globex");
    a.publishes();
    assert_eq!((a.holds("client-globex", "Visit-1").lines().count(), a.holds("acme-internal", "Visit-1")), (1, String::new()));
    a.server.stop().unwrap();
    let a = acme_with("several", &[MEETING], &[("types/all.yaml", &all)], Some(&[("types/ad.yaml", &entity("Ad", "One ad.", NAMED, "ad-1", ""))]));
    let set = |name: &str| a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_row", "type": name, "key": format!("{}-1", name), "set": { "a": "hers" } }));
    set("Visit");
    a.goes("Visit", "client-globex", "acme-internal");
    set("Deal");
    a.goes("Ad", "client-initech", "client-globex");
    let before = a.each("client-globex", "types/all.yaml").len();
    a.publishes();
    let each = a.each("client-globex", "types/all.yaml");
    assert_eq!(each.len(), before + 2, "{:#?}", each);
    let (half, last) = (&each[before], &each[before + 1]);
    assert!(half.matches("hers").count() == 1 && half.contains("Visit-1") && half.contains("Deal-1"), "her Deal, and main's Visit: {}", half);
    assert!(last.contains("hers") && !last.contains("Visit"), "{}", last);
    assert_eq!(a.holds("acme-internal", "hers").lines().count(), 1);
    a.server.stop().unwrap();
}

/// Stopped after things came in to client-globex and before what leaves it left, while Sam changes what leaves on main
/// there: another server finishes it, and Cancel and Publish does as well. Neither asks about what the first half wrote.
#[test]
fn a_publish_stopped_between_coming_in_and_going_out_is_finished() {
    if !has_git() {
        return;
    }
    for how in ["finish", "publish"] {
        let contact = entity("Contact", "Somebody we talk to.", NAMED, "gx-1, name: Kit", "");
        let a = acme_with(&format!("between-{}", how), &[MEETING], &[("types/contact.yaml", &contact)], Some(&[]));
        for (name, id) in [("Ad", "ad-1"), ("Promo", "promo-1"), ("Lead", "lead-1")] {
            a.sam.ok("/s/acme-sales/api/create", json!({ "kind": "type", "name": name, "content": entity(name, "One of ours.", NAMED, id, "") }));
        }
        a.sam.ok("/s/acme-sales/api/draft/publish", json!({}));
        // Ad and Promo come in together, and Promo moves on
        a.priya.ok("/s/acme-sales/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Ad" }, { "kind": "entity", "name": "Promo" }], "to": "client-globex" }));
        a.goes("Promo", "client-globex", "acme-internal");
        a.goes("Lead", "acme-sales", "client-initech");
        a.priya.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "CallNote", "content": entity("CallNote", "What was said on a call.", SAID, "n-1, said: Hard to deal with", "") }));
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "names": [{ "kind": "entity", "name": "Contact" }, { "kind": "entity", "name": "CallNote" }], "to": "acme-internal" }));
        a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_row", "type": "Ad", "key": "ad-1", "set": { "name": "Spring" } }));
        // Priya and Sam each change a line of Initech's Order: that step stops, after client-globex got its Ad
        a.priya.ok("/s/client-initech/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order of theirs." }));
        a.sam_publishes("client-initech", json!({ "op": "set_property_description", "type": "Order", "property": "order_id", "text": "The number on the box." }));
        let no = a.priya.no("/api/structure/publish", json!({}));
        assert!(no.contains("Step 3 of 5") && no.contains("Update my branch"), "{}", no);
        assert!(a.holds("client-globex", "Spring").contains("ad.yaml") && a.main("client-globex", "types/contact.yaml") == contact.trim(), "{}", a.main("client-globex", "types/contact.yaml"));
        a.sam_sets("gx-7", "Sam's");
        let Acme { dir, server, links, _f, .. } = a;
        server.stop().unwrap();
        let server = Server::start(&dir, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
        let a = Acme { priya: Browser::open(server.addr(), &links[0]), sam: Browser::open(server.addr(), &links[1]), dir, server, links, _f };
        if how == "publish" {
            a.priya.ok("/api/structure/cancel", json!({}));
        }
        let said = a.update();
        assert!(said.contains("followed it to acme-internal"), "{}", said);
        a.priya.ok(&format!("/api/structure/{}", how), json!({}));
        let there = a.main("acme-internal", "types/contact.yaml");
        assert!(there.contains("gx-1") && there.contains("gx-7") && !a.holds("acme-internal", "Hard to deal").is_empty(), "{}", there);
        let each = a.each("client-globex", "types/contact.yaml");
        assert!(each.len() == 3 && each[1].contains("gx-7") && each[2].is_empty(), "as Sam left it, then gone: {:#?}", each);
        assert_eq!(git(&a.dir.join("client-globex"), &["log", "--first-parent", "-m", "--format=%s", "-SHard to deal", "main"]), "");
        assert_eq!((a.holds("client-globex", "ad-1").lines().count(), a.holds("acme-sales", "ad-1").as_str(), a.holds("client-initech", "lead-1").lines().count()), (1, "", 1));
        assert_eq!((a.holds("client-globex", "promo-1").as_str(), a.holds("acme-internal", "promo-1").lines().count(), a.holds("acme-sales", "promo-1").as_str()), ("", 1, ""));
        assert!(a.mine().is_null(), "{:#}", a.mine());
        a.server.stop().unwrap();
    }
}

/// What can't be right in between is refused before the first step, with a way out that works: what leaves is an entity
/// Deal on main, and she made a metric of that name meanwhile;
/// and main gave its file another name.
#[test]
fn what_cant_be_right_half_way_is_refused_before_the_first_step() {
    if !has_git() {
        return;
    }
    let deal = entity("Deal", "One contract.", NAMED, "d-1", "");
    let a = acme_with("half-wrong", &[MEETING], &[("types/deal.yaml", &deal)], Some(&[("types/ad.yaml", &entity("Ad", "One ad.", NAMED, "ad-1", "")), ("types/lead.yaml", &entity("Lead", "One lead.", NAMED, "l-1", ""))]));
    a.goes("Deal", "client-globex", "acme-internal");
    a.priya.ok("/s/client-globex/api/create", json!({ "kind": "metric", "name": "Deal", "content": "metrics:\n  - metric: Deal\n    description: What a contract is worth.\n    sql: select 1\n" }));
    a.goes("Ad", "client-initech", "client-globex");
    let tips = || ["acme-internal", "client-globex", "client-initech"].map(|s| git(&a.dir.join(s), &["rev-parse", "main"]));
    let was = tips();
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("client-globex both gains and loses, and in between it wouldn't check") && no.contains("the one into client-globex, publish, then make them again"), "{}", no);
    assert_eq!((tips(), a.priya.get("/api/structure")["publishing"].is_null()), (was, true), "nothing was published: {}", no);
    let last = || a.mine()["moves"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap().to_string();
    a.priya.ok("/api/structure/undo", json!({ "move": last() }));
    a.publishes();
    a.goes("Ad", "client-initech", "client-globex");
    a.publishes();
    assert_eq!(a.holds("client-globex", "ad-1"), "main:types/ad.yaml");
    // main renames the file of what leaves meanwhile: taken out of the old one alone it would stay there
    a.goes("Ad", "client-globex", "acme-internal");
    a.goes("Lead", "client-initech", "client-globex");
    let globex = a.dir.join("client-globex");
    git(&globex, &["mv", "types/ad.yaml", "types/adverts.yaml"]);
    git(&globex, &["commit", "-q", "-m", "A better name"]);
    let was = tips();
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains("client-globex would still have Ad afterwards, as main changed there since your branch began: press Update my branch") && tips() == was, "{}", no);
    a.update();
    a.publishes();
    assert_eq!((a.holds("acme-internal", "ad-1").lines().count(), a.holds("client-globex", "ad-1").as_str()), (1, ""));
    assert_eq!((a.holds("acme-internal", "deal_id: d-1").as_str(), a.holds("client-globex", "deal_id: d-1").as_str()), ("main:types/deal.yaml", ""));
    a.server.stop().unwrap();
}

/// A thing that moved on and left a stub on the way is not there any more: what main changed at its first home is never
/// written over the stub, which would be the whole thing again, in two spaces.
#[test]
fn a_stub_on_the_way_never_becomes_the_thing_again() {
    if !has_git() {
        return;
    }
    let deal = entity("Deal", "One contract.", NAMED, "d-1", "");
    let note = entity("CallNote", "What was said.", &format!("{}  deal_id: {{ type: string, description: Which deal. }}\n", NAMED), "n-1", "relationships:\n  about: { to: Deal, cardinality: many-to-one }\n");
    let a = acme_with("stub-on-the-way", &[MEETING, ("types/deal.yaml", &deal), ("types/note.yaml", &note)], &[ORDER], Some(&[("types/team.yaml", &entity("Team", "One team.", NAMED, "t-1", ""))]));
    a.priya.ok("/s/acme-internal/api/structure/move", json!({ "to": "client-globex", "names": [{ "kind": "entity", "name": "CallNote" }, { "kind": "entity", "name": "Deal" }] }));
    a.goes("Deal", "client-globex", "client-initech");
    let home = a.dir.join("acme-internal");
    std::fs::write(home.join("types/deal.yaml"), deal.replace("One contract.", "One signed contract.")).unwrap();
    git(&home, &["commit", "-q", "-am", "Said better"]);
    a.update();
    let c = a.mine()["clashes"][0].clone();
    assert_eq!((c["name"].as_str(), c["from"].as_str()), (Some("Deal"), Some("acme-internal")), "{}", c);
    let no = a.priya.no("/api/structure/settle", json!({ "name": "Deal", "take": "main" }));
    assert!(no.contains("Deal isn't in client-globex any more: undo your move of it, or keep yours"), "{}", no);
    a.priya.ok("/api/structure/settle", json!({ "name": "Deal", "take": "mine" }));
    a.publishes();
    assert_eq!(["acme-internal", "client-globex", "client-initech"].map(|s| a.holds(s, "deal_id: d-1")), ["", "", "main:types/deal.yaml"].map(String::from));
    a.server.stop().unwrap();
}

/// Visit, with its link to Order and a word on who keeps it, leaves client-globex while Ad comes in, and the Publish stops
/// at a step after that. Half way it is as main had it, to the letter: "Update my branch" carries no loss to its new home,
/// and Cancel and Undo give it back whole. So with a link in a file of its own.
#[test]
fn a_link_is_kept_when_a_publish_stops_half_way() {
    if !has_git() {
        return;
    }
    let visit = format!("# Kept by the sales desk\n{}", entity("Visit", "One visit.", &format!("{}  order_id: {{ type: string, description: Which order. }}\n", NAMED), "v-1, order_id: o-1", "relationships:\n  to_order: { to: Order, cardinality: many-to-one, via: order_id }\n"));
    let at_order = "relationship: at_order\nfrom: Visit\nto: Order # what it was about\ncardinality: many-to-many\nresolved: elsewhere\ndescription: What the visit was about.\n";
    for how in ["update", "undo"] {
        let a = acme_with(&format!("links-{}", how), &[MEETING], &[("types/visit.yaml", &visit), ("relationships/at_order.yaml", at_order)], Some(&[("types/ad.yaml", &entity("Ad", "One ad.", NAMED, "ad-1", "")), ("types/lead.yaml", &entity("Lead", "One lead.", NAMED, "l-1", ""))]));
        a.goes("Ad", "client-initech", "client-globex");
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-internal", "names": [{ "kind": "entity", "name": "Visit" }, { "kind": "entity", "name": "Order" }, { "kind": "link", "name": "at_order" }] }));
        a.goes("Lead", "client-initech", "acme-sales");
        a.priya.ok("/s/acme-sales/api/patch", json!({ "op": "set_type_description", "type": "Meeting", "text": "One meeting of ours." }));
        a.sam_publishes("acme-sales", json!({ "op": "set_property_description", "type": "Meeting", "property": "meeting_id", "text": "The number in the calendar." }));
        let no = a.priya.no("/api/structure/publish", json!({}));
        assert!(no.contains("Step 3 of 5") && no.contains("Update my branch") && !a.holds("client-globex", "ad-1").is_empty(), "{}", no);
        let there = |space: &str| (a.main(space, "types/visit.yaml"), a.main(space, "relationships/at_order.yaml"));
        let was = (visit.trim().to_string(), at_order.trim().to_string());
        assert_eq!(there("client-globex"), was, "after the stop");
        if how == "undo" {
            a.priya.ok("/api/structure/cancel", json!({}));
            a.priya.ok("/api/structure/discard", json!({}));
            assert_eq!(there("client-globex"), was, "after Cancel and Undo");
            assert_eq!((a.each("client-globex", "types/visit.yaml").len(), a.priya.get("/s/client-globex/api/draft")["files"].to_string().contains("visit")), (1, false));
        } else {
            let said = a.update();
            assert!(!said.contains("Visit"), "nobody changed Visit: {}", said);
            assert_eq!((there("acme-internal"), a.branch("acme-internal", "types/visit.yaml")), (was.clone(), String::new()), "after Update nothing more waits there");
            a.publishes();
            assert_eq!((there("acme-internal"), a.holds("client-globex", "to_order")), (was, String::new()), "after Publish");
            let (d, _) = call(a.server.addr(), AGENT, "describe", json!({ "space": "acme-internal", "name": "Visit" }));
            assert!(d.contains("to_order") && d.contains("at_order"), "{}", d);
        }
        a.server.stop().unwrap();
    }
}

/// A space is published after the base it builds on, when what comes in names what goes to the base: refused at the first
/// step, for ever, as the base's own Project goes to a space that something leaves for the first one.
#[test]
fn a_base_is_published_before_what_builds_on_it() {
    if !has_git() {
        return;
    }
    let note = entity("Note", "What was said.", &format!("{}  team_id: {{ type: string, description: Which team. }}\n", NAMED), "n-1", "relationships:\n  to_team: { to: Team, cardinality: many-to-one, via: team_id }\n");
    let a = acme_on("base-first", "uses:\n  - { space: acme-base }\n", &[MEETING], &[], Some(&[TEAM, ("types/note.yaml", &note)]));
    for (name, from, to) in [("Team", "client-initech", "acme-base"), ("Note", "client-initech", "client-globex"), ("Project", "acme-base", "acme-sales"), ("Meeting", "acme-sales", "client-globex")] {
        a.goes(name, from, to);
    }
    assert_eq!(a.mine()["problems"], json!([]));
    a.publishes();
    assert_eq!(["One team of ours", "n-1", "Office move", "One meeting"].map(|x| ["acme-base", "client-globex", "acme-sales"].iter().filter(|s| !a.holds(s, x).is_empty()).copied().collect::<Vec<_>>()), [["acme-base"], ["client-globex"], ["acme-sales"], ["client-globex"]]);
    a.server.stop().unwrap();
}

/// Nothing is in neither place for a moment: what comes in under a file name main still has gets one of its own, and a new
/// thing under the name of one that left waits until that one is gone from main.
#[test]
fn nothing_is_in_neither_place_for_a_moment() {
    if !has_git() {
        return;
    }
    let ad = entity("Ad", "One ad.", NAMED, "ad-1", "");
    let (person, staff) = (entity("Person", "Somebody of theirs.", NAMED, "p-1", ""), format!("# Ours\n{}", entity("Staff", "One of us.", NAMED, "s-1", "")));
    // two of one file name change places
    let a = acme_with("change-places", &[MEETING, ("types/people.yaml", &staff)], &[("types/people.yaml", &person)], Some(&[("types/ad.yaml", &ad)]));
    a.goes("Ad", "client-initech", "client-globex");
    a.goes("Person", "client-globex", "acme-internal");
    a.goes("Staff", "acme-internal", "client-globex");
    a.publishes();
    assert_eq!(a.once("client-globex", "ad-1", &["s-1", "p-1"]), [true, true], "Staff came in with Ad, before it left");
    assert_eq!((a.holds("client-globex", "s-1").as_str(), a.main("client-globex", "types/people-2.yaml").as_str()), ("main:types/people-2.yaml", staff.trim()));
    assert_eq!((a.holds("acme-internal", "p-1").lines().count(), a.holds("acme-internal", "s-1").as_str(), a.holds("client-globex", "p-1").as_str()), (1, "", ""));
    // it goes home under the name it had there
    a.goes("Ad", "client-globex", "client-initech");
    a.goes("Ad", "client-initech", "client-globex");
    assert_eq!(a.branch("client-globex", "types/ad.yaml"), ad.trim());
    a.server.stop().unwrap();
    // their own Contact, in the file ours was in, and in another
    for file in ["contact", "client-contact"] {
        let a = acme_with(&format!("new-{}", file), &[MEETING, ("types/ad.yaml", &ad)], &[("types/contact.yaml", &entity("Contact", "Somebody we talk to.", NAMED, "ours-1", ""))], None);
        a.goes("Contact", "client-globex", "acme-internal");
        let (said, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_change", json!({ "space": "client-globex", "file": format!("types/{}.yaml", file), "content": entity("Contact", "Somebody of theirs.", NAMED, "theirs-1", ""), "reason": "Their own" }));
        assert!(!bad, "{}", said);
        a.goes("Ad", "acme-internal", "client-globex");
        a.publishes();
        assert_eq!(a.once("client-globex", "ad-1", &["ours-1", "theirs-1"]), [true, false], "{}: ours is there until acme-internal has it", file);
        assert_eq!((a.holds("client-globex", "ours-1").as_str(), a.holds("client-globex", "theirs-1").lines().count(), a.holds("acme-internal", "ours-1").lines().count(), a.holds("acme-internal", "theirs-1").as_str()), ("", 1, 1, ""));
        a.server.stop().unwrap();
    }
}

/// Sam publishes a new Ad in client-globex after Priya's branch began there, and Priya moves it away: Publish said it
/// worked, and Ad was still there. It asks for Update my branch first, before any step, and then Ad is gone from there.
#[test]
fn what_main_added_since_leaves_only_after_an_update() {
    if !has_git() {
        return;
    }
    let a = acme("added-since", &[MEETING], &[]);
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order of theirs." }));
    a.sam.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "Ad", "content": entity("Ad", "One ad.", NAMED, "ad-1", "") }));
    a.sam.ok("/s/client-globex/api/draft/publish", json!({}));
    a.moved("Ad");
    let says = "client-globex would still have Ad afterwards, as main changed there since your branch began: press Update my branch, then publish again";
    assert_eq!(a.mine()["problems"], json!([says]));
    let no = a.priya.no("/api/structure/publish", json!({}));
    assert!(no.contains(says) && a.holds("acme-internal", "ad-1").is_empty(), "{}", no);
    a.update();
    assert_eq!(a.mine()["problems"], json!([]));
    a.publishes();
    assert_eq!((a.holds("client-globex", "ad-1").as_str(), a.holds("acme-internal", "ad-1").lines().count(), a.holds("client-globex", "One order of theirs").lines().count()), ("", 1, 1));
    a.server.stop().unwrap();
}

/// A space starts with an empty glossary. Sam adds its first word after Priya's branch began there, and Priya moves the
/// word away: no file and an empty one are the same nothing, so Update my branch has nothing to ask. A word both
/// of them added there, each in their own way, is still named.
#[test]
fn the_first_word_of_a_glossary_leaves_after_an_update() {
    if !has_git() {
        return;
    }
    for own in [true, false] {
        let a = acme(&format!("first-word-{}", own), &[MEETING], &[("glossary.yaml", "# Business words\nterms: []\n")]);
        a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order of theirs." }));
        a.sam_publishes("client-globex", json!({ "op": "add_term", "term": "MRR", "means": "Order", "description": "What comes in each month." }));
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-internal", "names": [{ "kind": "term", "name": "MRR" }] }));
        if own {
            a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_term", "term": "churn", "means": "Order", "description": "Who left." }));
            a.sam_publishes("client-globex", json!({ "op": "add_term", "term": "churn", "means": "Order", "description": "Orders that stopped." }));
            let no = a.priya.no("/api/structure/update", json!({}));
            assert_eq!(no, "In glossary.yaml, the word \"churn\" was changed on main and in your branch, each in its own way. Make it what main has, press Update my branch, then change it. Or discard your branch.");
        } else {
            a.update();
            a.publishes();
            assert_eq!((a.holds("client-globex", "MRR").as_str(), a.holds("acme-internal", "term: MRR").as_str(), a.holds("client-globex", "One order of theirs").lines().count()), ("", "main:glossary.yaml", 1));
        }
        a.server.stop().unwrap();
    }
}

/// Priya makes a Lead in client-globex on her branch and moves it to acme-internal; Sam publishes a Lead of their own in
/// client-globex, before the move or after it. Hers was never on main there, so Sam's stays, whether she presses Update my
/// branch or not: it was taken off main, and nothing said so. The same for a word.
#[test]
fn what_somebody_else_made_there_of_the_same_name_stays() {
    if !has_git() {
        return;
    }
    let lead = |row: &str| json!({ "kind": "type", "name": "Lead", "content": entity("Lead", "Somebody who may buy.", NAMED, row, "") });
    let word = |about: &str| json!({ "op": "add_term", "term": "lead", "means": "Order", "description": about });
    let brief = ("glossary.yaml", "terms:\n  - term: brief\n    means: Order\n    description: What they ask for.\n");
    for (first, update) in [(true, false), (true, true), (false, false), (false, true)] {
        let a = acme(&format!("own-lead-{}-{}", first, update), &[MEETING, ORDER], &[brief]);
        let sams = || {
            a.sam.ok("/s/client-globex/api/create", lead("sam-1"));
            a.sam_publishes("client-globex", word("What a paper opens with."));
        };
        a.priya.ok("/s/client-globex/api/create", lead("priya-1"));
        a.priya.ok("/s/client-globex/api/patch", word("Hers alone."));
        if first {
            sams();
        }
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-internal", "names": [{ "kind": "entity", "name": "Lead" }, { "kind": "term", "name": "lead" }] }));
        if !first {
            sams();
        }
        assert_eq!(a.mine()["problems"], json!([]));
        if update {
            let said = a.update();
            assert!(!said.contains("keep yours"), "{}", said);
            assert_eq!((&a.mine()["problems"], &a.mine()["clashes"]), (&json!([]), &json!([])));
            let no = a.priya.no("/api/structure/discard", json!({}));
            assert_eq!(no, "client-globex has an entity Lead of its own on main now, so yours can't go back there: publish it in acme-internal, or take it out there and press Publish (nothing was undone)");
        }
        a.publishes();
        let where_is = |x: &str| ["client-globex", "acme-internal"].map(|s| a.holds(s, x).lines().count());
        assert_eq!(["sam-1", "opens with", "priya-1", "Hers alone"].map(where_is), [[1, 0], [1, 0], [0, 1], [0, 1]], "Sam first: {}, Update: {}", first, update);
        a.server.stop().unwrap();
    }
    // a Lead of hers that was published there is main's by then, and leaves
    let a = acme("own-lead-published", &[MEETING], &[]);
    a.priya.ok("/s/client-globex/api/create", lead("priya-1"));
    a.priya.ok("/s/client-globex/api/draft/publish", json!({}));
    a.moved("Lead");
    a.publishes();
    assert_eq!((a.holds("client-globex", "priya-1").as_str(), a.holds("acme-internal", "priya-1").lines().count()), ("", 1));
    a.server.stop().unwrap();
}

/// The only word of client-globex's glossary leaves and another space's word comes in: the one that left was written back
/// with it, so it stayed on main and Publish said it had worked. The same when it comes home: it was there twice.
#[test]
fn the_only_word_that_left_is_not_written_back() {
    if !has_git() {
        return;
    }
    let glossary = |word: &str| format!("terms:\n  - term: {}\n    means: Order\n    description: One {} more.\n", word, word);
    let goes = |a: &Acme, word: &str, from: &str, to: &str| {
        a.priya.ok(&format!("/s/{}/api/structure/move", from), json!({ "to": to, "names": [{ "kind": "term", "name": word }] }));
    };
    for home in [false, true] {
        let a = acme(&format!("only-word-{}", home), &[MEETING, ORDER, ("glossary.yaml", &glossary("margin"))], &[("glossary.yaml", &glossary("discount"))]);
        goes(&a, "discount", "client-globex", "acme-internal");
        if home {
            goes(&a, "discount", "acme-internal", "client-globex");
            assert_eq!(a.branch("client-globex", "glossary.yaml"), glossary("discount").trim());
        } else {
            goes(&a, "margin", "acme-internal", "client-globex");
            assert_eq!(a.branch("client-globex", "glossary.yaml"), glossary("margin").trim());
            a.publishes();
            assert_eq!((a.main("client-globex", "glossary.yaml").as_str(), a.main("acme-internal", "glossary.yaml").as_str()), (glossary("margin").trim(), glossary("discount").trim()));
        }
        a.server.stop().unwrap();
    }
}

/// Sam publishes a new thing in client-globex after Priya's branch began there, and Priya moves it out. Then something else
/// lines her branch up with main: her AI saves a row, or she presses Update in that one space. That brought it back, the
/// warning went, and Publish said it had worked with the thing still there for Globex to read. The same for a word in a
/// glossary she added one of her own to, and for the rows of a thing that leaves a stub.
#[test]
fn what_lining_up_brings_back_leaves_again() {
    if !has_git() {
        return;
    }
    let said = |x: &str| format!("client-globex would still have {} afterwards, as main changed there since your branch began: press Update my branch, then publish again", x);
    let row = |name: &str| json!({ "op": "set_type_description", "type": "Order", "text": name });
    for how in ["ai", "update", "word", "stub"] {
        let a = acme(&format!("lined-up-{}", how), &[MEETING], &[]);
        a.priya.ok("/s/client-globex/api/patch", row("One order of theirs."));
        a.sam.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "Ad", "content": entity("Ad", "One ad.", NAMED, "ad-1", "") }));
        if how == "stub" {
            a.sam.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "Call", "content": entity("Call", "One call.", "  ad_id: { type: string, description: Which ad. }\n", "call-1", "relationships:\n  about: { to: Ad, cardinality: many-to-one, via: ad_id }\n") }));
        }
        a.sam_publishes("client-globex", json!({ "op": "add_term", "term": "MRR", "means": "Order", "description": "What comes in." }));
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-internal", "names": [{ "kind": "entity", "name": "Ad" }, { "kind": "term", "name": "MRR" }] }));
        match how {
            "update" => a.priya.ok("/s/client-globex/api/draft/update", json!({})),
            "word" => a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_term", "term": "churn", "means": "Order", "description": "Who left." })),
            _ => {
                let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "client-globex", "op": "set_type_description", "type": "Order", "text": "One order, said again.", "reason": "Clearer" }));
                assert!(!bad, "{}", ai);
                Json::Null
            }
        };
        assert_eq!(a.mine()["problems"], json!([said("Ad"), said("MRR")]), "{}", how);
        let no = a.priya.no("/api/structure/publish", json!({}));
        assert!(no.contains(&said("Ad")) && a.holds("acme-internal", "ad-1").is_empty(), "{}: {}", how, no);
        a.update();
        assert_eq!(a.mine()["problems"], json!([]), "{}", how);
        a.publishes();
        let there = |s: &str| ["ad-1", "What comes in"].map(|x| a.holds(s, x).lines().count());
        assert_eq!((there("client-globex"), there("acme-internal")), ([0, 0], [1, 1]), "{}", how);
        assert_eq!((a.holds("client-globex", "entity: Ad").is_empty(), a.holds("client-globex", "Who left").is_empty()), (how != "stub", how != "word"), "{}", how);
        a.server.stop().unwrap();
    }
    // her AI changed it there after it was brought back: hers to say which, and nothing of it is thrown away
    let a = acme("lined-up-changed", &[MEETING], &[]);
    a.priya.ok("/s/client-globex/api/patch", row("One order of theirs."));
    a.sam.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "Ad", "content": entity("Ad", "One ad.", NAMED, "ad-1", "") }));
    a.sam.ok("/s/client-globex/api/draft/publish", json!({}));
    a.moved("Ad");
    let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "client-globex", "op": "set_row", "type": "Ad", "key": "ad-1", "set": { "name": "Said later" }, "reason": "Its name" }));
    assert!(!bad, "{}", ai);
    let says = "client-globex has Ad again, which main added there since your branch began, and your branch changed it there: take it out of client-globex, or undo the move";
    assert_eq!(a.mine()["problems"], json!([says]));
    a.update();
    assert!(a.mine()["problems"] == json!([says]) && a.branch("client-globex", "types/ad.yaml").contains("Said later"));
    assert_eq!(a.priya.send("DELETE", "/s/client-globex/api/file?file=types/ad.yaml", Some(&json!({}))).0, 200);
    a.publishes();
    assert_eq!((a.holds("client-globex", "ad-1").as_str(), a.holds("acme-internal", "ad-1").lines().count()), ("", 1));
    a.server.stop().unwrap();
}

/// Priya's own Lead and one Sam published, in two files of client-globex, side by side on her branch: the move takes Sam's,
/// and what it leaves is hers. Publish says nothing, and Update takes out only what main has.
#[test]
fn her_own_beside_a_colleagues_is_never_taken_out() {
    if !has_git() {
        return;
    }
    for stub in [false, true] {
        let a = acme_with(&format!("beside-{}", stub), &[MEETING], &[], Some(&[]));
        let lead = "entity: Lead\ndescription: Sam's, who may buy.\nproperties:\n  id: { type: string, key: true, description: Its number. }\n";
        a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_type", "name": "Lead", "description": "Hers, who may buy.", "properties": { "id": { "type": "string", "key": true, "description": "Its number." } } }));
        let d = a.dir.join("client-globex");
        std::fs::write(d.join("types/buyers.yaml"), lead).unwrap();
        git(&d, &["add", "types/buyers.yaml"]);
        git(&d, &["commit", "-q", "-m", "Sam's own Lead"]);
        let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "client-globex", "op": "set_type_description", "type": "Order", "text": "One order of theirs.", "reason": "Clearer" }));
        assert!(!bad, "{}", ai);
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-internal", "names": [{ "kind": "entity", "name": "Lead" }], "stub": stub }));
        assert!(a.branch("acme-internal", "types/buyers.yaml").contains("Sam's, who may buy"), "{}", stub);
        let said = a.priya.send("POST", "/api/structure/update", Some(&json!({}))).1.to_string();
        assert!(!said.contains("Lead is out of"), "{}: {}", stub, said);
        assert!(a.branch("client-globex", "types/lead.yaml").contains("Hers, who may buy"), "{}: {}", stub, said);
        let says = a.mine()["problems"].to_string();
        assert!(!says.contains("would still have Lead") && !says.contains("has Lead again"), "{}: {}", stub, says);
        a.server.stop().unwrap();
    }
}

/// A word Sam published in client-globex, moved out twice before Update my branch, as her page still shows it there, and
/// brought back by her AI's save: said once, and taken out once.
#[test]
fn a_word_moved_out_twice_is_taken_out_once() {
    if !has_git() {
        return;
    }
    let a = acme_with("out-twice", &[MEETING], &[("glossary.yaml", "terms:\n  - term: brief\n    means: Order\n    description: What they ask for.\n")], Some(&[]));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Order", "text": "One order of theirs." }));
    a.sam_publishes("client-globex", json!({ "op": "add_term", "term": "MRR", "means": "Order", "description": "What comes in." }));
    for to in ["acme-internal", "client-initech"] {
        a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": to, "names": [{ "kind": "term", "name": "MRR" }] }));
    }
    let (ai, bad) = call(a.server.addr(), &a.priya.chatgpt(), "propose_patch", json!({ "space": "client-globex", "op": "set_type_description", "type": "Order", "text": "One order, said again.", "reason": "Clearer" }));
    assert!(!bad, "{}", ai);
    assert_eq!(a.mine()["problems"], json!(["client-globex would still have MRR afterwards, as main changed there since your branch began: press Update my branch, then publish again"]));
    assert_eq!(a.update().matches("MRR").count(), 1);
    a.publishes();
    assert_eq!(["client-globex", "acme-internal", "client-initech"].map(|s| a.holds(s, "What comes in").lines().count()), [0, 1, 1]);
    assert_eq!(a.holds("client-globex", "What they ask for"), "main:glossary.yaml");
    a.server.stop().unwrap();
}

/// Priya's AI makes a Lead in client-globex and changes it in a second save. Sam accepts the first, so Lead is on main there,
/// and what is left can't be lined up. She moves Lead out: it was taken for hers alone, never published, and stayed.
#[test]
fn what_was_accepted_before_the_move_leaves_too() {
    if !has_git() {
        return;
    }
    let a = acme("accepted-part", &[MEETING], &[]);
    a.priya.ok("/s/client-globex/api/create", json!({ "kind": "type", "name": "Lead", "content": entity("Lead", "Somebody who may buy.", NAMED, "priya-1", "") }));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Lead", "text": "Somebody who asked for a price." }));
    let ids: Vec<String> = a.priya.get("/s/client-globex/api/draft/saves")["saves"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
    a.priya.ok("/s/client-globex/api/draft/ask", json!({ "says": "Look at these" }));
    let seen = a.sam.get("/s/client-globex/api/draft/saves?draft=priya")["seen"].clone();
    a.sam.ok("/s/client-globex/api/proposals/accept", json!({ "id": "draft-priya", "seen": seen, "left": [{ "save": ids[1], "why": "Not now" }] }));
    assert_eq!(a.holds("client-globex", "priya-1"), "main:types/lead.yaml");
    a.moved("Lead");
    assert_eq!(a.mine()["problems"], json!(["client-globex would still have Lead afterwards, as main changed there since your branch began: press Update my branch, then publish again"]));
    a.update();
    a.priya.ok("/api/structure/settle", json!({ "name": "Lead", "take": "mine" }));
    a.publishes();
    assert_eq!((a.holds("client-globex", "priya-1").as_str(), a.holds("acme-internal", "asked for a price").lines().count()), ("", 1));
    a.server.stop().unwrap();
}

/// Priya adds the first word of client-globex's glossary and moves it out, and Sam publishes a word there: her file is
/// gone and Sam's is new, and Update my branch asked her to open it and save it. There is nothing to ask.
#[test]
fn the_first_word_was_hers_and_a_colleague_adds_one() {
    if !has_git() {
        return;
    }
    let a = acme("first-word-hers", &[MEETING], &[("glossary.yaml", "# Business words\nterms: []\n")]);
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_term", "term": "lead", "means": "Order", "description": "Hers alone." }));
    a.priya.ok("/s/client-globex/api/structure/move", moves("term", "lead"));
    a.sam_publishes("client-globex", json!({ "op": "add_term", "term": "brief", "means": "Order", "description": "What they ask for." }));
    a.update();
    a.publishes();
    let there = |s: &str| ["Hers alone", "What they ask for"].map(|x| a.holds(s, x).lines().count());
    assert_eq!((there("client-globex"), there("acme-internal")), ([0, 1], [1, 0]));
    a.server.stop().unwrap();
}
