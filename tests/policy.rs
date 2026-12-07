//! Origin and policy (preview `origin-policy@1`, #76), through the library an app uses and the page:
//! `origin` filled from who proposed a decision (an agent can't write `person`), a web-origin change
//! a space denies waiting with the reason (`Waiting::blocked`, the review card), a 2-approver change
//! accepted "1 of 2", the same person refused, a second person writing it, a person's own page edit
//! landing with `origin: person`, and a check's verdict the same with any policy. Every space here is
//! made up (Acme Shop, whose agent reads supplier web pages).

use lorefile::{Change, Decider, Error, Note, Space};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dir(PathBuf);
impl Dir {
    fn new(tag: &str, files: &[(&str, &str)]) -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-policy-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        for (rel, text) in files {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Dir(d)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SUPPLIER: &str = "entity: Supplier\ndescription: Someone Acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: The id. }\n  bank_account: { type: string, description: Where Acme pays them. }\n  email: { type: string, description: Who to write to. }\n";
const ORDER: &str = "entity: Order\ndescription: One purchase from a supplier.\nproperties:\n  order_id: { type: string, key: true }\n  total: { type: number, description: What it cost. }\n";

fn acme(tag: &str, policy: &str) -> Dir {
    Dir::new(tag, &[("ontology.yaml", &format!("name: acme\nformat: 5\npreview: [origin-policy]\n{}", policy)), ("types/supplier.yaml", SUPPLIER), ("types/order.yaml", ORDER)])
}

const TWO: &str = "policy:\n  - when: { entity: Supplier, fields: [bank_account] }\n    approvers: 2\n";
const NO_WEB: &str = "policy:\n  - when: { origin: web }\n    deny: true\n";

/// The agent's op that learns a new bank account from a supplier's web page.
fn bank_from_the_web() -> Change {
    Change::ops([json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "Where Acme pays them: the account on their bank page.", "decided": { "by": "Sam", "at": "2026-12-07", "source": { "kind": "url", "link": "https://supplier.example/bank" }, "statement": "Blue Supplies changed their bank account." } })])
}

fn propose(space: &Space, change: &Change) {
    space.propose(change, &Note::new("Learned from the supplier's page").from_agent("restock")).unwrap();
}

#[test]
fn two_approvers_make_the_first_accept_1_of_2_and_a_second_person_writes_it() {
    let d = acme("two", TWO);
    let space = Space::load(d.path()).unwrap();
    propose(&space, &bank_from_the_web());
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].acceptable, "{:?}", waiting[0].blocked);
    assert_eq!(waiting[0].detail["policy"]["words"], "Policy 1: a change to Supplier.bank_account needs 2 approvers. None of 2 yet.", "{}", waiting[0].detail);
    // Sam: 1 of 2, nothing written, still waiting
    let first = space.accept(&waiting[0], &Decider::person("Sam")).unwrap();
    assert!(!first.written && first.commit.is_none() && first.files.is_empty(), "{:?}", first);
    let a = first.approvals.expect("approvals");
    assert_eq!((a.have, a.need), (1, 2));
    assert_eq!(first.summary, "Approved by Sam: 1 of 2. It waits for 1 more person.");
    assert!(!d.read("types/supplier.yaml").contains("bank page"), "nothing written yet");
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 1, "still pending");
    assert_eq!(waiting[0].detail["policy"]["words"], "Policy 1: a change to Supplier.bank_account needs 2 approvers. 1 of 2: Sam.", "{}", waiting[0].detail);
    // the activity says who approved
    let log = fs::read_to_string(d.path().join(".lorefile/activity.jsonl")).unwrap_or_default();
    assert!(log.contains("Sam approved") && log.contains("(1 of 2)"), "{}", log);
    // Sam again: refused, nothing changes
    match space.accept(&waiting[0], &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert!(message.starts_with("Sam has already approved this.") && message.contains("1 of 2 so far: Sam"), "{}", message),
        other => panic!("{:?}", other),
    }
    // Priya: the second different person, so it is written
    let second = space.accept(&waiting[0], &Decider::person("Priya")).unwrap();
    assert!(second.written, "{:?}", second);
    let a = second.approvals.expect("approvals");
    assert_eq!((a.have, a.need), (2, 2));
    let text = d.read("types/supplier.yaml");
    assert!(text.contains("bank page") && text.contains("origin: web"), "{}", text);
    assert!(space.proposals().unwrap().is_empty());
}

#[test]
fn a_web_origin_a_space_denies_waits_with_the_reason_and_a_person_can_make_it_their_own() {
    let d = acme("deny", NO_WEB);
    let space = Space::load(d.path()).unwrap();
    propose(&space, &bank_from_the_web());
    let waiting = space.proposals().unwrap();
    let why = "Policy 1: a change from a web origin may not land in this space by Accept. A person can make it their own decision by editing it on the page.";
    assert!(!waiting[0].acceptable);
    assert_eq!(waiting[0].blocked.as_deref(), Some(why));
    assert_eq!(waiting[0].detail["policy"]["words"], why);
    match space.accept(&waiting[0], &Decider::person("Sam")) {
        Err(Error::Refused { message }) => assert_eq!(message, why),
        other => panic!("{:?}", other),
    }
    assert_eq!(space.proposals().unwrap().len(), 1, "it waits; it never vanishes");
    // the same fact with no web source is a run origin: the policy lets it through
    propose(&space, &Change::ops([json!({ "op": "set_property_description", "type": "Supplier", "property": "email", "text": "Who to write to: their accounts team.", "decided": { "by": "Sam", "at": "2026-12-07", "statement": "Write to their accounts team." } })]));
    let waiting = space.proposals().unwrap();
    let run = waiting.iter().find(|w| w.acceptable).expect("the run-origin one is acceptable");
    space.accept(run, &Decider::person("Sam")).unwrap();
    assert!(d.read("types/supplier.yaml").contains("origin: run"), "{}", d.read("types/supplier.yaml"));
}

#[test]
fn an_agent_can_not_write_a_person_origin_and_no_origin_without_the_preview() {
    let d = acme("forged", NO_WEB);
    let space = Space::load(d.path()).unwrap();
    for word in ["person", "system"] {
        let change = Change::ops([json!({ "op": "add_decision", "kind": "entity", "name": "Supplier", "decided": { "by": "Sam", "at": "2026-12-07", "statement": "Suppliers are paid monthly.", "origin": word } })]);
        match space.propose(&change, &Note::new("x").from_agent("restock")) {
            Err(Error::Refused { message }) => assert!(message.contains(&format!("`origin: {}` on a decision", word)) && message.contains("an agent can't write it"), "{}", message),
            other => panic!("{}: {:?}", word, other),
        }
    }
    assert!(space.proposals().unwrap().is_empty());
    // a space without the preview: no origin is written, and a hand-written one is E037
    let plain = Dir::new("plain", &[("ontology.yaml", "name: acme\nformat: 5\n"), ("types/supplier.yaml", SUPPLIER), ("types/order.yaml", ORDER)]);
    let space = Space::load(plain.path()).unwrap();
    propose(&space, &bank_from_the_web());
    let w = space.proposals().unwrap();
    space.accept(&w[0], &Decider::person("Sam")).unwrap();
    assert!(!plain.read("types/supplier.yaml").contains("origin"), "{}", plain.read("types/supplier.yaml"));
    fs::write(plain.path().join("types/supplier.yaml"), SUPPLIER.replace("bank_account: { type: string, description: Where Acme pays them. }", "bank_account: { type: string, description: Where Acme pays them., decided: [{ by: Sam, at: 2026-12-07, statement: Paid by transfer., origin: web }] }")).unwrap();
    let report = Space::load(plain.path()).unwrap().validate();
    assert!(report.diagnostics().iter().any(|x| x.code == "E037" && x.message.contains("`origin:` on decision")), "{:?}", report.diagnostics().iter().map(|x| format!("{} {}", x.code, x.message)).collect::<Vec<_>>());
}

#[test]
fn a_policy_never_changes_a_verdict() {
    // the same check, with and without a policy that denies everything
    let rule = ("constraints/orders.yaml", "constraints:\n  - id: ORD-001\n    name: An order costs something\n    applies_to: Order\n    rule: total > 0\n    severity: block\n");
    let action = ("actions/pay.yaml", "action: pay_order\ndescription: Pay a supplier's order.\ninputs: { order: Order }\n");
    let with = Dir::new("verdict-with", &[("ontology.yaml", "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: {}\n    deny: true\n"), ("types/supplier.yaml", SUPPLIER), ("types/order.yaml", ORDER), rule, action]);
    let without = Dir::new("verdict-without", &[("ontology.yaml", "name: acme\nformat: 5\n"), ("types/supplier.yaml", SUPPLIER), ("types/order.yaml", ORDER), rule, action]);
    let check = |d: &Dir| Space::load(d.path()).unwrap().check("pay_order", &lorefile::Inputs::new().set("order", json!({ "order_id": "o1", "total": 0 }))).unwrap();
    let (a, b) = (check(&with), check(&without));
    assert_eq!((a.verdict, &a.summary), (b.verdict, &b.summary));
    // and validate says what the empty `when` does
    let report = Space::load(with.path()).unwrap().validate();
    assert!(report.diagnostics().iter().any(|x| x.code == "W167" && x.message.contains("matches every change an agent proposes")), "{:?}", report.diagnostics().iter().map(|x| format!("{} {}", x.code, x.message)).collect::<Vec<_>>());
}

/// A person's own edit on the page is a person origin, and no policy holds it: the fact a policy
/// denied an agent lands when a person makes it their own decision.
#[cfg(feature = "cli")]
#[test]
fn a_persons_own_page_edit_lands_with_a_person_origin() {
    use std::io::{Read, Write};
    let d = acme("page", NO_WEB);
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["serve", "--dir", d.path().to_str().unwrap(), "--host", "127.0.0.1", "--port", "8465", "--no-auth", "--allow-edit", "--no-examples", "--no-commit-edits"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline && std::net::TcpStream::connect(("127.0.0.1", 8465)).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let body = json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "Where Acme pays them: the account Sam checked by phone.", "decided": { "by": "Sam", "at": "2026-12-07", "source": { "kind": "url", "link": "https://supplier.example/bank" }, "statement": "Sam checked the new account by phone." }, "by": "Sam" }).to_string();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", 8465)).unwrap();
    write!(s, "POST /api/patch HTTP/1.1\r\nHost: 127.0.0.1:8465\r\nConnection: close\r\nContent-Type: application/json\r\nX-Lorefile: write\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let _ = child.kill();
    let _ = child.wait();
    assert!(out.starts_with("HTTP/1.1 200"), "{}", out);
    let text = d.read("types/supplier.yaml");
    assert!(text.contains("origin: person") && text.contains("checked by phone"), "{}", text);
}
