//! Changing a workspace's spaces on your branch (specs/2026-12-18-changing-spaces-on-your-branch.md), over HTTP.
//!
//! The made-up agency acme serves one folder of spaces, each with its own history. Dana owns the server; Priya and
//! Lee open every space as Editors; Sam edits `client-globex` only; Kit reads every space; Mo reads
//! `client-northwind` only. Priya splits `client-globex` into itself (renamed "Globex US") and a new `globex-eu`
//! over a week, while Sam keeps editing `client-globex` on main.
#![cfg(feature = "serve")]

use lorefile::{Access, Event, Role, ServeOptions, Server, Team};
use std::sync::{Arc, Mutex};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const LOGIN: &str = "structure-login-0123456789abcdefghijklmnopq";
const AGENT: &str = "structure-agent-0123456789abcdefghijklmnopq";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A file at a commit, or on a branch (`drafts/priya:types/order.yaml`); empty when there is none.
fn show(dir: &Path, what: &str) -> String {
    git(dir, &["show", what])
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn space(top: &Path, id: &str, files: &[(&str, &str)]) {
    put(top, &format!("{}/ontology.yaml", id), &format!("name: {}\nformat: 5\ndescription: The {} space.\n", id, id));
    for (rel, text) in files {
        put(top, &format!("{}/{}", id, rel), text);
    }
    let d = top.join(id);
    git(&d, &["init", "-q", "-b", "main"]);
    fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "first"]);
}

const ORDER: &str = "entity: Order\ndescription: One order a shopper placed.\nproperties:\n  order_id: { type: string, key: true, description: The shop's order number. }\n  total: { type: number, unit: EUR, description: What it came to. }\n";
const REGION: &str = "entity: Region\ndescription: Where an order ships.\nproperties:\n  region_id: { type: string, key: true, description: Its code. }\n";
const REFUND: &str = "entity: Refund\ndescription: Money given back for an order.\nproperties:\n  refund_id: { type: string, key: true, description: Its id. }\n  order_id: { type: string, description: The order it gives back for. }\nrelationships:\n  refund_of: { to: Order, cardinality: many-to-one, via: order_id, description: The order it refunds. }\n";
const CAMPAIGN: &str = "entity: Campaign\ndescription: One paid push for Globex.\nproperties:\n  campaign_id: { type: string, key: true, description: Its id. }\n  order_id: { type: string, description: The order it led to. }\nrelationships:\n  drove: { to: Order, cardinality: one-to-many, via: order_id, description: The orders it brought. }\n";
const CUSTOMER: &str = "entity: Customer\ndescription: A shopper with an account.\nproperties:\n  customer_id: { type: string, key: true, description: Their account number. }\n  country: { type: string, description: Where they live. }\n";

/// acme: `client-globex` (Order, Region, Refund, Campaign → Order, Customer, two words), `client-northwind`, whose
/// guardrail names Globex's Order by reference, and `acme-base`.
fn acme(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-structure-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    fs::create_dir_all(&top).unwrap();
    space(&top, "client-globex", &[
        ("types/order.yaml", ORDER),
        ("types/region.yaml", REGION),
        ("types/refund.yaml", REFUND),
        ("types/campaign.yaml", CAMPAIGN),
        ("types/customer.yaml", CUSTOMER),
        ("glossary.yaml", "terms:\n  - term: Globex week\n    means: Campaign\n    description: Monday to Sunday, in Globex's own time zone.\n"),
    ]);
    space(&top, "client-northwind", &[
        ("types/herd.yaml", "entity: Herd\ndescription: A shelf of toys.\nproperties:\n  herd_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shelf.yaml", "entity: Shelf\ndescription: Where a herd stands.\nproperties:\n  shelf_id: { type: string, key: true, description: Its id. }\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: NW-3\n    name: Globex keeps its orders\n    applies_to: Herd\n    rule: defined(\"client-globex:entity:Order\")\n    severity: warn\n    rationale: Northwind reads Globex's orders.\n"),
    ]);
    space(&top, "acme-base", &[("glossary.yaml", "terms:\n  - term: ROAS\n    means: Revenue\n    description: Return on ad spend.\n")]);
    Folder(top)
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or(Json::String(self.body.clone()))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
    }
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\nHost: 127.0.0.1:{}\r\n", method, path, body.len(), addr.port());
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
    Resp { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, body: String::from_utf8_lossy(&whole).into_owned() }
}

#[derive(Clone)]
struct Browser {
    addr: SocketAddr,
    headers: Vec<(String, String)>,
}

impl Browser {
    fn open(addr: SocketAddr, token: &str) -> Browser {
        let r = http(addr, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(r.status, 303, "{}", r.head);
        let cookie = r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string();
        Browser { addr, headers: vec![("Cookie".into(), cookie)] }
    }

    fn owner(server: &Server) -> Browser {
        let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
        let r = http(server.addr(), "GET", &path, &[], "");
        assert_eq!(r.status, 303, "{}", r.head);
        let cookie = r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string();
        Browser { addr: server.addr(), headers: vec![("Cookie".into(), cookie), ("X-Lorefile-Me".into(), "Dana".into())] }
    }

    fn send(&self, method: &str, path: &str, body: Option<&Json>) -> Resp {
        let mut h: Vec<(&str, &str)> = self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default())
    }

    fn get(&self, path: &str) -> Json {
        let r = self.send("GET", path, None);
        assert_eq!(r.status, 200, "GET {}: {}", path, r.body);
        r.json()
    }

    fn post(&self, path: &str, body: Json) -> (u16, Json) {
        let r = self.send("POST", path, Some(&body));
        (r.status, r.json())
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.post(path, body);
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    fn spaces(&self) -> Vec<String> {
        self.get("/api/spaces")["spaces"].as_array().unwrap().iter().filter(|s| !s["builtin"].as_bool().unwrap_or(false)).map(|s| s["id"].as_str().unwrap().to_string()).collect()
    }
}

fn names(list: &[(&str, &str)]) -> Json {
    Json::Array(list.iter().map(|(k, n)| json!({ "kind": k, "name": n })).collect())
}

struct Acme {
    f: Folder,
    server: Server,
    dana: Browser,
    priya: Browser,
    lee: Browser,
    sam: Browser,
    kit: Browser,
    mo: Browser,
    links: Vec<String>,
}

fn start(tag: &str, review: bool) -> Acme {
    start_with(tag, review, None)
}

/// `start`, with the server's events told to `events`.
fn start_with(tag: &str, review: bool, events: Option<Arc<Mutex<Vec<Event>>>>) -> Acme {
    start_in(acme(tag), review, events)
}

/// `start`, on a folder made already.
fn start_in(f: Folder, review: bool, events: Option<Arc<Mutex<Vec<Event>>>>) -> Acme {
    let team = Team::open(&f.0).unwrap();
    let priya = team.add_with("Priya", &Access::every(Role::Editor)).unwrap();
    let lee = team.add_with("Lee", &Access::every(Role::Editor)).unwrap();
    let sam = team.add_with("Sam", &Access::only([("client-globex", Role::Editor)])).unwrap();
    let kit = team.add_with("Kit", &Access::every(Role::Reader)).unwrap();
    let mo = team.add_with("Mo", &Access::only([("client-northwind", Role::Reader)])).unwrap();
    let mut options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).require_review(review);
    if let Some(got) = events {
        options = options.on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())));
    }
    let server = Server::start(&f.0, &options).unwrap();
    let addr = server.addr();
    let dana = Browser::owner(&server);
    let links = vec![priya.clone(), lee.clone(), sam.clone(), kit.clone(), mo.clone()];
    Acme { dana, priya: Browser::open(addr, &priya), lee: Browser::open(addr, &lee), sam: Browser::open(addr, &sam), kit: Browser::open(addr, &kit), mo: Browser::open(addr, &mo), f, server, links }
}

/// Sam edits on his branch in client-globex and publishes it: a change on main.
fn sam_publishes(a: &Acme, op: Json) {
    a.sam.ok("/s/client-globex/api/patch", op);
    a.sam.ok("/s/client-globex/api/draft/publish", json!({}));
}

/// The workspace's records of branches' structure: `.lorefile/workspace-branch-*.json`, `workspace-publishing.json`,
/// `workspace-suggested-*.json`.
fn records(top: &Path) -> Vec<String> {
    fs::read_dir(top.join(".lorefile")).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| ["workspace-branch-", "workspace-publishing", "workspace-suggested-"].iter().any(|p| n.starts_with(p))).collect()).unwrap_or_default()
}

#[test]
fn priyas_week_end_to_end() {
    if !has_git() {
        return;
    }
    let a = start("week", false);
    let (globex, eu, northwind) = (a.f.0.join("client-globex"), a.f.0.join("globex-eu"), a.f.0.join("client-northwind"));

    // Mon: a new space on Priya's branch, opened by Mo once it is live
    let made = a.priya.ok("/api/structure/space", json!({ "name": "globex-eu", "open": [{ "name": "Mo", "role": "reader" }] }));
    assert!(made["summary"].as_str().unwrap().contains("globex-eu"), "{}", made);
    assert!(a.priya.spaces().contains(&"globex-eu".to_string()), "Priya sees her new space");
    assert!(a.dana.spaces().contains(&"globex-eu".to_string()), "the workspace's owner sees it");
    assert!(a.lee.spaces().contains(&"globex-eu".to_string()), "Lee could accept Priya's branch, so he sees it");
    assert!(!a.kit.spaces().contains(&"globex-eu".to_string()), "Kit reads every space and couldn't accept: it isn't there for him");
    assert!(!a.sam.spaces().contains(&"globex-eu".to_string()));
    assert_eq!(a.kit.send("GET", "/s/globex-eu/api/summary", None).status, 404, "a space on somebody's branch answers as one that isn't there");

    // Mon: the split's moves. Campaign (staying) links to Order, so Order leaves a retired stub; Northwind's rule
    // that names Globex's Order is pointed at its new home
    let moved = a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "globex-eu", "names": names(&[("entity", "Order"), ("entity", "Region"), ("entity", "Refund")]) }));
    assert_eq!((moved["moved"].as_u64(), moved["stubs"].as_u64(), moved["pointed"].as_u64()), (Some(3), Some(1), Some(1)), "{}", moved);
    assert!(show(&eu, "drafts/priya:types/order.yaml").contains("entity: Order"), "Order is in globex-eu on Priya's branch");
    assert!(show(&eu, "main:types/order.yaml").is_empty(), "and not on its main");
    let stub = show(&globex, "drafts/priya:types/order.yaml");
    // Sam opens client-globex and not globex-eu: the stub doesn't name it to him (security review, S6)
    assert!(stub.contains("retired:") && !stub.contains("globex-eu") && stub.contains("Moved to another space."), "{}", stub);
    assert!(show(&globex, "drafts/priya:types/region.yaml").is_empty(), "Region left with nothing naming it: no stub");
    assert!(show(&globex, "main:types/region.yaml").contains("Region"), "main is as it was");
    assert!(show(&northwind, "drafts/priya:constraints/rules.yaml").contains("globex-eu:entity:Order"));
    // a move keeps its identity: one id, a commit on each side naming it
    let id = moved["move"].as_str().unwrap();
    assert!(git(&eu, &["log", "-1", "--format=%B", "drafts/priya"]).contains(&format!("Lorefile-Move: {}", id)));
    assert!(git(&globex, &["log", "-1", "--format=%B", "drafts/priya"]).contains(&format!("Lorefile-Move: {}", id)));

    // Tue: Sam changes Order on main, and adds a word
    sam_publishes(&a, json!({ "op": "set_type_description", "type": "Order", "text": "One order a shopper placed, returns included." }));
    sam_publishes(&a, json!({ "op": "add_term", "term": "Coupon", "means": "Campaign", "description": "A code for money off." }));
    assert!(show(&globex, "main:types/order.yaml").contains("returns included"));

    // Wed: Update my branch follows Order and names what's new in the split space
    let up = a.priya.ok("/api/structure/update", json!({}));
    let said = up["summary"].as_str().unwrap();
    assert!(said.contains("followed it to globex-eu"), "{}", said);
    assert!(said.contains("1 new thing in client-globex since you started: Coupon. Move any?"), "{}", said);
    assert!(show(&eu, "drafts/priya:types/order.yaml").contains("returns included"), "Sam's change followed Order to its new home");
    let stub = show(&globex, "drafts/priya:types/order.yaml");
    assert!(stub.contains("retired:") && stub.contains("Moved to another space."), "the stub stays: {}", stub);

    // Wed: the rename, an edit of the manifest's name on her branch
    a.priya.ok("/s/client-globex/api/edit", json!({ "file": "ontology.yaml", "content": "name: Globex US\nformat: 5\ndescription: The client-globex space.\n" }));
    // the per-space Publish is refused: the branch changes spaces, and publishes as one
    let (s, j) = a.priya.post("/s/client-globex/api/draft/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("publish it as one"), "{}", j);

    // Thu: Ask for review; one card in Lee's Needs you
    a.priya.ok("/api/structure/ask", json!({ "says": "Globex EU has its own rules now." }));
    let lee = a.lee.get("/api/structure");
    let card = &lee["asked_of_me"][0];
    let headline = card["headline"].as_str().unwrap();
    assert_eq!(headline, "Priya: new space globex-eu, 3 definitions moved from client-globex, client-globex renamed Globex US", "{}", card);
    assert_eq!(card["may_accept"].as_bool(), Some(true));
    assert!(card["problems"].as_array().unwrap().is_empty(), "{}", card);
    assert!(a.kit.get("/api/structure")["asked_of_me"].as_array().unwrap().is_empty(), "Kit can't accept it, so it isn't asked of him");

    // Fri: Lee accepts; five steps at most, each one space's save
    let done = a.lee.ok("/api/structure/accept", json!({ "draft": "priya" }));
    assert!(done["summary"].as_str().unwrap().starts_with("Published Priya's branch"), "{}", done);
    assert!(show(&eu, "main:types/order.yaml").contains("returns included"), "Order is live in globex-eu, Sam's change in it");
    assert!(show(&eu, "main:types/refund.yaml").contains("refund_of"), "Refund came with its link to Order");
    assert!(show(&globex, "main:types/order.yaml").contains("Moved to another space."), "a retired stub stays in client-globex");
    assert!(show(&globex, "main:types/region.yaml").is_empty(), "Region is in one place only");
    assert!(show(&globex, "main:types/campaign.yaml").contains("drove"), "Campaign still links to Order (the stub)");
    assert!(show(&globex, "main:ontology.yaml").contains("name: Globex US"));
    assert!(show(&globex, "main:glossary.yaml").contains("Coupon"), "the new thing stayed where it was");
    assert!(show(&northwind, "main:constraints/rules.yaml").contains("globex-eu:entity:Order"));
    for d in [&globex, &eu, &northwind] {
        assert_eq!(git(d, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the folder never left main");
        assert!(git(d, &["branch", "--list", "drafts/priya"]).is_empty(), "Priya's branch went from {}", d.display());
    }
    // live for everybody it opens for: Kit (every space), Mo (added on the draft); still not Sam
    assert!(a.kit.spaces().contains(&"globex-eu".to_string()));
    assert!(a.mo.spaces().contains(&"globex-eu".to_string()), "Mo got the role the draft gave him");
    assert!(!a.sam.spaces().contains(&"globex-eu".to_string()));
    assert!(records(&a.f.0).is_empty(), "the branch's record and the publish's are gone: {:?}", records(&a.f.0));
    let _ = a.links;
    a.server.stop().unwrap();
}

#[test]
fn an_interrupted_publish_is_finished_by_another_server() {
    if !has_git() {
        return;
    }
    let a = start("resume", false);
    let globex = a.f.0.join("client-globex");
    let eu = a.f.0.join("globex-eu");
    // Priya splits off Region and also describes Customer on her branch; Sam changes another line of Customer on main
    a.priya.ok("/s/client-globex/api/structure/split", json!({ "name": "globex-eu", "names": names(&[("entity", "Region")]) }));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "A shopper with an account, in any country." }));
    sam_publishes(&a, json!({ "op": "set_property_description", "type": "Customer", "property": "country", "text": "The country they ship to." }));
    // step 3 (taking Region out of client-globex) is refused: main changed customer.yaml since the branch began
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    let why = j["error"].as_str().unwrap();
    assert!(why.contains("Step 3 of 3") && why.contains("Update my branch"), "{}", why);
    assert_eq!((j["publishing"]["done"].as_u64(), j["publishing"]["steps"].as_u64()), (Some(2), Some(3)), "{}", j);
    // never in neither: Region is in globex-eu's main and still in client-globex's
    assert!(show(&eu, "main:types/region.yaml").contains("Region") && show(&globex, "main:types/region.yaml").contains("Region"));
    let Acme { f, server, links, .. } = a;
    server.stop().unwrap();

    // another server on the same folder finishes it
    let other = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let priya = Browser::open(other.addr(), &links[0]);
    let seen = priya.get("/api/structure");
    assert_eq!(seen["publishing"]["words"].as_str(), Some("Publishing Priya's branch… 2 of 3 steps"), "{}", seen);
    assert!(seen["publishing"]["stopped"].as_str().unwrap().contains("Step 3 of 3"));
    let up = priya.ok("/api/structure/update", json!({}));
    assert!(up["summary"].as_str().unwrap().contains("client-globex"), "{}", up);
    let done = priya.ok("/api/structure/finish", json!({}));
    assert!(done["summary"].as_str().unwrap().contains("3 steps"), "{}", done);
    assert!(show(&globex, "main:types/region.yaml").is_empty() && show(&eu, "main:types/region.yaml").contains("Region"), "Region is in one place");
    let customer = show(&globex, "main:types/customer.yaml");
    assert!(customer.contains("in any country") && customer.contains("ship to"), "both changes to Customer are on main: {}", customer);
    assert!(records(&f.0).is_empty(), "{:?}", records(&f.0));
    other.stop().unwrap();
}

#[test]
fn each_clash_is_named_and_settled() {
    if !has_git() {
        return;
    }
    let a = start("clash", false);
    let eu = a.f.0.join("globex-eu");
    // 1. main changed a moved definition the branch changed too
    a.priya.ok("/api/structure/space", json!({ "name": "globex-eu" }));
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "globex-eu", "names": names(&[("entity", "Region")]) }));
    a.priya.ok("/s/globex-eu/api/patch", json!({ "op": "set_type_description", "type": "Region", "text": "A sales region of Globex Europe." }));
    sam_publishes(&a, json!({ "op": "set_type_description", "type": "Region", "text": "Where an order ships, by country code." }));
    let up = a.priya.ok("/api/structure/update", json!({}));
    assert!(up["summary"].as_str().unwrap().contains("Region was changed on main in client-globex and on your branch in globex-eu: keep yours, or take main's"), "{}", up);
    let card = &a.priya.get("/api/structure")["mine"];
    assert_eq!(card["clashes"][0]["name"].as_str(), Some("Region"), "{}", card);
    assert!(card["clashes"][0]["main"].as_str().unwrap().contains("by country code") && card["clashes"][0]["mine"].as_str().unwrap().contains("Globex Europe"), "both sides shown");
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "a clash waits for a choice: {}", j);
    a.priya.ok("/api/structure/settle", json!({ "name": "Region", "take": "main" }));
    assert!(show(&eu, "drafts/priya:types/region.yaml").contains("by country code"));

    // 2. two branches move one definition: Lee's goes to globex-apac and is published first
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "globex-eu", "names": names(&[("entity", "Customer")]) }));
    a.lee.ok("/api/structure/space", json!({ "name": "globex-apac" }));
    a.lee.ok("/s/client-globex/api/structure/move", json!({ "to": "globex-apac", "names": names(&[("entity", "Customer")]) }));
    a.lee.ok("/api/structure/publish", json!({}));
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("Customer was taken out of client-globex on main") || j["error"].as_str().unwrap().contains("Customer was moved to globex-apac"), "the second to publish gets the clash: {}", j);
    // undoing her move of it clears the way
    let mine = a.priya.get("/api/structure")["mine"].clone();
    let customer_move = mine["moves"].as_array().unwrap().iter().find(|m| m["names"][0]["name"] == "Customer").unwrap()["id"].as_str().unwrap().to_string();
    a.priya.ok("/api/structure/undo", json!({ "move": customer_move }));
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(show(&eu, "main:types/region.yaml").contains("by country code"));

    // 3. a merge: same names wait for a choice, people are asked, a new thing on main moves too, the owner publishes
    let top = &a.f.0;
    space(top, "client-globex-eu", &[
        ("types/order.yaml", "entity: Order\ndescription: An order from the EU shop.\nproperties:\n  order_id: { type: string, key: true, description: The EU shop's number. }\n"),
        ("types/voucher.yaml", "entity: Voucher\ndescription: A gift voucher.\nproperties:\n  voucher_id: { type: string, key: true, description: Its code. }\n"),
    ]);
    Team::open(top).unwrap().add_with("Ana", &Access::only([("client-globex-eu", Role::Editor)])).unwrap();
    let said = a.priya.ok("/s/client-globex-eu/api/structure/merge", json!({ "into": "client-globex" }))["summary"].as_str().unwrap().to_string();
    assert!(said.contains("1 name in both wait") && said.contains("Ana opens client-globex-eu"), "{}", said);
    let (s, j) = a.dana.post("/api/structure/accept", json!({ "draft": "priya" }));
    assert_eq!(s, 409, "a choice and a question wait: {}", j);
    a.priya.ok("/s/client-globex-eu/api/structure/choose", json!({ "kind": "entity", "name": "Order", "choice": "both", "rename": "OrderEu" }));
    a.priya.ok("/s/client-globex-eu/api/structure/people", json!({ "add": true }));
    let globex = top.join("client-globex");
    assert!(show(&globex, "drafts/priya:types/order-eu.yaml").contains("entity: OrderEu"), "kept both, the merged one renamed");
    // Lee may not publish a merge (it archives a space): only the workspace's owner
    let (s, j) = a.lee.post("/api/structure/accept", json!({ "draft": "priya" }));
    assert_eq!(s, 409, "{}", j);
    a.dana.ok("/api/structure/accept", json!({ "draft": "priya" }));
    assert!(show(&globex, "main:types/voucher.yaml").contains("Voucher") && show(&globex, "main:types/order.yaml").contains("shopper"), "Voucher moved; client-globex kept its Order");
    let archived = fs::read_to_string(top.join(".lorefile/spaces.json")).unwrap_or_default();
    assert!(archived.contains("client-globex-eu"), "archived, never deleted: {}", archived);
    assert!(top.join("client-globex-eu/types/voucher.yaml").exists(), "its files are as they were");
    let team = Team::open(top).unwrap().list().unwrap();
    let ana = team.iter().find(|r| r.name == "Ana").unwrap();
    assert_eq!(ana.access.role_in("client-globex"), Some(Role::Editor), "the review said yes: Ana got her role in client-globex");
    a.server.stop().unwrap();
}

#[test]
fn a_move_needs_suggester_in_both_spaces_and_a_reader_is_refused() {
    if !has_git() {
        return;
    }
    let a = start("access", false);
    let globex = a.f.0.join("client-globex");
    let refs = |d: &Path| git(d, &["for-each-ref", "--format=%(refname)"]);
    let before = (refs(&globex), refs(&a.f.0.join("acme-base")));
    // Sam edits client-globex only: acme-base isn't there for him
    let (s, j) = a.sam.post("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert_eq!(s, 409, "{}", j);
    assert_eq!(j["error"].as_str(), Some("no space named 'acme-base'"), "a space he can't open answers as one that isn't there: {}", j);
    // Kit reads every space: somebody who may only read changes no space (security review, B3)
    let (s, j) = a.kit.post("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert_eq!(s, 403, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("You can read here, not change spaces"), "{}", j);
    // Mo reads client-northwind only and may not make a space
    let (s, j) = a.mo.post("/api/structure/space", json!({ "name": "mo-space" }));
    assert_eq!(s, 403, "{}", j);
    assert!(!a.f.0.join("mo-space").exists());
    assert_eq!((refs(&globex), refs(&a.f.0.join("acme-base"))), before, "nothing was written");
    assert!(records(&a.f.0).is_empty());
    // a move the target can't check is refused whole: Refund links to Order, which stays
    let (s, j) = a.priya.post("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Refund")]) }));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("In acme-base, after the move"), "{}", j);
    assert_eq!((refs(&globex), refs(&a.f.0.join("acme-base"))), before, "nothing was written");
    a.server.stop().unwrap();
}

#[test]
fn with_require_review_nobody_publishes_their_own() {
    if !has_git() {
        return;
    }
    let a = start("review", true);
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("requires a review"), "{}", j);
    assert_eq!(a.priya.get("/api/structure")["mine"]["button"].as_str(), Some("Ask for review"));
    let (s, _) = a.priya.post("/api/structure/accept", json!({ "draft": "priya" }));
    assert_eq!(s, 409, "nobody accepts their own branch");
    a.priya.ok("/api/structure/ask", json!({}));
    a.lee.ok("/api/structure/accept", json!({ "draft": "priya" }));
    assert!(show(&a.f.0.join("acme-base"), "main:types/region.yaml").contains("Region"));
    assert!(show(&a.f.0.join("client-globex"), "main:types/region.yaml").is_empty());
    a.server.stop().unwrap();
}

#[test]
fn an_ai_suggests_a_split_and_a_person_accepts_it_onto_their_branch() {
    if !has_git() {
        return;
    }
    let a = start("ai", false);
    let addr = a.server.addr();
    let call = |token: &str, args: Json| -> (String, bool) {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": args } });
        let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
        let j = r.json();
        (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r.body)).to_string(), j["result"]["isError"].as_bool().unwrap_or(false))
    };
    // the tool says the three ops
    let tools = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string()).json();
    let desc = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "propose_patch").unwrap()["description"].as_str().unwrap().to_string();
    assert!(desc.contains("split_space {new_space") && desc.contains("merge_space {into}") && desc.contains("move {names"), "{}", desc);
    // Priya's ChatGPT suggests a split: nothing changes
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    // one that can't go is said when it is sent, and nothing is kept (0.4.31): Refund links to Order, which stays
    let (text, err) = call(&token, json!({ "op": "split_space", "space": "client-globex", "new_space": "globex-refunds", "names": names(&[("entity", "Refund")]), "reason": "Refunds apart." }));
    assert!(err && text.starts_with("This split can't go as it is: In globex-refunds, after the move:") && text.contains("Order stays in client-globex") && text.ends_with("(nothing was kept)"), "{}", text);
    assert!(!a.f.0.join("globex-refunds").exists() && a.priya.get("/api/structure")["suggested"].as_array().unwrap().is_empty(), "nothing made, nothing kept");
    // a new space's name that is taken is said too
    let (text, err) = call(&token, json!({ "op": "split_space", "space": "client-globex", "new_space": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert!(err && text.contains("`acme-base` can't be the new space's name: pick another") && !text.contains("Send the split again"), "{}", text);
    let (text, err) = call(&token, json!({ "op": "split_space", "space": "client-globex", "new_space": "globex-eu", "names": names(&[("entity", "Region")]), "reason": "Europe has its own regions." }));
    assert!(!err && text.contains("It waits for Priya on the page; nothing changed"), "{}", text);
    assert!(!a.f.0.join("globex-eu").exists(), "no space is made until a person accepts");
    assert!(git(&a.f.0.join("client-globex"), &["branch", "--list"]).lines().count() == 1, "no branch either");
    // Kit's AI may only read client-globex
    let kits = a.kit.post("/api/tokens", json!({ "app": "Claude", "level": "propose" })).1;
    if let Some(t) = kits["made"]["token"].as_str() {
        let (text, err) = call(t, json!({ "op": "move", "space": "client-globex", "to": "acme-base", "names": names(&[("entity", "Region")]) }));
        assert!(err, "a Reader's AI suggests nothing: {}", text);
    }
    // Priya sees it, and accepting it is when the space is made, on her branch
    let waiting = a.priya.get("/api/structure")["suggested"].clone();
    let id = waiting[0]["id"].as_str().unwrap_or_else(|| panic!("{}", waiting)).to_string();
    a.priya.ok("/api/structure/suggested/accept", json!({ "id": id }));
    assert!(a.f.0.join("globex-eu").exists());
    assert!(show(&a.f.0.join("globex-eu"), "drafts/priya:types/region.yaml").contains("Region"));
    assert!(a.priya.get("/api/structure")["suggested"].as_array().unwrap().is_empty());
    a.server.stop().unwrap();
}

/// 0.4.31, Look first: what an AI's suggested split would do, before Accept, with nothing written; the same moves
/// Accept then makes; and one that can no longer go says why and what it needs, and Accept is off.
#[test]
fn look_first_shows_what_an_ai_s_split_would_do_and_writes_nothing() {
    if !has_git() {
        return;
    }
    let a = start("look", false);
    let addr = a.server.addr();
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "split_space", "space": "client-globex", "new_space": "globex-eu", "names": names(&[("entity", "Region")]), "reason": "Europe has its own regions." } } });
    let sent = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json();
    assert!(sent["result"]["isError"] != true, "{}", sent);
    let id = a.priya.get("/api/structure")["suggested"][0]["id"].as_str().unwrap().to_string();
    let look = a.priya.ok("/api/structure/suggested/look", json!({ "id": id }));
    assert_eq!((look["ok"].as_bool(), look["op"].as_str(), look["id"].as_str()), (Some(true), Some("split_space"), Some(id.as_str())), "{}", look);
    let spaces = look["spaces"].as_array().unwrap();
    assert_eq!((spaces[0]["id"].as_str(), spaces[0]["before"]["entities"].as_u64(), spaces[0]["after"]["entities"].as_u64()), (Some("client-globex"), Some(5), Some(4)), "{}", look);
    assert_eq!((spaces[1]["id"].as_str(), spaces[1]["new"].as_bool(), spaces[1]["before"]["entities"].as_u64(), spaces[1]["after"]["entities"].as_u64()), (Some("globex-eu"), Some(true), Some(0), Some(1)), "{}", look);
    assert!(spaces[1]["entities"].as_array().unwrap().iter().any(|e| e["name"] == "Region" && e["mark"] == "in"), "{}", look);
    assert!(spaces[0]["entities"].as_array().unwrap().iter().any(|e| e["name"] == "Region" && e["mark"] == "out"), "{}", look);
    assert_eq!(look["moves"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect::<Vec<_>>(), vec!["Region"], "{}", look);
    assert!(look["opens"].as_str().unwrap().starts_with("globex-eu opens for you"), "{}", look);
    // nothing written: no space, no branch, no record, and the suggestion still waits
    assert!(!a.f.0.join("globex-eu").exists());
    assert_eq!(git(&a.f.0.join("client-globex"), &["branch", "--list"]).lines().count(), 1);
    let now = a.priya.get("/api/structure");
    assert!(now["mine"].is_null() && now["suggested"].as_array().unwrap().len() == 1, "{}", now);
    // someone it isn't for, or an id that isn't there: none waiting
    let (s, j) = a.lee.post("/api/structure/suggested/look", json!({ "id": "ai-nothing" }));
    assert_eq!(s, 404, "{}", j);
    // Region comes to link to Customer, which stays: the split can't go as it is now, and says what it needs
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_relationship", "type": "Region", "name": "home_of", "to": "Customer", "cardinality": "one-to-many", "description": "The shoppers who live there." }));
    let stuck = a.priya.ok("/api/structure/suggested/look", json!({ "id": id }));
    assert_eq!(stuck["ok"], false, "{}", stuck);
    assert!(stuck["problem"].as_str().unwrap().contains("Customer stays in client-globex") && stuck["needs"].as_array().unwrap().iter().any(|n| n["name"] == "Customer"), "{}", stuck);
    assert!(!a.f.0.join("globex-eu").exists());
    a.server.stop().unwrap();
}

/// 0.4.31, three gaps a real split showed. A retired definition that stays and names one that leaves (`use:`) is
/// pointed at its new home, never left naming nothing (W163). A source that nothing left reads moves with what reads
/// it, its open question too; one that both still read is copied without its open question, which stays asked here.
/// And the split's new space says what it holds, with no empty area of its own.
#[test]
fn a_split_points_retired_names_moves_unread_sources_and_describes_its_space() {
    if !has_git() {
        return;
    }
    let a = start("gaps", false);
    let top = a.f.0.clone();
    space(&top, "c", &[
        ("types/spend.yaml", "entity: Spend\ndescription: Spend per day.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\nsource:\n  connection: globex_wh\n  table: spend\n"),
        ("types/old_spend.yaml", "entity: OldSpend\ndescription: What spend was called before.\nproperties:\n  old_id: { type: string, key: true, description: Its id. }\nretired: { since: 2026-11-01, use: Spend }\n"),
        ("types/revenue.yaml", "entity: Revenue\ndescription: Revenue per day.\nproperties:\n  revenue_id: { type: string, key: true, description: Its id. }\nsource:\n  connection: shared_wh\n  table: revenue\n"),
        ("types/invoice.yaml", "entity: Invoice\ndescription: An invoice of ours.\nproperties:\n  invoice_id: { type: string, key: true, description: Its id. }\nsource:\n  connection: shared_wh\n  table: invoices\n"),
        ("sources/globex.yaml", "sources:\n  - connection: globex_wh\n    kind: bigquery\n    description: The tables Globex sends.\n    decided:\n      - id: g-q\n        by: Space owner\n        statement: \"Which dataset holds the spend?\"\n        status: open\n"),
        ("sources/shared.yaml", "sources:\n  - connection: shared_wh\n    kind: bigquery\n    description: The warehouse both read.\n    decided:\n      - id: s-q\n        by: Space owner\n        statement: \"Who owns the shared warehouse?\"\n        status: open\n"),
    ]);
    // the preview says what is pointed and what is moved rather than copied
    let (_, pv) = a.priya.post("/s/c/api/structure/preview", json!({ "to": "acme-base", "names": names(&[("entity", "Spend"), ("entity", "Revenue")]) }));
    assert_eq!(pv["ok"], true, "{}", pv);
    assert!(pv["pointed"].as_array().unwrap().iter().any(|p| p.as_str().unwrap().contains("OldSpend") && p.as_str().unwrap().contains("acme-base:entity:Spend")), "{}", pv);
    assert_eq!(pv["moved_sources"], json!(["globex_wh"]), "{}", pv);
    assert_eq!(pv["copied"], json!(["shared_wh"]), "{}", pv);
    let done = a.priya.ok("/api/structure/split", json!({ "space": "c", "name": "globex-only", "names": names(&[("entity", "Spend"), ("entity", "Revenue")]), "description": "Globex's own tables and what they mean." }));
    assert!(done["summary"].as_str().unwrap().contains("the source globex_wh is moved to globex-only with it, since nothing left in c reads it"), "{}", done);
    let (c, g) = (top.join("c"), top.join("globex-only"));
    // the retired name points at the new home
    let old = show(&c, "drafts/priya:types/old_spend.yaml");
    assert!(old.contains("globex-only:entity:Spend") && !old.contains("use: Spend"), "{}", old);
    // the source nothing left reads moved, with its open question
    assert!(show(&c, "drafts/priya:sources/globex.yaml").is_empty(), "globex_wh left c");
    let g_sources = git(&g, &["grep", "-h", "-e", "globex_wh", "-e", "Which dataset", "drafts/priya", "--", "sources"]);
    assert!(g_sources.contains("globex_wh") && g_sources.contains("Which dataset holds the spend?"), "{}", g_sources);
    // the one both read: copied without its open question, which stays asked in c
    let shared_g = git(&g, &["grep", "-h", "-e", "shared_wh", "-e", "Who owns", "drafts/priya", "--", "sources"]);
    assert!(shared_g.contains("shared_wh") && !shared_g.contains("Who owns the shared warehouse?"), "{}", shared_g);
    assert!(show(&c, "drafts/priya:sources/shared.yaml").contains("Who owns the shared warehouse?"));
    // the new space says what it holds, and has no empty area of its own
    let manifest = show(&g, "main:ontology.yaml");
    assert!(manifest.contains("Globex's own tables and what they mean.") && !manifest.contains("not written here yet") && !manifest.contains("name: Core"), "{}", manifest);
    a.server.stop().unwrap();
}

/// 0.4.31, the space switcher: the workspace's name heads its spaces, a space that builds on another says so, the
/// owner alone reads which is internal, and what waits in each space for this person is counted on request only.
#[test]
fn the_switcher_shows_the_workspace_what_builds_on_what_and_what_waits() {
    if !has_git() {
        return;
    }
    let a = start("switcher", false);
    let top = a.f.0.clone();
    space(&top, "globex-eu", &[("ontology.yaml", "name: globex-eu\nformat: 5\ndescription: Globex in Europe.\nuses:\n  - { space: acme-base }\n"), ("types/depot.yaml", "entity: Depot\ndescription: A Globex depot.\nproperties:\n  depot_id: { type: string, key: true, description: Its id. }\n")]);
    lorefile::Workspace::open(&top).unwrap().set_internal("acme-base", true, "Dana").unwrap();
    // the server finds the space made on disk since it started when a change of structure looks
    let _ = a.priya.post("/api/structure/preview", json!({ "space": "globex-eu", "to": "acme-base", "names": [] }));
    // a save on Priya's branch in client-globex
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "A shopper with an account, anywhere." }));
    let spaces = |b: &Browser| -> Json { b.get("/api/spaces") };
    let row = |j: &Json, id: &str| -> Json { j["spaces"].as_array().unwrap().iter().find(|s| s["id"] == id).cloned().unwrap_or(Json::Null) };
    let owner = spaces(&a.dana);
    assert!(owner["workspace"].as_str().is_some_and(|w| !w.is_empty()), "{}", owner);
    assert_eq!(row(&owner, "globex-eu")["builds_on"], json!(["acme-base"]), "{}", owner);
    assert_eq!(row(&owner, "acme-base")["internal"], true, "the owner reads which is internal: {}", owner);
    let priya = spaces(&a.priya);
    assert!(row(&priya, "acme-base").get("internal").is_none(), "nobody else does: {}", priya);
    // what waits, on request: one save to publish in client-globex, for Priya only
    let pending = a.priya.get("/api/spaces/pending");
    let p = |j: &Json, id: &str| -> Json { j["spaces"].as_array().unwrap().iter().find(|s| s["id"] == id).cloned().unwrap_or(Json::Null) };
    assert_eq!(p(&pending, "client-globex")["to_publish"], 1, "{}", pending);
    assert!(p(&pending, "acme-base").get("to_publish").is_none() && pending["more"] == 0, "{}", pending);
    assert!(p(&a.lee.get("/api/spaces/pending"), "client-globex").get("to_publish").is_none(), "Lee has no save there");
    // a Reader is told no publish or suggestion counts, and only the spaces they open
    let kit = a.kit.get("/api/spaces/pending");
    assert!(kit["spaces"].as_array().unwrap().iter().all(|s| s.get("to_publish").is_none() && s.get("suggestions").is_none()), "{}", kit);
    let mo = a.mo.get("/api/spaces/pending");
    assert!(mo["spaces"].as_array().unwrap().iter().all(|s| s["id"] == "client-northwind"), "{}", mo);
    // someone who opens globex-eu but not acme-base is told no base (0.4.31 reviews)
    let ana = Team::open(&top).unwrap().add_with("Ana", &Access::only([("globex-eu", Role::Editor)])).unwrap();
    let ana = Browser::open(a.server.addr(), &ana);
    let hers = spaces(&ana);
    assert_eq!(row(&hers, "globex-eu")["builds_on"], json!([]), "{}", hers);
    // never fetched on a page load: the page asks only when the switcher is pointed at or focused
    let page = include_str!("../src/ui/index.html");
    assert!(page.contains("onmouseenter=\"spacesPending()\" onfocus=\"spacesPending()\"") && page.matches("/api/spaces/pending").count() == 1, "the page fetches the counts in one place");
    a.server.stop().unwrap();
}

/// The 0.4.31 reviews: a retired name in a file kept in private/ is never written by a move (that file never leaves the
/// computer), nor pointed at a new home that someone who opens the old one can't open (Sam opens client-globex only).
/// Look first on a merge lists each entity once. A split's check names a private entity `(private)` to an AI that may
/// not read it. And the switcher names no base a person can't open.
#[test]
fn moves_keep_private_files_and_hidden_homes_unnamed() {
    if !has_git() {
        return;
    }
    let a = start("reviews", false);
    let top = a.f.0.clone();
    let globex = top.join("client-globex");
    // a retired name in private/ and one in a plain file, both pointing at Region
    put(&globex, "private/types/old_private_region.yaml", "entity: OldPrivateRegion\ndescription: Kept here only.\nproperties:\n  r_id: { type: string, key: true, description: Its id. }\nretired: { since: 2026-11-01, use: Region }\n");
    put(&globex, "types/old_region.yaml", "entity: OldRegion\ndescription: What a region was called before.\nproperties:\n  r_id: { type: string, key: true, description: Its id. }\nretired: { since: 2026-11-01, use: Region }\n");
    git(&globex, &["add", "-A"]);
    git(&globex, &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-q", "-m", "retired names"]);
    // Region moves to client-northwind, which Sam (who opens client-globex) can't open
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "client-northwind", "names": names(&[("entity", "Region")]) }));
    let old = show(&globex, "drafts/priya:types/old_region.yaml");
    assert!(old.contains("use: Region") && !old.contains("client-northwind"), "the new home is not named to Sam: {}", old);
    let touched = git(&globex, &["show", "--stat", "--format=", "drafts/priya"]);
    assert!(!touched.contains("private/"), "no file in private/ is written: {}", touched);
    assert!(fs::read_to_string(globex.join("private/types/old_private_region.yaml")).unwrap().contains("use: Region"));
    // Look first on a merge: each entity once
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let addr = a.server.addr();
    let send = |args: Json| -> Json {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": args } });
        http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json()
    };
    let sent = send(json!({ "op": "merge_space", "space": "client-northwind", "into": "acme-base", "reason": "One space." }));
    assert!(sent["result"]["isError"] != true, "{}", sent);
    let id = a.priya.get("/api/structure")["suggested"].as_array().unwrap().iter().find(|s| s["op"] == "merge_space").unwrap()["id"].as_str().unwrap().to_string();
    let look = a.priya.ok("/api/structure/suggested/look", json!({ "id": id }));
    let from = look["spaces"].as_array().unwrap().iter().find(|s| s["id"] == "client-northwind").cloned().unwrap();
    let listed: Vec<&str> = from["entities"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    let mut once = listed.clone();
    once.sort();
    once.dedup();
    assert_eq!(listed.len(), once.len(), "{}", look);
    // a split's check, to an AI that may not read private definitions, names a private entity `(private)`
    space(&top, "d", &[("types/visible.yaml", "entity: Visible\ndescription: Shown.\nproperties:\n  v_id: { type: string, key: true, description: Its id. }\n  h_id: { type: string, description: Its hidden one. }\nrelationships:\n  of_hidden: { to: Hidden, cardinality: many-to-one, via: h_id, description: The hidden one. }\n"), ("types/other.yaml", "entity: Other\ndescription: Stays.\nproperties:\n  o_id: { type: string, key: true, description: Its id. }\n"), ("private/types/hidden.yaml", "entity: Hidden\ndescription: Not shown.\nproperties:\n  h_id: { type: string, key: true, description: Its id. }\n")]);
    let _ = a.priya.post("/api/structure/preview", json!({ "space": "d", "to": "acme-base", "names": [] }));
    let refused = send(json!({ "op": "split_space", "space": "d", "new_space": "d-two", "names": names(&[("entity", "Visible")]) }));
    let said = refused["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(said.starts_with("This split can't go as it is") && !said.contains("Hidden"), "{}", said);
    a.server.stop().unwrap();
}

#[test]
fn a_space_that_gains_and_loses_on_one_branch_publishes_what_comes_in_before_what_leaves() {
    if !has_git() {
        return;
    }
    let got = Arc::new(Mutex::new(Vec::new()));
    let a = start_with("swap", false, Some(Arc::clone(&got)));
    let (globex, base) = (a.f.0.join("client-globex"), a.f.0.join("acme-base"));
    // Supplier lives in acme-base on main
    a.dana.ok("/s/acme-base/api/create", json!({ "kind": "type", "name": "Supplier", "content": "entity: Supplier\ndescription: A company that sells to Globex.\nproperties:\n  supplier_id: { type: string, key: true, description: Its number. }\n" }));
    a.dana.ok("/s/acme-base/api/draft/publish", json!({}));
    // the preview sheet: Refund can't go alone (it links to Order, which stays); Region can
    let (_, alone) = a.priya.post("/s/client-globex/api/structure/preview", json!({ "to": "acme-base", "names": names(&[("entity", "Refund")]) }));
    assert!(alone["ok"] == false && alone["needs"].as_array().unwrap().iter().any(|n| n["name"] == "Order"), "{}", alone);
    let (_, fine) = a.priya.post("/s/client-globex/api/structure/preview", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert!(fine["ok"] == true && fine["moves"][0]["name"] == "Region", "{}", fine);
    assert!(show(&base, "drafts/priya:types/region.yaml").is_empty(), "a preview writes nothing");
    // one branch: Region client-globex → acme-base, Supplier acme-base → client-globex
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    a.priya.ok("/s/acme-base/api/structure/move", json!({ "to": "client-globex", "names": names(&[("entity", "Supplier")]) }));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "A shopper with an account, anywhere." }));
    // the card: other saves per space, and what the spaces hold after
    let card = a.priya.get("/api/structure")["mine"].clone();
    assert_eq!(card["other_saves_words"].as_str(), Some("acme-base: 0 · client-globex: 1"), "in Publish's order: {}", card);
    assert!(card["after_words"].as_str().unwrap().starts_with("0 errors"), "{}", card);
    let done = a.priya.ok("/api/structure/publish", json!({}));
    assert!(done["summary"].as_str().unwrap().contains("4 steps"), "add to both, then remove from both: {}", done);
    assert!(show(&base, "main:types/region.yaml").contains("Region") && show(&globex, "main:types/region.yaml").is_empty());
    assert!(show(&globex, "main:types/supplier.yaml").contains("Supplier") && show(&base, "main:types/supplier.yaml").is_empty());
    assert!(show(&globex, "main:types/customer.yaml").contains("anywhere"), "the other save went with it");
    // one event of its own, beside each space's
    let events = got.lock().unwrap();
    let e = events.iter().find(|e| e.kind() == "structure_published").unwrap_or_else(|| panic!("{:?}", events.iter().map(|e| e.kind()).collect::<Vec<_>>()));
    let j = serde_json::to_value(e).unwrap();
    assert_eq!(j["moved"], json!(["entity Region: client-globex → acme-base", "entity Supplier: acme-base → client-globex"]), "{}", j);
    assert!(j["said"].as_str().unwrap().starts_with("Priya: 1 definition moved from client-globex, 1 definition moved from acme-base"), "{}", j);
    assert!(events.iter().any(|e| e.kind() == "space_changed"));
    drop(events);
    a.server.stop().unwrap();
}

#[test]
fn a_new_space_on_a_branch_may_start_from_a_template() {
    if !has_git() {
        return;
    }
    let a = start("template", false);
    a.priya.ok("/api/structure/space", json!({ "name": "globex-saas", "from": "template:saas" }));
    let d = a.f.0.join("globex-saas");
    let on_branch = git(&d, &["ls-tree", "-r", "--name-only", "drafts/priya"]);
    let on_main = git(&d, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(on_branch.lines().count() > on_main.lines().count() + 3, "the template is on Priya's branch: {}", on_branch);
    assert!(on_main.lines().count() <= 3, "main is blank until Publish: {}", on_main);
    assert!(!a.kit.spaces().contains(&"globex-saas".to_string()));
    a.priya.ok("/api/structure/publish", json!({}));
    let published = git(&d, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(on_branch.lines().all(|f| published.lines().any(|g| g == f)), "published whole: {}", published);
    assert!(a.kit.spaces().contains(&"globex-saas".to_string()));
    a.server.stop().unwrap();
}

#[test]
fn a_merge_choice_can_be_changed_before_publish() {
    if !has_git() {
        return;
    }
    let a = start("choice", false);
    let top = &a.f.0;
    space(top, "client-globex-eu", &[("types/order.yaml", "entity: Order\ndescription: An order from the EU shop.\nproperties:\n  order_id: { type: string, key: true, description: The EU shop's number. }\n")]);
    let globex = top.join("client-globex");
    a.priya.ok("/s/client-globex-eu/api/structure/merge", json!({ "into": "client-globex" }));
    let choose = |c: &str, rename: Option<&str>| a.priya.ok("/s/client-globex-eu/api/structure/choose", json!({ "kind": "entity", "name": "Order", "choice": c, "rename": rename }));
    choose("both", Some("OrderEu"));
    assert!(show(&globex, "drafts/priya:types/order-eu.yaml").contains("entity: OrderEu"));
    choose("take", None);
    assert!(show(&globex, "drafts/priya:types/order-eu.yaml").is_empty(), "the earlier choice's move went back out");
    assert!(show(&globex, "drafts/priya:types/order.yaml").contains("EU shop"), "theirs replaces it on the branch");
    choose("keep", None);
    assert!(!show(&globex, "drafts/priya:types/order.yaml").contains("EU shop"), "keep: client-globex's own again");
    let card = a.priya.get("/api/structure")["mine"].clone();
    assert_eq!(card["merges"][0]["same"][0]["choice"].as_str(), Some("keep"), "{}", card);
    a.dana.ok("/api/structure/accept", json!({ "draft": "priya" }));
    assert!(show(&globex, "main:types/order.yaml").contains("shopper") && show(&globex, "main:types/order-eu.yaml").is_empty());
    a.server.stop().unwrap();
}

/// The command line does what the page and `/mcp` do, on the folder: a new space on Priya's branch, a move, a split, a
/// merge, Update, the card, and one Publish.
#[cfg(feature = "cli")]
#[test]
fn the_command_line_makes_moves_merges_splits_and_publishes() {
    if !has_git() {
        return;
    }
    let f = acme("cli");
    let lorefile = |args: &[&str]| -> (bool, String) {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", f.0.to_str().unwrap()]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let ok = |args: &[&str]| {
        let (good, said) = lorefile(args);
        assert!(good, "lorefile {}: {}", args.join(" "), said);
        said
    };
    ok(&["space", "new", "globex-eu", "--as", "Priya"]);
    let said = ok(&["space", "move", "client-globex", "entity:Order", "entity:Region", "entity:Refund", "--to", "globex-eu", "--as", "Priya"]);
    assert!(said.contains("Moved 3 definitions from client-globex to globex-eu") && said.contains("retired stub"), "{}", said);
    // a move that would leave a space with no entity is refused: merge it instead
    let (good, said) = lorefile(&["space", "move", "client-northwind", "Herd", "Shelf", "--to", "globex-eu", "--as", "Priya"]);
    assert!(!good && said.contains("client-northwind would have no entity left") && said.contains("merge client-northwind into globex-eu instead"), "{}", said);
    let said = ok(&["space", "split", "client-northwind", "Herd", "--new", "northwind-herds", "--as", "Priya"]);
    assert!(said.contains("northwind-herds is new"), "{}", said);
    space(&f.0, "acme-old", &[("glossary.yaml", "terms:\n  - term: Old word\n    means: Thing\n    description: Kept from before.\n")]);
    ok(&["space", "merge", "acme-old", "--into", "acme-base", "--as", "Priya"]);
    let status = ok(&["space", "status", "--as", "Priya"]);
    assert!(status.starts_with("Priya: new space globex-eu, new space northwind-herds, 3 definitions moved from client-globex, 2 definitions moved from client-northwind, acme-old merged into acme-base"), "{}", status);
    assert!(status.contains("NW-3 (came with Herd)"), "Herd's guardrail went with it: {}", status);
    // a move the target can't check is refused, and says so
    let (good, said) = lorefile(&["space", "move", "acme-base", "term:ROAS", "--to", "nowhere", "--as", "Priya"]);
    assert!(!good && said.contains("no space named 'nowhere'"), "{}", said);
    ok(&["space", "update", "--as", "Priya"]);
    let said = ok(&["space", "publish", "--as", "Priya", "--by", "Dana"]);
    assert!(said.starts_with("Published Priya's branch in"), "{}", said);
    let (eu, globex) = (f.0.join("globex-eu"), f.0.join("client-globex"));
    assert!(show(&eu, "main:types/order.yaml").contains("entity: Order") && show(&globex, "main:types/order.yaml").contains("use: globex-eu:entity:Order"));
    assert!(show(&f.0.join("northwind-herds"), "main:types/herd.yaml").contains("Herd"));
    assert!(show(&f.0.join("acme-base"), "main:glossary.yaml").contains("Old word"));
    assert!(fs::read_to_string(f.0.join(".lorefile/spaces.json")).unwrap_or_default().contains("acme-old"), "archived");
    assert!(git(&globex, &["log", "-1", "--format=%an%n%s", "main"]).contains("Dana"), "published by Dana");
    assert!(records(&f.0).is_empty(), "{:?}", records(&f.0));
}

// ---- the release review's findings (review-ontology.md, walk-findings.md) ----------------------------------------

/// Spaces `a` and `b` beside acme's: in `a`, X (bound to shop_db, with an open question, in the area Sales), the
/// guardrail X-001 on it and the word takings meaning X.amount; Y, which stays and links to X; P and Q joined by a
/// link in a file of its own, with a guardrail on that link. In `b`, Z.
fn ab(top: &Path) {
    space(top, "a", &[
        ("ontology.yaml", "name: a\nformat: 5\ndescription: The a space.\nareas:\n  - name: Sales\n    description: What is sold.\n    entities: [X, Y, P, Q]\n"),
        ("types/x.yaml", "entity: X\ndescription: One sale.\nproperties:\n  x_id: { type: string, key: true, description: Its id. }\n  amount: { type: number, description: What it came to. }\nsource:\n  connection: shop_db\n  table: sales\n  key: x_id\ndecided:\n  - id: x-q\n    by: Space owner\n    statement: \"Is an X one thing or two?\"\n    status: open\n"),
        ("types/y.yaml", "entity: Y\ndescription: A refund of a sale.\nproperties:\n  y_id: { type: string, key: true, description: Its id. }\n  x_id: { type: string, description: The sale. }\nrelationships:\n  of_x: { to: X, cardinality: many-to-one, via: x_id, description: The sale it refunds. }\n"),
        ("types/p.yaml", "entity: P\ndescription: A part.\nproperties:\n  p_id: { type: string, key: true, description: Its id. }\n  q_id: { type: string, description: Its kit. }\n"),
        ("types/q.yaml", "entity: Q\ndescription: A kit.\nproperties:\n  q_id: { type: string, key: true, description: Its id. }\n"),
        ("relationships/p_of_q.yaml", "relationship: p_of_q\nfrom: P\nto: Q\ncardinality: many-to-one\nvia: q_id\ndescription: The kit a part is in.\n"),
        ("constraints/rules.yaml", "constraints:\n  - id: X-001\n    name: A sale is never negative\n    applies_to: X\n    rule: amount == null || amount >= 0.0\n    severity: block\n    rationale: A negative sale is a refund.\n  - id: PQ-001\n    name: A part names its kit\n    applies_to: p_of_q\n    rule: p.q_id != null\n    severity: warn\n    rationale: A part without a kit is lost.\n"),
        ("glossary.yaml", "terms:\n  - term: takings\n    means: X.amount\n    description: What a sale came to.\n"),
        ("sources/shop.yaml", "sources:\n  - connection: shop_db\n    kind: postgres\n    description: The shop's database.\n"),
    ]);
    space(top, "b", &[("types/z.yaml", "entity: Z\ndescription: A thing in b.\nproperties:\n  z_id: { type: string, key: true, description: Its id. }\n")]);
}

/// B1, B2, B4, B6, S17 and the grade nit: an entity moves with its guardrails, its words, its link in a file of its
/// own, the source it reads (copied) and its area; a stub left behind keeps no open question; the preview and the
/// card say all of it.
#[test]
fn an_entity_takes_what_belongs_to_it_and_its_stub_asks_nothing() {
    if !has_git() {
        return;
    }
    let a = start("belongs", false);
    ab(&a.f.0);
    let (sa, sb) = (a.f.0.join("a"), a.f.0.join("b"));
    // the preview names what comes along and what is copied
    let (_, pv) = a.priya.post("/s/a/api/structure/preview", json!({ "to": "b", "names": names(&[("entity", "X")]) }));
    assert_eq!(pv["ok"], true, "{}", pv);
    let along: Vec<&str> = pv["moves"].as_array().unwrap().iter().filter_map(|m| m["name"].as_str()).collect();
    assert!(along.contains(&"X-001") && along.contains(&"takings"), "the guardrail and the word go with X: {}", pv);
    assert!(pv["copied"].as_array().unwrap().iter().any(|c| c == "shop_db"), "the source X reads is copied: {}", pv);
    assert!(pv["areas"].to_string().contains("Sales"), "X keeps its area: {}", pv);
    a.priya.ok("/s/a/api/structure/move", json!({ "to": "b", "names": names(&[("entity", "X")]) }));
    let rules_b = git(&sb, &["grep", "-l", "X-001", "drafts/priya"]);
    assert!(!rules_b.is_empty(), "X-001 is in b on the branch");
    assert!(!git(&sb, &["grep", "-l", "takings", "drafts/priya"]).is_empty(), "takings is in b");
    assert!(!git(&sb, &["grep", "-l", "shop_db", "drafts/priya", "--", "sources"]).is_empty(), "shop_db is copied into b");
    assert!(show(&sb, "drafts/priya:ontology.yaml").contains("Sales") && show(&sb, "drafts/priya:ontology.yaml").contains("X"), "X is in b's area Sales: {}", show(&sb, "drafts/priya:ontology.yaml"));
    let stub = show(&sa, "drafts/priya:types/x.yaml");
    assert!(stub.contains("use: b:entity:X") && !stub.contains("status: open"), "the stub keeps no open question: {}", stub);
    assert!(!show(&sa, "drafts/priya:constraints/rules.yaml").contains("X-001"), "X-001 left a");
    assert!(show(&sa, "drafts/priya:sources/shop.yaml").contains("shop_db"), "a keeps its source too (copied, not moved)");
    let settle = a.priya.get("/s/a/api/settle").to_string();
    assert!(!settle.contains("Is an X one thing"), "a retired stub asks nothing: {}", settle);
    // a link in a file of its own goes with its two ends, and its guardrail with it
    a.priya.ok("/s/a/api/structure/move", json!({ "to": "b", "names": names(&[("entity", "P"), ("entity", "Q")]) }));
    assert!(show(&sb, "drafts/priya:relationships/p_of_q.yaml").contains("from: P"), "the link moved");
    assert!(show(&sa, "drafts/priya:relationships/p_of_q.yaml").is_empty(), "and left a");
    assert!(!git(&sb, &["grep", "-l", "PQ-001", "drafts/priya"]).is_empty(), "its guardrail too");
    // the card says what came along and what was copied
    let card = a.priya.get("/api/structure")["mine"].clone();
    let words = card.to_string();
    assert!(words.contains("came with X") && words.contains("shop_db"), "{}", card);
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(show(&sb, "main:types/x.yaml").contains("entity: X") && show(&sb, "main:relationships/p_of_q.yaml").contains("p_of_q"));
    let settle_b = a.lee.get("/s/b/api/settle").to_string();
    assert!(settle_b.contains("Is an X one thing"), "the question moved with X: {}", settle_b);
    a.server.stop().unwrap();
}

/// B5: keep both, renamed: what the merge moved from that space follows the new name, and back when the choice changes.
#[test]
fn keep_both_points_what_the_merge_moved_at_the_new_name() {
    if !has_git() {
        return;
    }
    let a = start("keepboth", false);
    let top = &a.f.0;
    space(top, "shop", &[("types/customer.yaml", "entity: Customer\ndescription: A shopper.\nproperties:\n  customer_id: { type: string, key: true, description: Its id. }\n")]);
    space(top, "soft", &[
        ("types/customer.yaml", "entity: Customer\ndescription: A paying company.\nproperties:\n  customer_id: { type: string, key: true, description: Its id. }\n"),
        ("types/subscription.yaml", "entity: Subscription\ndescription: A plan a customer pays for.\nproperties:\n  subscription_id: { type: string, key: true, description: Its id. }\n  customer_id: { type: string, description: Who pays. }\nrelationships:\n  subscribed_by: { to: Customer, cardinality: many-to-one, via: customer_id, description: Who pays for it. }\n"),
    ]);
    let shop = top.join("shop");
    a.priya.ok("/s/soft/api/structure/merge", json!({ "into": "shop" }));
    let choose = |c: &str, r: Option<&str>| a.priya.ok("/s/soft/api/structure/choose", json!({ "kind": "entity", "name": "Customer", "choice": c, "rename": r }));
    choose("both", Some("SaasCustomer"));
    let sub = show(&shop, "drafts/priya:types/subscription.yaml");
    assert!(sub.contains("to: SaasCustomer"), "the moved link follows the new name: {}", sub);
    choose("keep", None);
    let sub = show(&shop, "drafts/priya:types/subscription.yaml");
    assert!(sub.contains("to: Customer") && !sub.contains("SaasCustomer"), "and back: {}", sub);
    a.server.stop().unwrap();
}

/// S13, S14, S18, the walk's split name, and the nits in words: what an AI is told and checked, the hint that led
/// nowhere, "an entity", a move up into a base is promote's, a split keeps the name typed.
#[test]
fn moves_say_the_right_thing_to_people_and_ais() {
    if !has_git() {
        return;
    }
    let a = start("words", false);
    let addr = a.server.addr();
    let top = &a.f.0;
    // S13: the tool says move, never copy
    let tools = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string()).json();
    let desc = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "propose_patch").unwrap()["description"].as_str().unwrap().to_string();
    assert!(desc.contains("never an add there and a delete here"), "{}", desc);
    // S14: an AI's move that can't work is said at once, with what it needs; nothing is kept
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let call = |args: Json| -> (String, bool) {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": args } });
        let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json();
        (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"].as_bool().unwrap_or(false))
    };
    let (text, err) = call(json!({ "op": "move", "space": "client-globex", "to": "acme-base", "names": names(&[("entity", "Refund")]) }));
    assert!(err && text.contains("Order"), "checked when made: {}", text);
    assert!(records(top).iter().all(|r| !r.starts_with("workspace-suggested-")), "nothing kept");
    let (text, err) = call(json!({ "op": "move", "space": "client-globex", "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert!(!err && !text.contains("a new space is made"), "a plain move makes no space: {}", text);
    // S18: no hint toward `uses:`
    let (_, j) = a.priya.post("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Refund")]) }));
    assert!(!j["error"].as_str().unwrap().contains("uses:"), "{}", j);
    // "an entity"
    space(top, "shop2", &[("types/order.yaml", "entity: Order\ndescription: Another shop's order.\nproperties:\n  order_id: { type: string, key: true, description: Its id. }\n")]);
    let (_, j) = a.priya.post("/s/client-globex/api/structure/move", json!({ "to": "shop2", "names": names(&[("entity", "Order"), ("entity", "Refund")]) }));
    assert!(j["error"].as_str().unwrap().contains("has an entity Order"), "{}", j);
    // a move up into a base is promote's
    space(top, "kid", &[("ontology.yaml", "name: kid\nformat: 5\ndescription: Built on b.\nuses:\n  - { space: acme-base }\n"), ("types/toy.yaml", "entity: Toy\ndescription: A toy.\nproperties:\n  toy_id: { type: string, key: true, description: Its id. }\n")]);
    let (_, j) = a.priya.post("/s/kid/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Toy")]) }));
    assert!(j["error"].as_str().unwrap().contains("promote"), "{}", j);
    // walk 1: a split keeps the name typed
    a.priya.ok("/s/client-globex/api/structure/split", json!({ "name": "Globex EU", "names": names(&[("entity", "Region")]) }));
    assert!(show(&top.join("globex-eu"), "main:ontology.yaml").contains("name: Globex EU"), "{}", show(&top.join("globex-eu"), "main:ontology.yaml"));
    a.server.stop().unwrap();
}

/// S16, walk 5 and the "Keep both" nit, on the page's own code.
#[test]
fn the_page_moves_a_metric_as_a_metric_and_shows_the_bar_only_when_there_is_something() {
    let page = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/index.html")).unwrap();
    assert!(!page.contains("logic: 'function'"), "the Logic page holds metrics and functions");
    assert!(page.contains("function stKindOf("), "the kind is worked out from the route");
    assert!(!page.contains("name + 'Eu'"), "no example's name pre-filled");
    assert!(page.contains("function stMenuItems("), "New space, Split and Merge are in the ⋯ menu");
    assert!(!page.contains("Change spaces, on your branch</span>"), "no bar on every Home");
}

/// B1 with the templates, S15 and the `space` help: a Services space merges into a SaaS one (their links come
/// along); after the merge is published an AI over stdio no longer sees the archived space; `lorefile space --help`
/// says every command.
#[cfg(feature = "cli")]
#[test]
fn templates_merge_an_archived_space_is_gone_over_stdio_and_the_help_says_it_all() {
    if !has_git() {
        return;
    }
    let f = acme("tmerge");
    let bin = env!("CARGO_BIN_EXE_lorefile");
    let lorefile = |args: &[&str]| -> (bool, String) {
        let o = std::process::Command::new(bin).args(["--dir", f.0.to_str().unwrap()]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    for (id, t) in [("sw", "saas"), ("svc", "services")] {
        let d = f.0.join(id);
        let o = std::process::Command::new(bin).args(["init", d.to_str().unwrap(), "--template", t]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        if !d.join(".git").exists() {
            git(&d, &["init", "-q", "-b", "main"]);
            fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
            git(&d, &["add", "-A"]);
            git(&d, &["commit", "-q", "-m", "first"]);
        }
    }
    let (good, said) = lorefile(&["space", "merge", "svc", "--into", "sw", "--as", "Priya"]);
    assert!(good, "a Services space merges into a SaaS space: {}", said);
    // what belongs to it came along: ServiceLevel with its link, and the guardrail on it
    let sw = f.0.join("sw");
    assert!(show(&sw, "drafts/priya:types/service_level.yaml").contains("promised_in"), "its link came along");
    assert!(!git(&sw, &["grep", "-l", "SVC-001", "drafts/priya"]).is_empty(), "its guardrail came along");
    // the merge of a plain space, published: its space is archived, and gone for an AI over stdio
    space(&f.0, "old", &[("types/thing.yaml", "entity: Thing\ndescription: An old thing.\nproperties:\n  thing_id: { type: string, key: true, description: Its id. }\n")]);
    let (good, said) = lorefile(&["space", "status", "--as", "Priya"]);
    assert!(good, "{}", said);
    let (good, said) = lorefile(&["space", "merge", "old", "--into", "acme-base", "--as", "Sam"]);
    assert!(good, "{}", said);
    let (good, said) = lorefile(&["space", "publish", "--as", "Sam", "--by", "Dana"]);
    assert!(good, "{}", said);
    let mut child = std::process::Command::new(bin).args(["--dir", f.0.to_str().unwrap(), "mcp"]).env("GIT_CONFIG_GLOBAL", "/dev/null").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().unwrap();
        for m in [json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } }), json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "spaces", "arguments": {} } }), json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "summary", "arguments": { "space": "old" } } })] {
            writeln!(stdin, "{}", m).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let lines: Vec<Json> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let init = lines.iter().find(|l| l["id"] == 1).unwrap().to_string();
    let spaces = lines.iter().find(|l| l["id"] == 2).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string();
    let summary = lines.iter().find(|l| l["id"] == 3).unwrap().to_string();
    // "old" as a word of its own: the instructions say "the older rule" (0.4.35)
    let named_old = init.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).any(|w| w == "old");
    assert!(!spaces.contains("\"old\"") && !named_old, "the archived space isn't listed: {} {}", spaces, init);
    assert!(summary.contains("no space named 'old'"), "{}", summary);
    // the help
    let (_, help) = lorefile(&["space", "--help"]);
    for w in ["move", "merge", "split", "publish", "status", "update", "new"] {
        assert!(help.contains(w), "space --help says {}: {}", w, help);
    }
    let (_, help) = lorefile(&["space", "move", "--help"]);
    assert!(help.contains("--to <TO>") && help.lines().any(|l| l.contains("--to") && l.split("--to <TO>").nth(1).is_some_and(|r| !r.trim().is_empty())) || help.contains("The space they go to"), "{}", help);
}

// ---- the release's engineering and security reviews (review-engineering.md, review-security.md) -------------------

/// Somebody added to the team with `access`, signed in in their own browser.
fn person(a: &Acme, name: &str, access: &Access) -> Browser {
    let link = Team::open(&a.f.0).unwrap().add_with(name, access).unwrap();
    Browser::open(a.server.addr(), &link)
}

/// The owner's browser, typing another name.
fn owner_as(a: &Acme, name: &str) -> Browser {
    let mut b = a.dana.clone();
    b.headers.retain(|(k, _)| k != "X-Lorefile-Me");
    b.headers.push(("X-Lorefile-Me".into(), name.into()));
    b
}

/// A publish of Priya's branch stopped at its last step: she split off Region and described Customer on her branch,
/// and Sam changed another line of Customer on main.
fn stopped_publish(a: &Acme) {
    a.priya.ok("/s/client-globex/api/structure/split", json!({ "name": "globex-eu", "names": names(&[("entity", "Region")]) }));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "A shopper with an account, in any country." }));
    sam_publishes(a, json!({ "op": "set_property_description", "type": "Customer", "property": "country", "text": "The country they ship to." }));
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
}

/// E-B1: a branch that changes spaces is neither asked about nor accepted in one space: Kim's ask from before her move
/// can't be accepted, so Region is never in neither place.
#[test]
fn a_branch_that_changes_spaces_is_never_asked_or_accepted_in_one_space() {
    if !has_git() {
        return;
    }
    let a = start("onespace", false);
    let (globex, base) = (a.f.0.join("client-globex"), a.f.0.join("acme-base"));
    let kim = person(&a, "Kim", &Access::only([("client-globex", Role::Suggester), ("acme-base", Role::Suggester)]));
    kim.ok("/s/client-globex/api/patch", json!({ "op": "set_type_description", "type": "Customer", "text": "Somebody who buys." }));
    kim.ok("/s/client-globex/api/draft/ask", json!({}));
    kim.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    // asked again in one space: refused, the banner's one card is its review
    let (s, j) = kim.post("/s/client-globex/api/draft/ask", json!({}));
    assert!(s == 409 && j["structure"] == true, "{} {}", s, j);
    // Lee's Needs you in client-globex doesn't offer the old ask, and accepting it is refused
    let needs = a.lee.get("/s/client-globex/api/needs?for=me").to_string();
    assert!(!needs.contains("draft-kim"), "{}", needs);
    let (s, j) = a.lee.post("/s/client-globex/api/proposals/accept", json!({ "id": "draft-kim" }));
    assert!(s == 409 && j["structure"] == true, "{} {}", s, j);
    assert!(show(&globex, "main:types/region.yaml").contains("Region") && show(&base, "main:types/region.yaml").is_empty(), "main unchanged in both");
    assert!(!show(&globex, "main:types/customer.yaml").contains("Somebody who buys"));
    a.server.stop().unwrap();
}

/// S-B2: a structure Publish publishes only in the spaces its record touches, and only where the publisher is an
/// Editor or better: Kim's rename and Backdoor in client-northwind, where she only suggests, stay on her branch.
#[test]
fn a_structure_publish_goes_only_where_it_moves_things_and_the_publisher_may() {
    if !has_git() {
        return;
    }
    let a = start("renames", false);
    let nw = a.f.0.join("client-northwind");
    let kim = person(&a, "Kim", &Access::only([("client-northwind", Role::Suggester), ("client-globex", Role::Editor), ("acme-base", Role::Editor)]));
    kim.ok("/s/client-northwind/api/edit", json!({ "file": "ontology.yaml", "content": "name: Northwind Taken Over\nformat: 5\ndescription: Taken over.\n" }));
    kim.ok("/s/client-northwind/api/patch", json!({ "op": "add_type", "name": "Backdoor", "description": "A way in.", "properties": { "backdoor_id": { "type": "string", "key": true, "description": "Its id." } } }));
    assert_eq!(kim.post("/s/client-northwind/api/draft/publish", json!({})).0, 403, "her own per-space Publish there is refused");
    kim.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    let card = kim.get("/api/structure")["mine"].clone();
    assert!(!card.to_string().contains("client-northwind"), "the card names no space it doesn't touch: {}", card);
    let done = kim.ok("/api/structure/publish", json!({}));
    assert!(done["summary"].as_str().unwrap().starts_with("Published Kim's branch in 2 steps"), "{}", done);
    assert!(show(&nw, "main:types/backdoor.yaml").is_empty(), "nothing of northwind went to main");
    assert!(show(&nw, "main:ontology.yaml").contains("name: client-northwind"), "{}", show(&nw, "main:ontology.yaml"));
    assert!(show(&nw, "drafts/kim:types/backdoor.yaml").contains("Backdoor"), "it stays on her branch");
    a.server.stop().unwrap();
}

/// S-B3 and S-B4: only the branch's person, or whoever may accept it, finishes a stopped publish; Finish goes only as
/// far as what was accepted; and a failed request tells nothing of a publish the caller may not see.
#[test]
fn only_its_person_or_a_reviewer_finishes_a_publish_and_only_what_was_accepted() {
    if !has_git() {
        return;
    }
    let a = start("finish", false);
    let globex = a.f.0.join("client-globex");
    let rita = person(&a, "Rita", &Access::only([("acme-base", Role::Reader)]));
    stopped_publish(&a);
    // S-B4: Rita's and Mo's failed requests carry nothing of it; Kit, who reads everything but may not accept, neither
    for (who, b) in [("Rita", &rita), ("Mo", &a.mo), ("Kit", &a.kit)] {
        let (s, j) = b.post("/api/structure/ask", json!({}));
        assert!(s >= 400 && j["publishing"].is_null(), "{}: {}", who, j);
        assert!(!j.to_string().contains("client-globex") && !j.to_string().contains("Priya"), "{}: {}", who, j);
        // S-B3: nor may they finish it, under any draft named
        for body in [json!({}), json!({ "draft": "priya" }), json!({ "draft": who.to_lowercase() })] {
            let (s, j) = b.post("/api/structure/finish", body);
            assert!(s >= 400 && !j.to_string().contains("client-globex"), "{}: {}", who, j);
        }
    }
    assert!(show(&globex, "main:types/region.yaml").contains("Region"), "nothing was finished");
    // Lee may accept it: he sees it
    let (_, j) = a.lee.post("/api/structure/ask", json!({}));
    assert!(j["publishing"]["draft"] == "priya", "{}", j);
    // Priya lines her branch up (that is allowed) and adds Backdoor, which nobody accepted: Finish stops there
    a.priya.ok("/api/structure/update", json!({}));
    a.priya.ok("/s/client-globex/api/patch", json!({ "op": "add_type", "name": "Backdoor", "description": "A way in.", "properties": { "backdoor_id": { "type": "string", "key": true, "description": "Its id." } } }));
    let (s, j) = a.priya.post("/api/structure/finish", json!({}));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("changed since this publish began"), "{}", j);
    assert!(show(&globex, "main:types/backdoor.yaml").is_empty(), "Backdoor didn't go to main");
    // she cancels the publish (the steps done stay done), and publishes again: now it is hers to publish
    assert!(a.kit.post("/api/structure/cancel", json!({})).0 >= 400, "a Reader can't cancel it");
    a.priya.ok("/api/structure/cancel", json!({}));
    assert!(a.priya.get("/api/structure")["publishing"].is_null());
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(show(&globex, "main:types/region.yaml").is_empty() && show(&a.f.0.join("globex-eu"), "main:types/region.yaml").contains("Region"));
    a.server.stop().unwrap();
}

/// S-S2: under --require-review the owner can't accept their own structure branch by typing another name; a person
/// on the team accepts it.
#[test]
fn the_owner_never_accepts_their_own_structure_branch_under_another_name() {
    if !has_git() {
        return;
    }
    let a = start("ownaccept", true);
    a.dana.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    a.dana.ok("/api/structure/ask", json!({}));
    let bob = owner_as(&a, "Bob");
    let (s, j) = bob.post("/api/structure/accept", json!({ "draft": "dana" }));
    assert!(s >=400 && j["error"].as_str().unwrap().contains("login token"), "{} {}", s, j);
    a.lee.ok("/api/structure/accept", json!({ "draft": "dana" }));
    a.server.stop().unwrap();
}

/// S-S3: a space made on a branch with an id still on somebody's list asks first; clearing takes it off; only the
/// workspace's owner keeps it.
#[test]
fn a_space_made_on_a_branch_asks_about_an_id_still_on_somebodys_list() {
    if !has_git() {
        return;
    }
    let a = start("listed", false);
    // an id somebody's list still names, from a space deleted since
    space(&a.f.0, "globex-eu", &[]);
    a.dana.get("/api/spaces");
    Team::open(&a.f.0).unwrap().add_with("Ola", &Access::only([("client-globex", Role::Reader), ("globex-eu", Role::Editor)])).unwrap();
    fs::remove_dir_all(a.f.0.join("globex-eu")).unwrap();
    a.dana.get("/api/spaces");
    let (s, j) = a.priya.post("/api/structure/space", json!({ "name": "globex-eu" }));
    assert!(s == 409 && j["ask"] == "listed", "{} {}", s, j);
    assert!(a.priya.get("/api/structure")["mine"].is_null(), "nothing was made");
    let (s, _) = a.priya.post("/api/structure/space", json!({ "name": "globex-eu", "listed": "keep" }));
    assert_eq!(s, 403, "only the owner keeps an old id's lists");
    a.priya.ok("/api/structure/space", json!({ "name": "globex-eu", "listed": "clear" }));
    let team = fs::read_to_string(a.f.0.join(".lorefile/team.json")).unwrap();
    assert!(!team.contains("globex-eu"), "Ola's list no longer names it: {}", team);
    a.server.stop().unwrap();
}

/// S-S4: an AI's suggestion is set aside or accepted only by somebody who could see it; anybody else is answered as
/// for one that isn't there.
#[test]
fn an_ais_suggestion_is_answered_only_by_whoever_could_see_it() {
    if !has_git() {
        return;
    }
    let a = start("suggested", false);
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "split_space", "space": "client-globex", "new_space": "globex-eu", "names": names(&[("entity", "Region")]), "reason": "EU arm" } } });
    let r = http(a.server.addr(), "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json();
    let id = serde_json::from_str::<Json>(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()["suggested"].as_str().unwrap().to_string();
    for b in [&a.mo, &a.kit, &a.lee] {
        let (s, j) = b.post("/api/structure/suggested/not_now", json!({ "id": id }));
        let (s2, j2) = b.post("/api/structure/suggested/not_now", json!({ "id": "ai-nosuch" }));
        assert_eq!((s, j["error"].as_str().map(|e| e.replace(&id, "ai-nosuch"))), (s2, j2["error"].as_str().map(str::to_string)), "{}", j);
        assert!(!j.to_string().contains("Region") && !j.to_string().contains("EU arm"));
    }
    assert!(records(&a.f.0).iter().any(|r| r.starts_with("workspace-suggested-")), "it is still waiting for Priya");
    a.priya.ok("/api/structure/suggested/not_now", json!({ "id": id }));
    a.server.stop().unwrap();
}

/// S-S5: a save the space's policy holds is named before the first step, the person takes it out from the banner,
/// and the owner or the branch's person may cancel a publish in progress.
#[test]
fn a_held_save_is_said_first_and_can_be_taken_out_and_a_publish_cancelled() {
    if !has_git() {
        return;
    }
    let a = start("held", false);
    space(&a.f.0, "hr", &[
        ("ontology.yaml", "name: hr\nformat: 5\ndescription: People.\npreview: [origin-policy]\npolicy:\n  - when: { entity: Employee }\n    approvers: 2\n"),
        ("types/employee.yaml", "entity: Employee\ndescription: Somebody who works here.\nproperties:\n  employee_id: { type: string, key: true, description: Its id. }\n"),
        ("types/desk.yaml", "entity: Desk\ndescription: Where somebody sits.\nproperties:\n  desk_id: { type: string, key: true, description: Its id. }\n"),
    ]);
    // the server finds the new space (a structure request looks again)
    a.priya.post("/api/structure/preview", json!({ "space": "hr", "to": "acme-base", "names": names(&[("entity", "Desk")]) }));
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "space": "hr", "op": "set_type_description", "type": "Employee", "text": "Somebody on the payroll.", "reason": "x" } } });
    let r = http(a.server.addr(), "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json();
    assert!(!r["result"]["isError"].as_bool().unwrap_or(false), "{}", r);
    a.priya.ok("/s/hr/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Desk")]) }));
    let (s, j) = a.priya.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("hr's policy holds 1 save") && j["publishing"].is_null(), "said before step 1: {}", j);
    let held = a.priya.get("/api/structure")["mine"]["held"].clone();
    let save = held[0]["save"].as_str().unwrap_or_else(|| panic!("{}", held)).to_string();
    assert!(a.lee.post("/api/structure/take_out", json!({ "space": "hr", "save": save })).0 >= 400, "only her own branch");
    a.priya.ok("/api/structure/take_out", json!({ "space": "hr", "save": save }));
    a.priya.ok("/api/structure/publish", json!({}));
    assert!(show(&a.f.0.join("acme-base"), "main:types/desk.yaml").contains("Desk"));
    // a stopped publish: the owner may cancel it, Kit may not
    stopped_publish(&a);
    assert!(a.kit.post("/api/structure/cancel", json!({})).0 >= 400);
    a.dana.ok("/api/structure/cancel", json!({}));
    assert!(a.priya.get("/api/structure")["publishing"].is_null());
    a.server.stop().unwrap();
}

/// S-S6: a stub tells the old space's readers the new home's name only when every one of them opens it too.
#[test]
fn a_stub_names_the_new_home_only_when_everybody_who_reads_the_old_one_opens_it() {
    if !has_git() {
        return;
    }
    let a = start("stubname", false);
    let globex = a.f.0.join("client-globex");
    // Sam opens client-globex and not acme-base: Order's stub doesn't name acme-base
    a.priya.ok("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Order")]) }));
    let stub = show(&globex, "drafts/priya:types/order.yaml");
    assert!(stub.contains("retired:") && !stub.contains("acme-base") && stub.contains("Moved to another space"), "{}", stub);
    let subject = git(&globex, &["log", "-1", "--format=%s", "drafts/priya"]);
    assert!(!subject.contains("acme-base"), "{}", subject);
    a.server.stop().unwrap();
}

/// E-S2, E-S3/S-S7 and E-S6: a space on somebody's branch isn't there to an every-space person's AI or the owner's
/// agent token; a branch record that can't be read hides its spaces, never shows them; and team.json is version 2
/// while a branch makes a space, so an older Lorefile signs nobody in but the owner.
#[test]
fn a_space_on_a_branch_stays_hidden_from_ais_and_when_its_record_cant_be_read() {
    if !has_git() {
        return;
    }
    let a = start("hidden", false);
    let addr = a.server.addr();
    a.priya.ok("/api/structure/space", json!({ "name": "globex-eu" }));
    let ask = |token: &str, name: &str, args: Json| -> String {
        let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).body
    };
    let kits = a.kit.ok("/api/tokens", json!({ "app": "Claude", "level": "read" }))["made"]["token"].as_str().unwrap().to_string();
    for t in [kits.as_str(), AGENT] {
        assert!(!ask(t, "spaces", json!({})).contains("globex-eu"), "{}", t);
        let (hid, nosuch) = (ask(t, "summary", json!({ "space": "globex-eu" })), ask(t, "summary", json!({ "space": "globex-nosuch" })));
        assert_eq!(hid.replace("globex-eu", "X"), nosuch.replace("globex-nosuch", "X"), "{}", t);
    }
    // the record can't be read: Kit still doesn't see it, on the page or by his AI
    let rec = a.f.0.join(".lorefile/workspace-branch-priya.json");
    fs::write(&rec, "{ not json").unwrap();
    assert!(!a.kit.spaces().contains(&"globex-eu".to_string()), "{:?}", a.kit.spaces());
    assert!(!ask(&kits, "spaces", json!({})).contains("globex-eu"));
    assert_eq!(a.kit.send("GET", "/s/globex-eu/api/summary", None).status, 404);
    a.server.stop().unwrap();
}

/// The security review's nits: the preview loads nothing of a space it refuses; `propose_patch move` answers a private
/// definition as one that isn't there; the merge card names who opens the merged-away space only to its Owners.
#[test]
fn the_preview_the_ai_and_the_merge_card_tell_nothing_more() {
    if !has_git() {
        return;
    }
    let a = start("nits", false);
    put(&a.f.0, "client-globex/types/secret.yaml", "entity: Secret\ndescription: Kept private.\nprivate: true\nproperties:\n  secret_id: { type: string, key: true, description: Its id. }\n");
    git(&a.f.0.join("client-globex"), &["add", "-A"]);
    git(&a.f.0.join("client-globex"), &["commit", "-q", "-m", "a secret"]);
    // the preview of a move from a space Mo can't open: as for one that isn't there, with nothing it needs
    let (_, j) = a.mo.post("/s/client-northwind/api/structure/preview", json!({ "space": "client-globex", "to": "client-northwind", "names": names(&[("entity", "Refund")]) }));
    assert!(j["needs"].as_array().is_none_or(|n| n.is_empty()) && !j.to_string().contains("Order"), "{}", j);
    // an AI without private access: Secret is answered as Nothing is
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let call = |n: &str| {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "op": "move", "space": "client-globex", "to": "acme-base", "names": names(&[("entity", n)]) } } });
        http(a.server.addr(), "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json()["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    };
    assert_eq!(call("Secret").replace("Secret", "X"), call("Nothing").replace("Nothing", "X"));
    // the merge card: Priya (not an Owner of client-northwind) sees how many, not who
    a.priya.ok("/s/client-northwind/api/structure/merge", json!({ "into": "acme-base" }));
    let card = a.priya.get("/api/structure")["mine"].clone();
    assert!(!card.to_string().contains("Mo") && card["merges"][0]["people_count"] == 1, "{}", card);
    a.server.stop().unwrap();
}

/// E-S6: team.json is version 2 while a branch makes a space (an older Lorefile then signs nobody in but the owner),
/// and back to 1 when no branch makes one.
#[test]
fn team_json_is_version_2_while_a_branch_makes_a_space() {
    if !has_git() {
        return;
    }
    let f = acme("v2");
    Team::open(&f.0).unwrap().add("Lee").unwrap();
    let version = || serde_json::from_str::<Json>(&fs::read_to_string(f.0.join(".lorefile/team.json")).unwrap()).unwrap()["version"].as_u64();
    assert_eq!(version(), Some(1));
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let dana = Browser::owner(&server);
    dana.ok("/api/structure/space", json!({ "name": "globex-eu" }));
    assert_eq!(version(), Some(2), "while a branch makes a space");
    dana.ok("/api/structure/undo", json!({ "new_space": "globex-eu" }));
    assert_eq!(version(), Some(1), "none any more");
    server.stop().unwrap();
}

// ---- the security re-check (review-security-recheck.md) ---------------------------------------------------------

/// N2: somebody who may not see the publish in progress is told only that another one is under way: no names, no
/// branch, no step count. Whoever may accept it is told whose it is.
#[test]
fn a_publish_waiting_on_another_names_nobody_to_who_cant_see_it() {
    if !has_git() {
        return;
    }
    let a = start("busy", false);
    let kim = person(&a, "Kim", &Access::only([("client-northwind", Role::Editor), ("acme-base", Role::Editor)]));
    stopped_publish(&a);
    kim.ok("/s/client-northwind/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Shelf")]) }));
    let (s, j) = kim.post("/api/structure/publish", json!({}));
    assert_eq!(s, 409, "{}", j);
    let said = j.to_string();
    assert!(j["error"].as_str().unwrap().contains("Another publish is in progress"), "{}", j);
    assert!(!said.contains("Priya") && !said.contains("client-globex") && !said.contains("globex-eu") && !said.contains(" of "), "{}", j);
    a.server.stop().unwrap();
}

/// S5's gap: whoever may accept a branch (an Editor in every space it touches, who may have started its publish by
/// accepting it) may also Cancel that publish; a Reader may not.
#[test]
fn whoever_may_accept_a_branch_may_cancel_its_publish() {
    if !has_git() {
        return;
    }
    let a = start("cancel", false);
    stopped_publish(&a);
    assert!(a.kit.post("/api/structure/cancel", json!({})).0 >= 400);
    assert_eq!(a.lee.get("/api/structure")["may_cancel"], true);
    a.lee.ok("/api/structure/cancel", json!({}));
    assert!(a.priya.get("/api/structure")["publishing"].is_null());
    a.server.stop().unwrap();
}

/// The made-up agency's first customer, Initech, whose shapes sit in its own space (0.4.32): `DailySpend` (which links
/// to `Market`, from the space `shared-pack` it builds on, and reads `{{customer_tables}}`), `DailyRevenue` and
/// `BrandEvent`, with 12 of Initech's tables kinds of them; `AccountNote`, which links to `InitechAccount`; and
/// `ChannelSpend`, which links to `Channel`, from `params-pack`, whose `schema` Initech sets. Initech also builds on
/// `own-brands`, its own base, which nothing that moves needs.
fn initech(top: &Path) {
    space(top, "shared-pack", &[("types/market.yaml", "entity: Market\ndescription: A country the agency buys ads in.\nproperties:\n  market_id: { type: string, key: true, description: Its ISO code. }\n")]);
    space(top, "own-brands", &[("types/initech_brand.yaml", "entity: InitechBrand\ndescription: One of Initech's brands.\nproperties:\n  brand_id: { type: string, key: true, description: Its id. }\n")]);
    space(top, "params-pack", &[
        ("ontology.yaml", "name: params-pack\nformat: 5\ndescription: Channels, from one warehouse schema.\nparams:\n  schema: { description: The schema the channels are in., default: \"<schema>\" }\n"),
        ("types/channel.yaml", "entity: Channel\ndescription: A paid channel.\nproperties:\n  channel_id: { type: string, key: true, description: Its id. }\n"),
    ]);
    let mut files: Vec<(String, String)> = vec![
        ("ontology.yaml".into(), "name: client-initech\nformat: 5\ndescription: Initech's numbers.\nuses:\n  - { space: shared-pack }\n  - { space: own-brands }\n  - { space: params-pack }\nparams:\n  customer_tables: initech_ds\n  schema: initech_s\n".into()),
        ("types/daily_spend.yaml".into(), "entity: DailySpend\ndescription: Spend per day and market.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\n  market_id: { type: string, description: The market. }\nrelationships:\n  in_market: { to: Market, cardinality: many-to-one, via: market_id, description: Where it was spent. }\nsource: { connection: initech_wh, table: \"{{ customer_tables }}.daily_spend\" }\n".into()),
        ("sources/warehouse.yaml".into(), "sources:\n  - connection: initech_wh\n    kind: bigquery\n    description: The warehouse the spend is in.\n".into()),
        ("types/channel_spend.yaml".into(), "entity: ChannelSpend\ndescription: Spend per channel.\nproperties:\n  row_id: { type: string, key: true, description: Its id. }\n  channel_id: { type: string, description: The channel. }\nrelationships:\n  on: { to: Channel, cardinality: many-to-one, via: channel_id, description: The channel. }\n".into()),
        ("types/daily_revenue.yaml".into(), "entity: DailyRevenue\ndescription: Revenue per day.\nproperties:\n  revenue_id: { type: string, key: true, description: Its id. }\n".into()),
        ("types/brand_event.yaml".into(), "entity: BrandEvent\ndescription: A date in a brand's calendar.\nproperties:\n  event_id: { type: string, key: true, description: Its id. }\n".into()),
        ("types/initech_account.yaml".into(), "entity: InitechAccount\ndescription: Initech's ad account.\nproperties:\n  account_id: { type: string, key: true, description: Its id. }\n".into()),
        ("types/account_note.yaml".into(), "entity: AccountNote\ndescription: A note on an ad account.\nproperties:\n  note_id: { type: string, key: true, description: Its id. }\n  account_id: { type: string, description: The account. }\nrelationships:\n  about: { to: InitechAccount, cardinality: many-to-one, via: account_id, description: The account it is about. }\n".into()),
    ];
    for i in 1..=4 {
        for (shape, k) in [("DailySpend", "Spend"), ("DailyRevenue", "Revenue"), ("BrandEvent", "Event")] {
            files.push((format!("types/initech_{}_{}.yaml", k.to_lowercase(), i), format!("entity: Initech{}{}\nextends: {}\ndescription: Initech's {} table {}.\n", k, i, shape, k.to_lowercase(), i)));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    space(top, "client-initech", &files);
}

const SHAPES: &[(&str, &str)] = &[("entity", "DailySpend"), ("entity", "DailyRevenue"), ("entity", "BrandEvent")];

/// What a key reads of a space: its entities' names, through `list`.
fn read_by_key(addr: SocketAddr, key: &str) -> Vec<String> {
    let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "list", "arguments": { "kind": "entity", "limit": 500 } } });
    let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", key)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
    let text = r.json()["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r.body)).to_string();
    assert!(text.starts_with("entities: "), "{}", text);
    let mut out: Vec<String> = text.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.split([' ', ':']).next().unwrap_or("").to_string()).collect();
    out.sort();
    out
}

/// 0.4.32, a shared base split out: the shapes move to a new space and the old one builds on it, first, in one
/// change, with no stub for what moved; the base builds on what the old space built on; every kind still finds its
/// parent, nothing new breaks, and a customer key for the old space reads the same definitions before and after.
#[test]
fn a_shared_base_split_out_holds_the_shapes_and_the_old_space_builds_on_it() {
    if !has_git() {
        return;
    }
    let f = acme("base");
    initech(&f.0);
    let a = start_in(f, false, None);
    let top = a.f.0.clone();
    let addr = a.server.addr();
    let maker = lorefile::Tokens::open(&top).unwrap().add("acme-onboarding", &lorefile::TokenSpec::makes_keys()).unwrap();
    let made = http(addr, "POST", "/api/keys", &[("Authorization", &format!("Bearer {}", maker)), ("Content-Type", "application/json")], &json!({ "name": "initech", "space": "client-initech" }).to_string());
    assert_eq!(made.status, 200, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_string();
    let before = read_by_key(addr, &key);
    assert!(before.contains(&"DailySpend".to_string()) && before.contains(&"InitechSpend4".to_string()) && before.contains(&"Market".to_string()), "{:?}", before);
    let done = a.priya.ok("/api/structure/split", json!({ "space": "client-initech", "name": "agency-base", "names": names(SHAPES), "description": "The shapes every customer space shares.", "as_base": true }));
    let said = done.to_string();
    assert!(!said.contains("retired stub") && said.contains("client-initech builds on agency-base now on your branch"), "{}", said);
    // 0.4.33: on her branch client-initech reads her branch of agency-base, so its kinds find their parents before
    // Publish: no error on the card, nor on the page's view of her branch
    assert_eq!(done["mine"]["after"]["errors"], 0, "{}", done["mine"]["after"]);
    let view = a.priya.get("/s/client-initech/api/summary");
    let errs: Vec<&Json> = view["diagnostics"].as_array().unwrap_or_else(|| panic!("{}", view)).iter().filter(|d| d["level"] == "error").collect();
    assert!(errs.is_empty(), "{:?}", errs);
    // a field she adds to DailySpend in agency-base, on her branch, reaches its kinds in client-initech on her branch
    a.priya.ok("/s/agency-base/api/patch", json!({ "op": "add_property", "type": "DailySpend", "property": "channel", "datatype": "string", "description": "The ad channel." }));
    let kind = a.priya.get("/s/client-initech/api/describe?name=InitechSpend1");
    assert!(kind.to_string().contains("\"channel\""), "{}", kind);
    let (c, b) = (top.join("client-initech"), top.join("agency-base"));
    // the base holds the shapes, and builds on what client-initech built on
    for f in ["types/daily_spend.yaml", "types/daily_revenue.yaml", "types/brand_event.yaml"] {
        assert!(!show(&b, &format!("drafts/priya:{}", f)).is_empty(), "{} is in the base", f);
        assert!(show(&c, &format!("drafts/priya:{}", f)).is_empty(), "{} left client-initech, no stub", f);
    }
    // the base builds on what the shapes need (shared-pack), never on Initech's own base or one Initech sets params of;
    // `{{customer_tables}}` is declared in it with a default that names nobody
    let base_man = show(&b, "drafts/priya:ontology.yaml");
    assert!(base_man.contains("space: shared-pack") && !base_man.contains("own-brands") && !base_man.contains("params-pack") && base_man.contains("The shapes every customer space shares."), "{}", base_man);
    assert!(base_man.contains("customer_tables") && base_man.contains("<customer_tables>") && !base_man.contains("initech_ds"), "{}", base_man);
    assert!(said.contains("agency-base builds on shared-pack too, since what moved needs it"), "{}", said);
    // client-initech builds on the base, first, then on its own bases; shared-pack comes through the base, once
    let man = show(&c, "drafts/priya:ontology.yaml");
    let (at_base, at_own) = (man.find("space: agency-base"), man.find("space: own-brands"));
    assert!(at_base.is_some() && at_own.is_some() && at_base < at_own && man.contains("space: params-pack") && !man.contains("space: shared-pack") && man.contains("customer_tables: initech_ds"), "{}", man);
    // the source only the shapes read moved with them
    assert!(show(&c, "drafts/priya:sources/warehouse.yaml").is_empty() && git(&b, &["grep", "-h", "-e", "initech_wh", "drafts/priya", "--", "sources"]).contains("initech_wh"), "{}", said);
    // nothing changed on main before Publish; Publish takes both spaces live
    assert!(!fs::read_to_string(c.join("ontology.yaml")).unwrap().contains("agency-base"));
    let published = a.priya.ok("/api/structure/publish", json!({}));
    assert!(published["summary"].as_str().unwrap_or("").starts_with("Published Priya's branch"), "{}", published);
    // every kind still finds its parent, and no error is new
    let v = a.dana.ok("/s/client-initech/api/reload", json!({}));
    let diags = v["diagnostics"].as_array().unwrap_or_else(|| panic!("{}", v));
    assert!(diags.iter().all(|d| d["level"] != "error" && d["code"] != "W147" && d["code"] != "W148"), "{}", v);
    // the base alone validates, with no param left unfilled
    let base = a.dana.ok("/s/agency-base/api/reload", json!({}));
    assert!(base["diagnostics"].as_array().unwrap().iter().all(|d| d["level"] != "error" && d["code"] != "W148"), "{}", base);
    // 0.4.33: describe says who reads a shared shape, in the customer's space and in the base
    let here = a.dana.get("/s/client-initech/api/describe?name=DailySpend");
    assert!(here["shared"].as_str().unwrap_or("").starts_with("4 kinds read this (InitechSpend1, InitechSpend2, InitechSpend3, … 3 shown), and every space built on agency-base."), "{}", here["shared"]);
    let there = a.dana.get("/s/agency-base/api/describe?name=DailySpend");
    assert!(there["shared"].as_str().unwrap_or("").starts_with("Every space built on agency-base reads this."), "{}", there["shared"]);
    // W197: Dana writes Initech into the shape in agency-base, on her branch; in client-initech (her branch reads hers
    // of the base) it says so, and to fix it there
    a.dana.ok("/s/agency-base/api/patch", json!({ "op": "set_type_description", "type": "DailySpend", "text": "Initech's spend tables, one row per day and market." }));
    let mine = a.dana.get("/s/client-initech/api/summary");
    let w197: Vec<&Json> = mine["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W197").collect();
    assert!(w197.len() == 1 && w197[0]["message"].as_str().unwrap().contains("Its description names Initech") && w197[0]["message"].as_str().unwrap().ends_with("It comes from agency-base: fix it there."), "{:?}", w197);
    // decision 8 (the 0.4.33 security review): Priya's AI, with no saves in client-initech, reads her unpublished
    // guardrail in agency-base, but `constraints_for` answers from main: it decides nothing until she publishes
    a.priya.ok("/s/agency-base/api/patch", json!({ "op": "add_constraint", "id": "SP-9", "applies_to": "DailySpend", "name": "Spend has an id", "rule": "spend_id != ''", "severity": "block", "rationale": "Every row is one day's spend." }));
    let ai = a.priya.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let msg = json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "constraints_for", "arguments": { "space": "client-initech", "name": "InitechSpend1" } } });
    let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", ai)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string()).json();
    let first = r["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r)).to_string();
    let j: Json = serde_json::from_str(&first).unwrap_or_else(|_| panic!("{}", first));
    assert!(j["constraints"].as_array().is_some_and(|c| c.is_empty()) && j["unpublished"]["words"].as_str().unwrap_or("").contains("SP-9"), "main's answer stands, the branch's beside it: {}", j);
    // a first page save in client-initech reads Dana's branch of agency-base (a field only it has); publishing
    // client-initech alone is refused first, saying why
    a.dana.ok("/s/agency-base/api/patch", json!({ "op": "add_property", "type": "DailySpend", "property": "region_code", "datatype": "string", "description": "Where the spend went." }));
    a.dana.ok("/s/client-initech/api/patch", json!({ "op": "add_relationship", "type": "InitechSpend1", "name": "in_region", "to": "Market", "cardinality": "many-to-one", "via": "region_code", "description": "Its market." }));
    let (s, j) = a.dana.post("/s/client-initech/api/draft/publish", json!({}));
    assert!(s == 409 && j["error"].as_str().unwrap_or("").starts_with("This reads your unpublished changes in agency-base"), "{} {}", s, j);
    // the Publish screen: that save changes a shared shape, and its changes show it first, with before and after
    let saves = a.dana.get("/s/agency-base/api/draft/saves");
    let card = saves["saves"].as_array().unwrap().iter().find(|c| c["summary"].as_str().unwrap_or("").contains("DailySpend")).unwrap_or_else(|| panic!("{}", saves)).clone();
    assert_eq!(card["shared"], 1, "{}", card);
    let one = a.dana.get(&format!("/s/agency-base/api/draft/save?id={}", card["id"].as_str().unwrap()));
    let first = &one["shared"][0];
    assert!(first["name"] == "DailySpend" && first["diffs"].to_string().contains("Initech's spend tables") && first["shared"].as_str().unwrap_or("").contains("agency-base"), "{}", one);
    // a save of 60 changes lists 50 of them, and says how many more
    let words: String = (0..60).map(|i| format!("  - term: word {}\n    means: DailyRevenue\n    description: Word {} of sixty.\n", i, i)).collect();
    a.dana.ok("/s/agency-base/api/edit", json!({ "file": "glossary.yaml", "content": format!("terms:\n{}", words) }));
    let saves = a.dana.get("/s/agency-base/api/draft/saves");
    let big = saves["saves"].as_array().unwrap().iter().find(|c| c["files"].to_string().contains("glossary.yaml")).unwrap_or_else(|| panic!("{}", saves)).clone();
    let all = a.dana.get(&format!("/s/agency-base/api/draft/save?id={}", big["id"].as_str().unwrap()));
    assert!(all["rest"].as_array().unwrap().len() == 50 && all["rest_more"] == 10, "{}", all["rest_more"]);
    // the customer key reads exactly what it read before, now partly through the base
    std::thread::sleep(Duration::from_millis(2100));
    assert_eq!(read_by_key(addr, &key), before);
    a.server.stop().unwrap();
}

/// 0.4.32: an AI's shared base split is refused when it is sent if what moves needs what stays (a base can't read a
/// space built on it), and says what to move; one that can go says the new part plainly in its answer, in Look
/// first and on its card. An internal space may split out a base, which isn't internal.
#[test]
fn an_ai_splits_out_a_shared_base_and_look_first_says_it() {
    if !has_git() {
        return;
    }
    let f = acme("ai-base");
    initech(&f.0);
    lorefile::Workspace::open(&f.0).unwrap().set_internal("client-initech", true, "Dana").unwrap();
    let a = start_in(f, false, None);
    let top = a.f.0.clone();
    let addr = a.server.addr();
    let token = a.priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let call = |args: Json| -> (String, bool) {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "propose_patch", "arguments": args } });
        let r = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", token)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
        let j = r.json();
        (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r.body)).to_string(), j["result"]["isError"].as_bool().unwrap_or(false))
    };
    // AccountNote links to InitechAccount, which stays
    let mut more = SHAPES.to_vec();
    more.push(("entity", "AccountNote"));
    let (text, err) = call(json!({ "op": "split_space", "space": "client-initech", "new_space": "agency-base", "names": names(&more), "as_base": true }));
    assert!(err && text.starts_with("This split can't go as it is: In agency-base") && text.contains("InitechAccount stays in client-initech") && text.contains("a base can't read a space built on it") && text.ends_with("(nothing was kept)"), "{}", text);
    assert!(!top.join("agency-base").exists() && a.priya.get("/api/structure")["suggested"].as_array().unwrap().is_empty());
    // ChannelSpend needs params-pack, whose `schema` Initech sets: the base would read it with its default
    let (text, err) = call(json!({ "op": "split_space", "space": "client-initech", "new_space": "agency-base", "names": names(&[("entity", "ChannelSpend")]), "as_base": true }));
    assert!(err && text.contains("it would build on params-pack") && text.contains("`schema`") && text.ends_with("(nothing was kept)"), "{}", text);
    // the shapes alone can go
    let (text, err) = call(json!({ "op": "split_space", "space": "client-initech", "new_space": "agency-base", "names": names(SHAPES), "as_base": true, "description": "The shapes every customer space shares." }));
    assert!(!err && text.contains("client-initech will build on agency-base and read these through it"), "{}", text);
    let waiting = a.priya.get("/api/structure")["suggested"].clone();
    assert!(waiting[0]["words"].as_str().unwrap_or("").contains("shared base") || waiting.to_string().contains("shared base"), "{}", waiting);
    let id = waiting[0]["id"].as_str().unwrap().to_string();
    let look = a.priya.ok("/api/structure/suggested/look", json!({ "id": id }));
    assert_eq!(look["ok"], true, "{}", look);
    assert!(look["builds"].as_str().unwrap_or("").starts_with("client-initech will build on agency-base"), "{}", look);
    assert!(!look.to_string().contains("retired stub"), "{}", look);
    assert!(!top.join("agency-base").exists(), "Look first writes nothing");
    // client-initech is internal: an Editor doesn't accept it, an owner of it does
    let (s, j) = a.priya.post("/api/structure/suggested/accept", json!({ "id": id }));
    assert!(s >= 400 && j["error"].as_str().unwrap_or("").contains("Only an owner of client-initech accepts a shared base split out of it"), "{} {}", s, j);
    assert!(!top.join("agency-base").exists(), "nothing made");
    Team::open(&top).unwrap().set_access("Priya", &Access::every(Role::Owner)).unwrap();
    a.priya.ok("/api/structure/suggested/accept", json!({ "id": id }));
    // 0.4.33: her branch of client-initech reads her branch of agency-base, so nothing is wrong there before Publish
    let view = a.priya.get("/s/client-initech/api/summary");
    assert!(view["diagnostics"].as_array().unwrap().iter().all(|d| d["level"] != "error"), "{}", view["diagnostics"]);
    a.priya.ok("/api/structure/publish", json!({}));
    // 0.4.33: a change to the shared shape says who reads it, once
    let (text, err) = call(json!({ "op": "set_type_description", "space": "agency-base", "type": "DailySpend", "text": "Spend per day and market." }));
    assert!(!err && text.matches("DailySpend is shared:").count() == 1, "{}", text);
    let internal = lorefile::Workspace::open(&top).unwrap().internal().unwrap();
    assert!(internal.contains(&"client-initech".to_string()) && !internal.contains(&"agency-base".to_string()), "{:?}", internal);
    assert!(fs::read_to_string(top.join("client-initech/ontology.yaml")).unwrap().contains("space: agency-base"));
    a.server.stop().unwrap();
}

/// 0.4.32, New space's "Builds on": the new space's `ontology.yaml` builds on the spaces named, on the page and on a
/// branch; one the caller can't open, or that isn't there, is refused; the page marks an internal choice.
#[test]
fn a_new_space_builds_on_the_spaces_named() {
    if !has_git() {
        return;
    }
    let a = start("builds-on", false);
    let top = a.f.0.clone();
    a.dana.ok("/api/spaces", json!({ "name": "client-hooli", "builds_on": ["acme-base"] }));
    let man = fs::read_to_string(top.join("client-hooli/ontology.yaml")).unwrap();
    assert!(man.contains("space: acme-base"), "{}", man);
    let (s, j) = a.dana.post("/api/spaces", json!({ "name": "client-x", "builds_on": ["nowhere"] }));
    assert!(s == 400 && j["error"].as_str().unwrap().contains("nothing to build on"), "{} {}", s, j);
    assert!(!top.join("client-x").exists());
    // Mo opens client-northwind only: acme-base isn't there, to him (and he may not make a space anyway)
    let (s, _) = a.mo.post("/api/spaces", json!({ "name": "client-y", "builds_on": ["acme-base"] }));
    assert!(s >= 400 && !top.join("client-y").exists());
    // on Priya's branch
    a.priya.ok("/api/structure/space", json!({ "name": "client-pied", "builds_on": ["acme-base"] }));
    assert!(fs::read_to_string(top.join("client-pied/ontology.yaml")).unwrap().contains("space: acme-base"));
    // from a template too: the template's own ontology.yaml on her branch builds on it (reviews of 0.4.32)
    a.priya.ok("/api/structure/space", json!({ "name": "client-tmpl", "from": "template:saas", "builds_on": ["acme-base"] }));
    let tmpl = show(&top.join("client-tmpl"), "drafts/priya:ontology.yaml");
    assert!(tmpl.contains("space: acme-base"), "{}", tmpl);
    let (s, j) = a.priya.post("/api/structure/space", json!({ "name": "client-z", "builds_on": ["nowhere"] }));
    assert!(s >= 400 && j.to_string().contains("nothing to build on"), "{} {}", s, j);
    // a space whose manifest is ontology.yml keeps one manifest when a shared base is split out of it
    put(&top, "client-yml/ontology.yml", "name: client-yml\nformat: 5\ndescription: A space with the other spelling.\n");
    put(&top, "client-yml/types/daily_spend.yaml", "entity: DailySpend\ndescription: Spend per day.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\n");
    put(&top, "client-yml/types/yml_spend.yaml", "entity: YmlSpend\nextends: DailySpend\ndescription: One customer's spend table.\n");
    let d = top.join("client-yml");
    git(&d, &["init", "-q", "-b", "main"]);
    fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "first"]);
    a.priya.ok("/api/structure/split", json!({ "space": "client-yml", "name": "yml-base", "names": names(&[("entity", "DailySpend")]), "as_base": true }));
    let yml = show(&d, "drafts/priya:ontology.yml");
    assert!(yml.contains("name: client-yml") && yml.contains("space: yml-base") && show(&d, "drafts/priya:ontology.yaml").is_empty(), "{}", yml);
    // the page marks an internal space in the list
    let page = a.dana.send("GET", "/", None).body;
    assert!(page.contains("internal: no customer key is made for a space that builds on it") && page.contains("Make it a shared base that"), "the page has Builds on and the split's checkbox");
    a.server.stop().unwrap();
}

/// 0.4.32 (reviews): when two of the old space's bases both bring what moves needs, neither alone is needed; the new
/// base takes the first listed that helps, and never a base that brings nothing it needs (the customer's own).
#[test]
fn a_shared_base_takes_only_the_bases_that_help() {
    if !has_git() {
        return;
    }
    let f = acme("base-two");
    let market = "entity: Market\ndescription: A country.\nproperties:\n  market_id: { type: string, key: true, description: Its code. }\n";
    space(&f.0, "own-x", &[("types/brand.yaml", "entity: XBrand\ndescription: One of X's brands.\nproperties:\n  brand_id: { type: string, key: true, description: Its id. }\n")]);
    space(&f.0, "pack-a", &[("types/market.yaml", market)]);
    space(&f.0, "pack-b", &[("types/market.yaml", market)]);
    space(&f.0, "client-x", &[
        ("ontology.yaml", "name: client-x\nformat: 5\ndescription: X's numbers.\nuses:\n  - { space: own-x }\n  - { space: pack-a }\n  - { space: pack-b }\n"),
        ("types/daily_spend.yaml", "entity: DailySpend\ndescription: Spend per day and market.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\n  market_id: { type: string, description: The market. }\nrelationships:\n  in_market: { to: Market, cardinality: many-to-one, via: market_id, description: Where it was spent. }\n"),
        ("types/x_spend.yaml", "entity: XSpend\nextends: DailySpend\ndescription: X's spend table.\n"),
    ]);
    let a = start_in(f, false, None);
    let top = a.f.0.clone();
    a.priya.ok("/api/structure/split", json!({ "space": "client-x", "name": "x-base", "names": names(&[("entity", "DailySpend")]), "as_base": true }));
    let base = show(&top.join("x-base"), "drafts/priya:ontology.yaml");
    assert!(base.contains("space: pack-a") && !base.contains("own-x") && !base.contains("pack-b"), "{}", base);
    let man = show(&top.join("client-x"), "drafts/priya:ontology.yaml");
    assert!(man.contains("space: x-base") && man.contains("space: own-x") && man.contains("space: pack-b") && !man.contains("space: pack-a"), "{}", man);
    a.server.stop().unwrap();
}

/// 0.4.33 (the 0.4.32 re-checks): a split out base is refused when it would flip which base wins for the old space,
/// or would build on a space that is internal through another.
#[test]
fn a_shared_base_is_refused_when_it_would_flip_a_base_or_read_an_internal_one() {
    if !has_git() {
        return;
    }
    let f = acme("base-flip");
    let market = |who: &str| format!("entity: Market\ndescription: A country, as {} writes it.\nproperties:\n  market_id: {{ type: string, key: true, description: Its code. }}\n", who);
    let channel = "entity: Channel\ndescription: A paid channel.\nproperties:\n  channel_id: { type: string, key: true, description: Its id. }\n";
    let spend = "entity: DailySpend\ndescription: Spend per day and channel.\nproperties:\n  spend_id: { type: string, key: true, description: Its id. }\n  channel_id: { type: string, description: The channel. }\nrelationships:\n  on: { to: Channel, cardinality: many-to-one, via: channel_id, description: The channel. }\n";
    space(&f.0, "own-y", &[("types/market.yaml", &market("Y"))]);
    space(&f.0, "pack-x", &[("types/market.yaml", &market("X")), ("types/channel.yaml", channel)]);
    space(&f.0, "client-y", &[
        ("ontology.yaml", "name: client-y\nformat: 5\ndescription: Y's numbers.\nuses:\n  - { space: own-y }\n  - { space: pack-x }\n"),
        ("types/daily_spend.yaml", spend),
        ("types/y_spend.yaml", "entity: YSpend\nextends: DailySpend\ndescription: Y's spend table.\n"),
    ]);
    // pack-z builds on int-z, which is internal
    space(&f.0, "int-z", &[("types/secret.yaml", "entity: Secret\ndescription: The business's own.\nproperties:\n  secret_id: { type: string, key: true, description: Its id. }\n")]);
    space(&f.0, "pack-z", &[("ontology.yaml", "name: pack-z\nformat: 5\ndescription: Channels.\nuses:\n  - { space: int-z }\n"), ("types/channel.yaml", channel)]);
    space(&f.0, "client-z", &[
        ("ontology.yaml", "name: client-z\nformat: 5\ndescription: Z's numbers.\nuses:\n  - { space: pack-z }\n"),
        ("types/daily_spend.yaml", spend),
        ("types/z_spend.yaml", "entity: ZSpend\nextends: DailySpend\ndescription: Z's spend table.\n"),
    ]);
    lorefile::Workspace::open(&f.0).unwrap().set_internal("int-z", true, "Dana").unwrap();
    let a = start_in(f, false, None);
    let top = a.f.0.clone();
    // DailySpend needs pack-x (Channel); client-y reads Market from own-y today, and would read pack-x's
    let (s, j) = a.priya.post("/api/structure/split", json!({ "space": "client-y", "name": "y-base", "names": names(&[("entity", "DailySpend")]), "as_base": true }));
    let said = j.to_string();
    assert!(s >= 400 && said.contains("reads the entity Market from space own-y today") && said.contains("would read space pack-x's instead"), "{} {}", s, said);
    assert!(!top.join("y-base").exists());
    // DailySpend needs pack-z, which builds on internal int-z
    let (s, j) = a.priya.post("/api/structure/split", json!({ "space": "client-z", "name": "z-base", "names": names(&[("entity", "DailySpend")]), "as_base": true }));
    assert!(s >= 400 && j.to_string().contains("it would build on pack-z, which is internal"), "{} {}", s, j);
    a.server.stop().unwrap();
}
