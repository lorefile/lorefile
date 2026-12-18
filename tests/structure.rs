//! Changing a workspace's spaces on your branch (specs/2026-12-18-changing-spaces-on-your-branch.md), over HTTP.
//!
//! The made-up agency acme serves one folder of spaces, each with its own history. Dana owns the server; Priya and
//! Lee open every space as Editors; Sam edits `client-globex` only; Kit reads every space; Mo reads
//! `client-northwind` only. Priya splits `client-globex` into itself (renamed "Globex US") and a new `globex-eu`
//! over a week, while Sam keeps editing `client-globex` on main.
#![cfg(feature = "serve")]

use lorefile::{Access, Role, ServeOptions, Server, Team};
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
    let f = acme(tag);
    let team = Team::open(&f.0).unwrap();
    let priya = team.add_with("Priya", &Access::every(Role::Editor)).unwrap();
    let lee = team.add_with("Lee", &Access::every(Role::Editor)).unwrap();
    let sam = team.add_with("Sam", &Access::only([("client-globex", Role::Editor)])).unwrap();
    let kit = team.add_with("Kit", &Access::every(Role::Reader)).unwrap();
    let mo = team.add_with("Mo", &Access::only([("client-northwind", Role::Reader)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).require_review(review)).unwrap();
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
    assert!(stub.contains("use: globex-eu:entity:Order") && stub.contains("Moved to globex-eu."), "{}", stub);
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
    assert!(stub.contains("use: globex-eu:entity:Order"), "the stub stays: {}", stub);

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
    assert!(show(&globex, "main:types/order.yaml").contains("use: globex-eu:entity:Order"), "a retired stub stays in client-globex");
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
    // Kit reads every space
    let (s, j) = a.kit.post("/s/client-globex/api/structure/move", json!({ "to": "acme-base", "names": names(&[("entity", "Region")]) }));
    assert_eq!(s, 409, "{}", j);
    assert!(j["error"].as_str().unwrap().contains("Kit can't suggest in client-globex"), "{}", j);
    // Mo reads client-northwind only and may not make a space
    let (s, j) = a.mo.post("/api/structure/space", json!({ "name": "mo-space" }));
    assert_eq!(s, 409, "{}", j);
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
