//! The review's Picture tab (0.4.13, issue 139), end to end with the real binary: a suggestion of 13
//! changes (two new areas, six entities, five links, one link reaching into the other area and one to an
//! entity already in the space) comes with its picture: the sections "Accept this section only" takes,
//! with what each needs from another, its cards and connections, and the entity already there in grey.
//! The old fields stay as they were. "Accept this section only" is the review's own accept by area: a
//! section that points into another is refused alone and names the two to take together; the other
//! is written alone, and what points into it waits until it is accepted too. A run's claims are never
//! taken by section. A card's own changes come one entity at a time (`/changes?of=`).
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

fn scratch(tag: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-review-picture-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".lorefile" || name == ".git" {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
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

fn serve(root: &Path, port: u16) -> Server {
    let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"])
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
    // a chunk is so many bytes, and may end inside a character: the body is put together as bytes first
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).into_owned();
    let body = bytes.get(at + 4..).unwrap_or(&[]);
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_vec() };
    let rest = String::from_utf8_lossy(&rest).into_owned();
    (status, serde_json::from_str(&rest).unwrap_or(Json::String(rest)))
}

fn dechunk(body: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), body);
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    out
}

fn page(port: u16, path: &str, who: &str, body: Json) -> (u16, Json) {
    http(port, "POST", path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who)], Some(&body))
}

fn page_get(port: u16, path: &str, who: &str) -> Json {
    let (s, j) = http(port, "GET", path, &[("X-Lorefile-Me", who)], None);
    assert_eq!(s, 200, "{} {}", path, j);
    j
}

/// An agent over stdio: `initialize`, then one tool call; its result's text.
fn agent(root: &Path, name: &str, args: Json) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", root.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Claude Code","version":"1"}}})).unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let line = String::from_utf8_lossy(&out.stdout).lines().nth(1).unwrap_or("").to_string();
    serde_json::from_str::<Json>(&line).unwrap()["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

/// The 13 changes, as `scripts/review-fixture.py` makes them: Purchasing points into Suppliers once.
fn thirteen() -> Json {
    let p = |key: &str, rest: Json| -> Json {
        let mut m = rest.as_object().cloned().unwrap_or_default();
        m.insert(key.to_string(), json!({ "type": "string", "key": true }));
        Json::Object(m)
    };
    json!({ "reason": "Add suppliers and purchasing.", "ops": [
        { "op": "add_area", "name": "Suppliers", "description": "The companies we buy from." },
        { "op": "add_area", "name": "Purchasing", "description": "Purchase orders and their lines." },
        { "op": "add_type", "name": "Supplier", "domain": "Suppliers", "description": "A company we buy goods from.", "properties": p("supplier_id", json!({ "name": "string", "tax_id": { "type": "string", "description": "Checked before the first order" } })) },
        { "op": "add_type", "name": "SupplierContact", "domain": "Suppliers", "description": "A person we talk to at a supplier.", "properties": p("contact_id", json!({ "supplier_id": "string", "name": "string" })) },
        { "op": "add_type", "name": "SupplierCertificate", "domain": "Suppliers", "description": "A certificate a supplier holds.", "properties": { "supplier_id": "string", "standard": "string" } },
        { "op": "add_type", "name": "PurchaseOrder", "domain": "Purchasing", "description": "An order we place with one supplier.", "properties": p("po_id", json!({ "supplier_id": "string", "ordered_on": "date" })) },
        { "op": "add_type", "name": "PurchaseOrderLine", "domain": "Purchasing", "description": "One variant and quantity on a purchase order.", "properties": p("line_id", json!({ "po_id": "string", "quantity": "integer" })) },
        { "op": "add_type", "name": "SupplyContract", "domain": "Purchasing", "description": "The terms a supplier agreed to.", "properties": p("contract_id", json!({ "supplier_id": "string" })) },
        { "op": "add_relationship", "type": "SupplierContact", "name": "works_for", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier this person works for." },
        { "op": "add_relationship", "type": "SupplierCertificate", "name": "held_by", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier holding it." },
        { "op": "add_relationship", "type": "PurchaseOrder", "name": "placed_with", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier the order goes to." },
        { "op": "add_relationship", "type": "PurchaseOrderLine", "name": "part_of", "to": "PurchaseOrder", "cardinality": "many-to-one", "description": "The order this line is on." },
        { "op": "add_relationship", "type": "PurchaseOrderLine", "name": "orders", "to": "Variant", "cardinality": "many-to-one", "description": "The variant being bought." }
    ] })
}

/// Whether any YAML file of the space says this.
fn space_says(dir: &Path, needle: &str) -> bool {
    fn walk(d: &Path, needle: &str) -> bool {
        fs::read_dir(d).map(|r| r.flatten().any(|e| {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                return false;
            }
            if p.is_dir() { walk(&p, needle) } else { p.extension().map(|x| x == "yaml").unwrap_or(false) && fs::read_to_string(&p).map(|t| t.contains(needle)).unwrap_or(false) }
        })).unwrap_or(false)
    }
    walk(dir, needle)
}

fn section<'a>(rv: &'a Json, key: &str) -> &'a Json {
    rv["picture"]["sections"].as_array().unwrap().iter().find(|s| s["key"] == key).unwrap_or_else(|| panic!("no section {} in {}", key, rv["picture"]))
}

fn card<'a>(rv: &'a Json, name: &str) -> &'a Json {
    rv["picture"]["cards"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no card {} in {}", name, rv["picture"]))
}

#[test]
fn a_suggestion_comes_with_its_picture_and_the_old_fields_as_they_were() {
    let s = scratch("picture");
    let root = s.join("spaces");
    let dir = root.join("shop");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &dir);
    let srv = serve(&root, 7947);
    let port = srv.port;
    let said = agent(&root, "propose_patch", thirteen());
    let id = serde_json::from_str::<Json>(&said).unwrap_or(Json::Null)["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", said)).to_string();
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Sam");
    // the old answer, as it was
    assert!(rv.get("large").is_none(), "13 changes are shown whole: {}", rv["large"]);
    assert_eq!(rv["changes"].as_array().unwrap().len(), 13);
    for k in ["headline", "counts", "files", "questions", "notes", "fingerprint", "context", "decided"] {
        assert!(rv.get(k).is_some(), "{} is still there", k);
    }
    assert_eq!(rv["can"]["accept"], true);
    // the new fields: the sections Accept this section only takes, what each needs, the cards and connections
    assert_eq!(rv["can"]["groups"], true, "{}", rv["can"]);
    assert_eq!(rv["accepted_groups"], json!([]));
    let p = &rv["picture"];
    let keys: Vec<&str> = p["sections"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(keys.len(), 2, "{:?}", keys);
    assert!(keys.contains(&"area:Purchasing") && keys.contains(&"area:Suppliers"));
    let purchasing = section(&rv, "area:Purchasing");
    assert_eq!(purchasing["op"], "add");
    assert_eq!(purchasing["description"], "Purchase orders and their lines.");
    assert_eq!(purchasing["needs"][0]["key"], "area:Suppliers", "a link points into Suppliers: {}", purchasing);
    assert_eq!(purchasing["take"], json!(["area:Purchasing", "area:Suppliers"]));
    assert_eq!(section(&rv, "area:Suppliers")["needs"], json!([]));
    assert_eq!(section(&rv, "area:Suppliers")["cards"], 3);
    // six new cards in their sections, and Variant, already there, grey: the other end of `orders`
    let new: Vec<&str> = p["cards"].as_array().unwrap().iter().filter(|c| c["op"] == "add").map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(new.len(), 6, "{:?}", new);
    assert_eq!(card(&rv, "PurchaseOrder")["section"], "area:Purchasing");
    assert_eq!(card(&rv, "PurchaseOrder")["key"], "po_id");
    assert_eq!(card(&rv, "SupplierCertificate")["key"], Json::Null, "no key column yet");
    let variant = card(&rv, "Variant");
    assert_eq!((variant["op"].as_str(), variant["section"].as_str(), variant["why"].as_str()), (Some("same"), Some(""), Some("end")));
    assert_eq!(variant["area"], "Catalogue & stock");
    let links = p["links"].as_array().unwrap();
    assert_eq!(links.iter().filter(|l| l["op"] == "add").count(), 5);
    let placed = links.iter().find(|l| l["name"] == "placed_with").unwrap();
    assert_eq!((placed["from"].as_str(), placed["to"].as_str(), placed["label"].as_str(), placed["cardinality"].as_str()), (Some("PurchaseOrder"), Some("Supplier"), Some("placed with"), Some("many-to-one")));
    // one card's own changes, for its notes: its entity first, then its connections
    let of = page_get(port, &format!("/api/proposals/{}/changes?of=PurchaseOrderLine", id), "Sam");
    let kinds: Vec<(&str, &str)> = of["changes"].as_array().unwrap().iter().map(|c| (c["kind"].as_str().unwrap(), c["name"].as_str().unwrap())).collect();
    assert_eq!(kinds[0], ("entity", "PurchaseOrderLine"), "{:?}", kinds);
    assert!(kinds.contains(&("link", "PurchaseOrderLine.part_of")) && kinds.contains(&("link", "PurchaseOrderLine.orders")), "{:?}", kinds);
    let into = page_get(port, &format!("/api/proposals/{}/changes?of=PurchaseOrder", id), "Sam");
    assert!(into["changes"].as_array().unwrap().iter().any(|c| c["name"] == "PurchaseOrderLine.part_of"), "a connection that reaches it is in its notes too: {}", into);
    // the page draws it, and the cards of a large review still come by group as before
    let (status, html) = http(port, "GET", "/", &[], None);
    assert_eq!(status, 200);
    assert!(html.as_str().map(|h| h.contains("function pcLayout(M, o)") && h.contains("Accept this section only")).unwrap_or(false));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn accept_this_section_only_takes_one_area_and_what_points_into_another_waits() {
    let s = scratch("section");
    let root = s.join("spaces");
    let dir = root.join("shop");
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ecommerce"), &dir);
    let srv = serve(&root, 7948);
    let port = srv.port;
    let said = agent(&root, "propose_patch", thirteen());
    let id = serde_json::from_str::<Json>(&said).unwrap_or(Json::Null)["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", said)).to_string();
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Sam");
    let seen = rv["fingerprint"].clone();
    // Purchasing alone: refused, nothing written, and the answer names the two to take together
    let (status, r) = page(port, "/api/proposals/accept_group", "Sam", json!({ "id": id, "groups": ["area:Purchasing"], "seen": seen }));
    assert_eq!(status, 409, "{}", r);
    assert_eq!(r["take"], json!(["area:Purchasing", "area:Suppliers"]), "{}", r);
    assert!(r["error"].as_str().unwrap().contains("Suppliers"), "{}", r["error"]);
    assert!(!space_says(&dir, "PurchaseOrder") && !space_says(&dir, "Supplier"), "nothing was written");
    // Suppliers alone: written, and Purchasing (with its connection into Suppliers) waits
    let (status, r) = page(port, "/api/proposals/accept_group", "Sam", json!({ "id": id, "groups": ["area:Suppliers"], "seen": seen }));
    assert_eq!(status, 200, "{}", r);
    assert!(r["summary"].as_str().unwrap().starts_with("Accepted Suppliers"), "{}", r["summary"]);
    assert!(r["summary"].as_str().unwrap().contains("7 of its changes still wait"), "{}", r["summary"]);
    assert!(space_says(&dir, "entity: Supplier") || space_says(&dir, "- entity: Supplier"), "Supplier is in the space");
    assert!(!space_says(&dir, "PurchaseOrder"), "Purchasing waits");
    let (ok, out) = {
        let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    assert!(ok, "the space is valid with one section in: {}", out);
    // the review of what is left: one section, needing nothing now; Supplier is already there
    let rv2 = page_get(port, &format!("/api/proposals/{}/review", id), "Sam");
    assert_eq!(rv2["status"], "pending");
    assert_eq!(rv2["changes"].as_array().unwrap().len(), 7, "{}", rv2["headline"]);
    assert_eq!(rv2["accepted_groups"].as_array().unwrap().len(), 1);
    assert_eq!(rv2["accepted_groups"][0]["groups"], json!(["area:Suppliers"]));
    let keys: Vec<&str> = rv2["picture"]["sections"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["area:Purchasing"]);
    assert_eq!(section(&rv2, "area:Purchasing")["needs"], json!([]));
    assert_eq!(card(&rv2, "Supplier")["op"], "same", "now in the space, drawn grey");
    assert_eq!(rv2["can"]["groups"], true);
    // and Purchasing alone now: the whole suggestion is accepted, area by area
    let (status, r) = page(port, "/api/proposals/accept_group", "Sam", json!({ "id": id, "groups": ["area:Purchasing"], "seen": rv2["fingerprint"] }));
    assert_eq!(status, 200, "{}", r);
    assert!(r["summary"].as_str().unwrap().contains("Nothing of it is left waiting"), "{}", r["summary"]);
    let rv3 = page_get(port, &format!("/api/proposals/{}/review", id), "Sam");
    assert_eq!(rv3["status"], "accepted");
    assert_eq!(rv3["decided"]["accepted_by"], "Sam");
    assert!(space_says(&dir, "PurchaseOrderLine"));
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_runs_claims_are_never_accepted_by_section() {
    // an agent's run (`learn_run`) with the user's answers: one proposal that waits for a person
    let s = scratch("run");
    let root = s.join("spaces");
    let dir = root.join("news");
    for (rel, text) in [
        ("ontology.yaml", "name: news\nversion: 0.1.0\nformat: 5\ndescription: A weekly newsletter.\n"),
        ("types/draft.yaml", "entity: Draft\ndescription: A newsletter being written.\nproperties:\n  draft_id: { type: string, key: true }\n  list_size: integer\n"),
        ("actions/send_newsletter.yaml", "action: send_newsletter\ndescription: Send the week's newsletter.\ninputs:\n  draft: Draft\napprovals: [{ by: Editor }]\n"),
    ] {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    let srv = serve(&root, 7946);
    let port = srv.port;
    let said = agent(&root, "learn_run", json!({
        "run_name": "weekly newsletter, 5 Dec", "run_at": "2026-11-28",
        "steps": [{ "n": 14, "action": "send_newsletter", "result": "Refused: lists over 500 need approval" }, { "n": 22, "action": "observe", "result": "Draft saved automatically" }],
        "claims": [
            { "op": "add_constraint", "applies_to": "send_newsletter", "name": "Large lists need approval", "rule": "draft.list_size <= 500", "severity": "block", "rationale": "Big sends go to the manager first.", "evidence_step": 14 },
            { "op": "set_type_description", "type": "Draft", "text": "A newsletter being written. It autosaves.", "evidence_step": 22 }
        ],
        "answers": { "by": "Sam", "confirmed": [1] },
        "reason": "Learned during the weekly newsletter run."
    }));
    let id = serde_json::from_str::<Json>(&said).unwrap_or(Json::Null)["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", said)).to_string();
    // the review offers no section accept
    let rv = page_get(port, &format!("/api/proposals/{}/review", id), "Priya");
    assert!(rv.get("run").is_some(), "a run's review: {}", rv);
    assert_eq!(rv["can"]["groups"], false, "{}", rv["can"]);
    // and the server refuses one, posted with the page's own headers, writing nothing
    let groups: Vec<String> = rv["picture"]["sections"].as_array().map(|a| a.iter().filter_map(|s| s["key"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    let groups = if groups.is_empty() { vec!["area:Other".to_string()] } else { groups };
    let before = fs::read_to_string(dir.join("types/draft.yaml")).unwrap();
    let (status, r) = page(port, "/api/proposals/accept_group", "Priya", json!({ "id": id, "groups": groups, "seen": rv["fingerprint"] }));
    assert_eq!(status, 409, "{}", r);
    assert!(r["error"].as_str().unwrap_or("").contains("run's claims are accepted from its review as a whole"), "{}", r);
    assert!(r.get("written").map(|w| w != true).unwrap_or(true), "{}", r);
    assert_eq!(fs::read_to_string(dir.join("types/draft.yaml")).unwrap(), before, "nothing was written");
    assert!(!space_says(&dir, "Large lists need approval") && !space_says(&dir, "decided:"), "no claim and no decision in the space");
    assert_eq!(page_get(port, &format!("/api/proposals/{}/review", id), "Priya")["status"], "pending", "it still waits, whole");
    drop(srv);
    let _ = fs::remove_dir_all(&s);
}

#[test]
fn a_draft_or_a_run_is_not_offered_by_section() {
    // the page offers "Accept this section only" where `can.groups` says so: never on a proposal the
    // review can't take by area (a person's draft is accepted whole; a run's Accept checks what the
    // person saw another way). Read from the source, where the rule is written once.
    let src = include_str!("../src/review/big.rs");
    let at = src.find("pub fn by_group(").expect("by_group");
    let body = &src[at..at + src[at..].find("\n}").unwrap()];
    for want in ["p.kind != crate::asks::DRAFT", "p.run.is_none()", "!b.replayed", "b.stale.is_none()"] {
        assert!(body.contains(want), "{} in {}", want, body);
    }
}
