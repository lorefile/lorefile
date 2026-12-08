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
    let a = first.approvers.expect("approvers");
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
    let a = second.approvers.expect("approvers");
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
    assert!(report.diagnostics().iter().any(|x| x.code == "W169" && x.message.contains("matches every change an agent proposes")), "{:?}", report.diagnostics().iter().map(|x| format!("{} {}", x.code, x.message)).collect::<Vec<_>>());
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

// ---------------- 0.4.4 review fixes ----------------

/// One MCP session over stdio, edits on when asked: each call's reply text and whether it was an error.
#[cfg(feature = "cli")]
fn mcp(dir: &Path, edit: bool, calls: &[(&str, serde_json::Value)]) -> Vec<(String, bool)> {
    use std::io::Write;
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--no-history"];
    if edit {
        args.push("--allow-edit");
    }
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .map(|r| (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"].as_bool().unwrap_or(false)))
        .collect()
}

/// Whether a propose answer says it wrote the change.
#[cfg(feature = "cli")]
fn written(text: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|j| j["written"].as_bool())
}

/// Blocker 1 of the 0.4.4 review: an agent that could take an entry out of `policy:` could then make
/// the change it guarded. Any change to `policy:` waits for a person, with edits on (held, nothing
/// written) and without (queued, and the card says it changes the policy).
#[cfg(feature = "cli")]
#[test]
fn a_change_to_the_policy_always_waits_for_a_person() {
    let d = acme("take-out", TWO);
    let manifest = d.read("ontology.yaml");
    let without = "name: acme\nformat: 5\npreview: [origin-policy]\n";
    let weaker = format!("{}policy:\n  - when: {{ entity: Supplier, fields: [email] }}\n    approvers: 2\n", without);
    let stricter = format!("{}  - when: {{ origin: web }}\n    deny: true\n", manifest);
    let r = mcp(
        d.path(),
        true,
        &[
            ("propose_change", json!({ "file": "ontology.yaml", "content": without, "reason": "tidy the manifest" })),
            ("propose_change", json!({ "file": "ontology.yaml", "content": weaker })),
            ("propose_change", json!({ "file": "ontology.yaml", "content": stricter })),
            ("propose_patch", json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "An agent rewrote this with nobody approving." })),
        ],
    );
    for (i, (text, err)) in r.iter().take(3).enumerate() {
        assert!(!err && written(text) == Some(false) && text.contains("it changes the space's policy (only a person changes which changes need more than one click)"), "{}: {}", i, text);
    }
    assert!(written(&r[3].0) == Some(false) && r[3].0.contains("Policy 1: a change to Supplier.bank_account needs 2 approvers"), "{}", r[3].0);
    assert_eq!(d.read("ontology.yaml"), manifest, "the policy is as it was");
    assert!(!d.read("types/supplier.yaml").contains("nobody approving"));
    // a space with no policy yet: adding one waits too
    let plain = acme("add", "");
    let r = mcp(plain.path(), true, &[("propose_change", json!({ "file": "ontology.yaml", "content": format!("name: acme\nformat: 5\npreview: [origin-policy]\n{}", NO_WEB) }))]);
    assert!(written(&r[0].0) == Some(false) && r[0].0.contains("it changes the space's policy"), "{}", r[0].0);
    // without edits: queued, and the card says what Accept would do to the policy
    let d = acme("take-out-queued", TWO);
    let r = mcp(d.path(), false, &[("propose_change", json!({ "file": "ontology.yaml", "content": without }))]);
    assert!(written(&r[0].0) == Some(false) && r[0].0.contains("queued"), "{}", r[0].0);
    let waiting = Space::load(d.path()).unwrap().proposals().unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].detail["notes"].to_string().contains("This takes the space's policy out: no change will need more than one person"), "{}", waiting[0].detail["notes"]);
    // its headline and its line in the list say it takes the policy out, never "changes nothing in
    // meaning" (re-check of lane D, 3); the commit an Accept makes takes the same headline
    assert_eq!(waiting[0].detail["headline"], "An agent wants to take out the space's policy", "{}", waiting[0].detail);
    assert_eq!(waiting[0].summary, "An agent wants to take out the space's policy");
    let record = fs::read_to_string(d.path().join(".lorefile/proposals").join(format!("{}.json", waiting[0].id))).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&record).unwrap()["summary"], "changed the space's policy", "{}", record);
    // one entry of two taken out: said as that
    let d = acme("one-of-two", &format!("{}  - when: {{ origin: web }}\n    deny: true\n", TWO));
    let r = mcp(d.path(), false, &[("propose_change", json!({ "file": "ontology.yaml", "content": format!("name: acme\nformat: 5\npreview: [origin-policy]\n{}", NO_WEB) }))]);
    assert!(written(&r[0].0) == Some(false), "{}", r[0].0);
    let waiting = Space::load(d.path()).unwrap().proposals().unwrap();
    assert_eq!(waiting[0].detail["headline"], "An agent wants to remove an entry from the space's policy", "{}", waiting[0].detail);
}

/// Blocker 2 of the 0.4.4 review: Lorefile works out an agent's origin from its sources, never from
/// the word it wrote. `origin: run` on a fact from a web page is still web, in an op (filled) and in
/// a whole file (refused); a `document` with a web link is a web page too.
#[test]
fn an_agents_own_origin_word_does_not_get_past_a_web_rule() {
    let d = acme("run-word", NO_WEB);
    let space = Space::load(d.path()).unwrap();
    let why = "Policy 1: a change from a web origin may not land in this space by Accept. A person can make it their own decision by editing it on the page.";
    // the agent says `run` on a fact from a supplier's web page
    let mut op = json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "Where Acme pays them: the account on their bank page.", "decided": { "by": "Sam", "at": "2026-12-07", "origin": "run", "source": { "kind": "url", "link": "https://supplier.example/bank" }, "statement": "Blue Supplies changed their bank account." } });
    propose(&space, &Change::ops([op.clone()]));
    // and a document whose link is a web address
    op["decided"] = json!({ "by": "Sam", "at": "2026-12-07", "source": { "kind": "document", "link": "https://supplier.example/bank" }, "statement": "Blue Supplies changed their bank account." });
    op["property"] = json!("email");
    op["text"] = json!("Who to write to, as their website says.");
    propose(&space, &Change::ops([op]));
    let waiting = space.proposals().unwrap();
    assert_eq!(waiting.len(), 2);
    for w in &waiting {
        assert!(!w.acceptable && w.blocked.as_deref() == Some(why), "{:?}", w.blocked);
    }
}

/// The whole-file route: an agent's `origin: run` on a fact from a web address is refused by name.
#[cfg(feature = "cli")]
#[test]
fn a_whole_file_with_an_origin_that_says_less_than_its_sources_is_refused() {
    let d = acme("run-file", NO_WEB);
    let text = SUPPLIER.replace("bank_account: { type: string, description: Where Acme pays them. }", "bank_account: { type: string, description: Where Acme pays them., decided: [{ by: Sam, at: 2026-12-07, origin: run, source: { kind: url, link: \"https://supplier.example/bank\" }, statement: Blue Supplies changed their bank account. }] }");
    let r = mcp(d.path(), true, &[("propose_change", json!({ "file": "types/supplier.yaml", "content": text }))]);
    assert!(r[0].1 && r[0].0.contains("`origin: run` on a decision whose source is a web address") && r[0].0.contains("Leave `origin` out, or write `web`"), "{}", r[0].0);
    assert_eq!(d.read("types/supplier.yaml"), SUPPLIER);
}

/// 0.4.4 review, D-2 (Vinay to confirm): a policy on a field guards its value too: an inline row's
/// value for it, and where its rows are read (`set_source`). A change to another field is not held.
#[test]
fn a_policy_on_a_field_guards_its_row_values_and_where_it_is_read() {
    let rows = format!("{}instances:\n  - {{ supplier_id: S1, bank_account: CH11 OLD, email: a@blue.example }}\n", SUPPLIER);
    let d = Dir::new("rows", &[("ontology.yaml", &format!("name: acme\nformat: 5\npreview: [origin-policy]\n{}", TWO)), ("types/supplier.yaml", &rows), ("types/order.yaml", ORDER), ("sources/erp.yaml", "connection: erp\nkind: bigquery\ndescription: The ERP.\n")]);
    let space = Space::load(d.path()).unwrap();
    let words = "Policy 1: a change to Supplier.bank_account needs 2 approvers. None of 2 yet.";
    let cases = [
        ("a changed account", json!({ "op": "set_row", "type": "Supplier", "key": "S1", "set": { "bank_account": "CH99 NEW FROM AN AGENT" } }), true),
        ("a new row with an account", json!({ "op": "set_row", "type": "Supplier", "key": "S2", "set": { "bank_account": "CH77 NEW ROW", "email": "b@red.example" } }), true),
        ("the account read from another column", json!({ "op": "set_source", "type": "Supplier", "connection": "erp", "table": "suppliers", "key": "supplier_id", "columns": { "bank_account": "iban_override" } }), true),
        ("only the email", json!({ "op": "set_row", "type": "Supplier", "key": "S1", "set": { "email": "new@blue.example" } }), false),
    ];
    for (what, op, guarded) in cases {
        propose(&space, &Change::ops([op]));
        let waiting = space.proposals().unwrap();
        assert_eq!(waiting.len(), 1, "{}", what);
        assert_eq!(waiting[0].detail["policy"].is_object(), guarded, "{}: {}", what, waiting[0].detail["policy"]);
        if guarded {
            assert_eq!(waiting[0].detail["policy"]["words"], words, "{}: {}", what, waiting[0].detail);
        }
        space.dismiss(&waiting[0], &Decider::person("Sam").reason("next case")).unwrap();
    }
}

/// 0.4.4 review, security 3 and S5: approvers are counted by name with punctuation, spaces and case
/// folded, so "Sam." is Sam; the change that lands keeps every approver's name: in the decision it
/// adds (`extra.approved_by`), the grade's note in trust.yaml and the activity line.
#[test]
fn two_approvers_are_two_names_and_both_are_kept() {
    let d = acme("two-names", TWO);
    let space = Space::load(d.path()).unwrap();
    propose(&space, &bank_from_the_web());
    let w = space.proposals().unwrap().remove(0);
    space.accept(&w, &Decider::person("Sam")).unwrap();
    for again in ["Sam.", "SAM", " s am "] {
        match space.accept(&w, &Decider::person(again)) {
            Err(Error::Refused { message }) => assert!(message.contains("has already approved this") && message.contains("1 of 2 so far: Sam"), "{}: {}", again, message),
            other => panic!("{}: {:?}", again, other),
        }
    }
    let done = space.accept(&w, &Decider::person("Priya")).unwrap();
    assert!(done.written && done.approvers.is_some_and(|a| (a.have, a.need) == (2, 2)), "{:?}", done);
    let file = d.read("types/supplier.yaml");
    assert!(file.contains("approved_by") && file.contains("- Sam") && file.contains("- Priya"), "{}", file);
    let trust = d.read("trust.yaml");
    assert!(trust.contains("Approved by Sam and Priya (Policy 1: a change to Supplier.bank_account needs 2 approvers)"), "{}", trust);
    let log = d.read(".lorefile/activity.jsonl");
    assert!(log.contains("(2 of 2, with Sam)"), "{}", log);
}

/// 0.4.4 review, S4: an entry that names an entity, a field or a definition the space doesn't have
/// guards nothing, and W169 says so, naming the entry.
#[test]
fn a_policy_entry_naming_what_the_space_lacks_is_w169() {
    let policy = "policy:\n  - when: { entity: Suplier, fields: [bank_account] }\n    approvers: 2\n  - when: { entity: Supplier, fields: [bank_acount] }\n    approvers: 2\n  - when: { kind: word, name: day rate }\n    deny: true\n  - when: { entity: Supplier, fields: [bank_account] }\n    approvers: 2\n";
    let d = acme("names", policy);
    let report = Space::load(d.path()).unwrap().validate();
    let w: Vec<String> = report.diagnostics().iter().filter(|x| x.code == "W169").map(|x| x.message.clone()).collect();
    assert_eq!(
        w,
        vec![
            "policy entry 1 names the entity `Suplier`, which this space doesn't have, so it matches nothing yet. Check the spelling.".to_string(),
            "policy entry 2 names the field `bank_acount` of Supplier, which Supplier doesn't have, so it guards nothing yet. Check the spelling.".to_string(),
            "policy entry 3 names `day rate`, which is no word here, so it matches nothing yet. Check the spelling.".to_string(),
        ],
        "{:?}",
        report.diagnostics().iter().map(|x| format!("{} {}", x.code, x.message)).collect::<Vec<_>>()
    );
}

/// 0.4.4 review, S6: a typo inside `policy:` is one E001; the preview is on, so no E037 says to turn it on.
#[test]
fn a_typo_inside_the_policy_never_says_to_turn_the_preview_on() {
    let d = Dir::new("typo", &[("ontology.yaml", "name: acme\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { origin: web }\n    deny: this_space\n"), ("types/supplier.yaml", &SUPPLIER.replace("bank_account: { type: string, description: Where Acme pays them. }", "bank_account: { type: string, description: Where Acme pays them., decided: [{ by: Sam, at: 2026-12-07, statement: Paid by transfer., origin: web }] }")), ("types/order.yaml", ORDER)]);
    let ds: Vec<String> = match Space::load(d.path()) {
        Ok(s) => s.validate().diagnostics().iter().map(|x| format!("{} {}", x.code, x.message)).collect(),
        Err(e) => vec![format!("{:?}", e)],
    };
    assert!(ds.iter().any(|x| x.contains("E001") || x.contains("this_space")), "{:?}", ds);
    assert!(!ds.iter().any(|x| x.contains("E037")), "{:?}", ds);
}

/// 0.4.4 review, S3: a change the policy denies tells the agent what will work, not that a person
/// can accept it.
#[cfg(feature = "cli")]
#[test]
fn the_agent_is_told_a_denied_change_can_not_be_accepted() {
    let op = json!({ "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "Where Acme pays them: the account on their bank page.", "decided": { "by": "Sam", "at": "2026-12-07", "source": { "kind": "url", "link": "https://supplier.example/bank" }, "statement": "Blue Supplies changed their bank account." } });
    for edit in [true, false] {
        let d = acme(if edit { "denied-edit" } else { "denied" }, NO_WEB);
        let r = mcp(d.path(), edit, &[("propose_patch", op.clone())]);
        let t = &r[0].0;
        assert!(t.contains("Policy 1: a change from a web origin may not land in this space by Accept") && t.contains("Accept can't land it while the space's policy denies it; a person can make it their own decision by editing it on the page"), "edit {}: {}", edit, t);
        assert!(!t.contains("a person can accept it"), "edit {}: {}", edit, t);
    }
    // a bundle too (re-check of lane D, 2): never "A person accepts it … Accept merges it"
    let d = acme("denied-bundle", NO_WEB);
    let words = "terms:\n  - term: cart\n    means: Supplier\n    decided:\n      - { by: Sam, at: 2026-12-07, source: { kind: url, link: \"https://supplier.example/words\" }, statement: A cart is a supplier. }\n";
    let r = mcp(d.path(), true, &[("propose_bundle", json!({ "files": [{ "path": "glossary.yaml", "content": words }], "reason": "words from the supplier's site" }))]);
    let t = &r[0].0;
    assert!(!r[0].1 && t.contains("Policy 1: a change from a web origin may not land in this space by Accept") && t.contains("Accept can't land it while the space's policy denies it; a person can make it their own decision by editing it on the page"), "{}", t);
    assert!(!t.contains("A person accepts it"), "{}", t);
}
