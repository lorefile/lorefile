//! The 0.3.4 release review's fixes in `rules.rs`, end to end with the real binary: a `via:` on the
//! start's own key (engineering B1), what a check's answer shows of the rows it read (security B1,
//! S1, S2), what it says of a metric value the caller passed, and the wording of its messages.
//! Every space here is a made-up business written for the test.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-fix-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        let s = Space(dir);
        for (rel, text) in files {
            s.write(rel, text);
        }
        s
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// One MCP session over stdio: one reply per request, in order.
fn mcp(dir: &Path, calls: &[(&str, Json)]) -> Vec<Json> {
    let args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn text(reply: &Json) -> String {
    reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

/// `check --json`, as the agent reads it.
fn check(dir: &Path, action: &str, inputs: &[&str]) -> Json {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    cli(dir, &args)
}

/// A `check` the binary refuses: its words on stderr.
fn check_err(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("check").args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    assert!(!out.status.success(), "{:?} should be refused: {}", args, String::from_utf8_lossy(&out.stdout));
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn result<'a>(j: &'a Json, id: &str) -> &'a Json {
    j["results"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no {} in {}", id, j))
}

fn notes(j: &Json) -> Vec<String> {
    j["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()
}

const MASKED: &str = "•••";

// ---------------- engineering B1: `via:` names the start's own key ----------------

/// A Workspace keyed `workspace_id` whose link to Connector says `via: workspace_id` (the spec's own
/// example): the Connector carries the Workspace's key, so the Connector is the holder, never the
/// Workspace through its own key.
fn workspaces() -> Space {
    Space::new(
        "via-own-key",
        &[
            ("ontology.yaml", "name: connectors\nversion: 0.1.0\nformat: 5\n"),
            ("types/workspace.yaml", "entity: Workspace\ndescription: A customer's workspace.\nproperties:\n  workspace_id: { type: string, key: true, description: The id. }\n  locked: { type: boolean, description: Locked by support. }\nrelationships:\n  has_connectors: { to: Connector, cardinality: one-to-many, description: Its connectors., via: workspace_id }\n"),
            ("types/connector.yaml", "entity: Connector\ndescription: A data connector.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  workspace_id: { type: string, description: The workspace's id. }\ninstances:\n  - { id: c1, workspace_id: ws1 }\n  - { id: c2, workspace_id: ws1 }\n  - { id: c3, workspace_id: ws2 }\n"),
            ("constraints/connectors.yaml", "constraints:\n  - { id: CN-001, name: No pausing in a locked workspace, applies_to: Workspace.has_connectors, rule: workspace.locked != true, severity: block, rationale: Support has the workspace. }\n  - { id: WS-001, name: One connector per workspace, applies_to: lock_workspace, rule: 'size(rows(workspace, \"Workspace.has_connectors\")) <= 1', severity: block, rationale: Lock a small workspace only. }\n"),
            ("actions/pause.yaml", "action: pause_connector\ndescription: Pause a connector.\ninputs: { workspace: Workspace, connector: Connector }\n"),
            ("actions/lock.yaml", "action: lock_workspace\ndescription: Lock a workspace.\ninputs: { workspace: Workspace }\n"),
        ],
    )
}

#[test]
fn b1_via_on_the_starts_own_key_still_runs_the_link_rule() {
    let sp = workspaces();
    let ds = diags(&sp.0);
    assert!(errors(&ds).is_empty() && coded(&ds, "W135").is_empty(), "{:?}", ds);
    // linked (c1's workspace_id is ws1): the blocking rule runs and blocks, with no "treated as linked"
    let j = check(&sp.0, "pause_connector", &[r#"connector={"id":"c1","workspace_id":"ws1"}"#, r#"workspace={"workspace_id":"ws1","locked":true}"#]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    let r = result(&j, "CN-001");
    assert_eq!(r["passed"], false, "{}", r);
    assert!(r.get("note").is_none() || r["note"].is_null(), "{}", r);
    assert!(!notes(&j).iter().any(|n| n.contains("ws1's workspace_id is ws1")), "the start's own key is never its link: {:?}", notes(&j));
    // not linked: the rule is about another pair, and the notes say how the Connector's row says so
    let j = check(&sp.0, "pause_connector", &[r#"connector={"id":"c1","workspace_id":"ws1"}"#, r#"workspace={"workspace_id":"ws2","locked":true}"#]);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert!(notes(&j).iter().any(|n| n.contains("CN-001") && n.contains("c1's workspace_id is ws1")), "{:?}", notes(&j));
}

#[test]
fn b1_rows_through_a_via_on_the_starts_own_key_finds_the_linked_rows() {
    let sp = workspaces();
    // ws1 has two connectors, ws2 one: `rows(workspace, "Workspace.has_connectors")` reads them
    // through the Connector's `workspace_id`
    let j = check(&sp.0, "lock_workspace", &[r#"workspace={"workspace_id":"ws1","locked":false}"#]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(result(&j, "WS-001")["error"].is_null(), "{}", j);
    let j = check(&sp.0, "lock_workspace", &[r#"workspace={"workspace_id":"ws2","locked":false}"#]);
    assert_eq!(j["verdict"], "pass", "{}", j);
}

// ---------------- security B1 / engineering B3: the answer shows the row masked ----------------

/// A CRM export with a personal email and a restricted phone (the phone declared on a `where` kind),
/// plus whatever constraints the test adds.
fn contacts(more_rules: &str) -> Space {
    Space::new(
        "mask",
        &[
            ("ontology.yaml", "name: crm\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: A CRM export.\n"),
            ("data/contacts.csv", "contact_id,email,plan,phone\nc1,ana@example.com,pro,+1 555 0100\nc2,,free,\n"),
            ("types/contact.yaml", "entity: Contact\ndescription: A person we may email.\nproperties:\n  contact_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\n  plan: { type: string, description: Their plan. }\nsource: { connection: files, table: contacts, key: contact_id }\n"),
            ("types/pro_contact.yaml", "entity: ProContact\ndescription: A contact on the pro plan.\nextends: Contact\nwhere: { plan: pro }\nproperties:\n  phone: { type: string, sensitivity: restricted, description: Their number. }\n"),
            ("types/note.yaml", "entity: Note\ndescription: A note on a contact.\nproperties:\n  note_id: { type: string, key: true, description: The id. }\n  contact_id: { type: string, description: Whose it is. }\n  body: { type: string, sensitivity: personal, description: What it says. }\ninstances:\n  - { note_id: n1, contact_id: c1, body: met at the fair }\n"),
            ("constraints/c.yaml", &format!("constraints:\n  - {{ id: CT-001, name: Only our own test domain, applies_to: Contact, rule: 'contact.email != null && contact.email.endsWith(\"@example.com\")', severity: block, rationale: For the test. }}\n{}", more_rules)),
            ("actions/send.yaml", "action: email_contact\ndescription: Write to a contact.\ninputs: { contact: Contact }\n"),
        ],
    )
}

#[test]
fn b3_a_checks_answer_shows_the_row_it_read_with_personal_values_masked() {
    let sp = contacts("");
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
    // the check reads the value itself (c1 passes on its real email), and shows it masked
    let j = check(&sp.0, "email_contact", &["contact=c1"]);
    assert_eq!(j["verdict"], "pass", "{}", j);
    let rec = &j["inputs"][0]["record"];
    assert_eq!(rec["email"], MASKED, "{}", j);
    assert_eq!(rec["phone"], MASKED, "a kind's restricted field, masked too: {}", j);
    assert_eq!(rec["plan"], "pro", "{}", j);
    assert!(j["inputs"][0]["checked_as"].as_array().map(|a| a.iter().any(|k| k == "ProContact")).unwrap_or(false), "{}", j);
    let all = j.to_string();
    assert!(!all.contains("ana@example.com") && !all.contains("555 0100"), "{}", all);
    // null stays null: "is it filled in" still reads
    let j = check(&sp.0, "email_contact", &["contact=c2"]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(j["inputs"][0]["record"]["email"].is_null(), "{}", j);
    // a row passed inline is echoed masked as well
    let j = check(&sp.0, "email_contact", &[r#"contact={"contact_id":"c9","email":"zed@example.com","plan":"free"}"#]);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["inputs"][0]["record"]["email"], MASKED, "{}", j);
    assert!(!j.to_string().contains("zed@example.com"), "{}", j);
    // over MCP, the same report
    let r = mcp(&sp.0, &[("validate", json!({"action": "email_contact", "inputs": {"contact": "c1"}}))]);
    let t = text(&r[0]);
    assert!(!t.contains("ana@example.com") && t.contains(MASKED), "{}", t);
}

// ---------------- security S2: "would pass instead" labels ----------------

/// Accounts and their owners, the owner's `name` personal when asked: a blocked assignment to an
/// inactive owner suggests the active one.
fn owners(name_personal: bool) -> Space {
    let sens = if name_personal { "sensitivity: personal, " } else { "" };
    Space::new(
        "label",
        &[
            ("ontology.yaml", "name: accounts\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: An export.\n"),
            ("data/owners.csv", "owner_id,name,active\no1,Ann Example,false\no2,Bea Example,true\n"),
            ("types/account.yaml", "entity: Account\ndescription: A customer account.\nproperties:\n  account_id: { type: string, key: true, description: The id. }\nrelationships:\n  owned_by: { to: Owner, cardinality: many-to-one, description: Who owns it. }\ninstances:\n  - { account_id: a1 }\n"),
            ("types/owner.yaml", &format!("entity: Owner\ndescription: An account owner.\nproperties:\n  owner_id: {{ type: string, key: true, description: The id. }}\n  name: {{ type: string, {}description: Their name. }}\n  active: {{ type: boolean, description: Still with us. }}\nsource: {{ connection: files, table: owners, key: owner_id }}\n", sens)),
            ("constraints/o.yaml", "constraints:\n  - { id: OW-001, name: An active owner, applies_to: Owner, rule: owner.active == true, severity: block, rationale: For the test. }\n"),
            ("actions/assign.yaml", "action: assign_owner\ndescription: Give an account an owner.\ninputs: { account: Account, owner: Owner }\neffects:\n  - create: { relationship: owned_by, from: account, to: owner }\n"),
        ],
    )
}

#[test]
fn s2_a_would_pass_instead_label_shows_the_key_not_a_personal_name() {
    let sp = owners(true);
    let j = check(&sp.0, "assign_owner", &["account=a1", "owner=o1"]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    let s = j["suggestions"].as_array().unwrap_or_else(|| panic!("{}", j));
    assert_eq!(s.len(), 1, "{}", j);
    assert_eq!((s[0]["input"].as_str(), s[0]["replace_with"].as_str(), s[0]["label"].as_str()), (Some("owner"), Some("o2"), Some("o2")), "{}", j);
    let all = j.to_string();
    assert!(!all.contains("Bea Example") && !all.contains("Ann Example"), "{}", all);
    // a name nobody marked personal still labels the row
    let sp = owners(false);
    let j = check(&sp.0, "assign_owner", &["account=a1", "owner=o1"]);
    assert_eq!(j["suggestions"][0]["label"], "Bea Example (o2)", "{}", j);
}

// ---------------- security S1: a rule's error text ----------------

#[test]
fn s1_a_rules_error_never_repeats_a_masked_value() {
    let sp = contacts(concat!(
        "  - { id: CT-002, name: Arithmetic on an email, applies_to: Contact, rule: 'contact.email + 1 == 2', severity: block, rationale: Wrong on purpose. }\n",
        "  - { id: CT-003, name: Arithmetic on a note, applies_to: Contact, rule: 'rows(contact, \"Contact.has_notes\").all(n, n.body + 1 == 2)', severity: block, rationale: Wrong on purpose. }\n",
    ));
    sp.write("types/contact.yaml", "entity: Contact\ndescription: A person we may email.\nproperties:\n  contact_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\n  plan: { type: string, description: Their plan. }\nrelationships:\n  has_notes: { to: Note, cardinality: one-to-many, description: Its notes., via: contact_id }\nsource: { connection: files, table: contacts, key: contact_id }\n");
    let j = check(&sp.0, "email_contact", &["contact=c1"]);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    let e = result(&j, "CT-002")["error"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert!(e.contains(MASKED) && e.contains("Int(1)"), "the value goes, the rest of the message stays: {}", e);
    let e = result(&j, "CT-003")["error"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert!(e.contains(MASKED), "a `rows()` list's personal value too: {}", e);
    let all = j.to_string();
    assert!(!all.contains("ana@example.com") && !all.contains("met at the fair"), "{}", all);
    assert!(!j["summary"].as_str().unwrap().contains("ana@example.com"), "{}", j["summary"]);
}

// ---------------- a metric value passed with the check ----------------

fn engagements() -> Space {
    Space::new(
        "metric",
        &[
            ("ontology.yaml", "name: agency\nversion: 0.1.0\nformat: 5\n"),
            ("types/engagement.yaml", "entity: Engagement\ndescription: A client engagement.\nproperties:\n  engagement_id: { type: string, key: true, description: The id. }\ninstances:\n  - { engagement_id: E-1 }\n"),
            ("constraints/e.yaml", "constraints:\n  - { id: EN-003, name: Enough managed starts, applies_to: close_engagement, rule: 'metric(\"managed_starts\") >= 10', severity: warn, rationale: For the test. }\n"),
            ("actions/close.yaml", "action: close_engagement\ndescription: Close an engagement.\ninputs: { engagement: Engagement }\n"),
        ],
    )
}

#[test]
fn a_metric_value_passed_with_the_check_is_said_in_the_notes_and_as_unverified() {
    let sp = engagements();
    let j = check(&sp.0, "close_engagement", &["engagement=E-1", "--metric", "managed_starts=12"]);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert!(notes(&j).iter().any(|n| n == "EN-003 read `managed_starts` = 12 as you passed it; Lorefile did not compute it"), "{:?}", notes(&j));
    let unverified: Vec<String> = j["unverified"].as_array().unwrap().iter().map(|u| u.as_str().unwrap().to_string()).collect();
    assert!(unverified.iter().any(|u| u.contains("managed_starts") && u.contains("12")), "{:?}", unverified);
    assert!(j["summary"].as_str().unwrap().contains("managed_starts"), "{}", j["summary"]);
    // over MCP: `metrics` beside `inputs`
    let r = mcp(&sp.0, &[("validate", json!({"action": "close_engagement", "inputs": {"engagement": "E-1"}, "metrics": {"managed_starts": 7}}))]);
    let rep: Json = serde_json::from_str(&text(&r[0])).unwrap_or_else(|_| panic!("{}", text(&r[0])));
    assert_eq!(rep["verdict"], "warn", "{}", rep);
    assert!(notes(&rep).iter().any(|n| n.contains("read `managed_starts` = 7 as you passed it")), "{:?}", notes(&rep));
}

#[test]
fn a_missing_metric_says_both_spellings_without_the_cel_prefix() {
    let sp = engagements();
    let j = check(&sp.0, "close_engagement", &["engagement=E-1"]);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    let e = result(&j, "EN-003")["error"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert!(e.starts_with("metric() needs the value of metric `managed_starts`"), "{}", e);
    assert!(e.contains("`--metric managed_starts=…` on the CLI") && e.contains("`metrics: {\"managed_starts\": …}` over MCP"), "{}", e);
    assert!(!e.contains("Error executing function"), "{}", e);
}

// ---------------- wording ----------------

#[test]
fn an_either_or_row_that_fits_both_says_so_with_both_spellings() {
    let sp = Space::new(
        "either",
        &[
            ("ontology.yaml", "name: desk\nversion: 0.1.0\nformat: 5\n"),
            ("types/email.yaml", "entity: EmailThread\ndescription: An email thread.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  text: { type: string, description: What it says. }\n"),
            ("types/chat.yaml", "entity: ChatThread\ndescription: A chat thread.\nproperties:\n  id: { type: string, key: true, description: The id. }\n  text: { type: string, description: What it says. }\n"),
            ("actions/capture.yaml", "action: capture_decision\ndescription: Capture a decision from a thread.\ninputs: { source: EmailThread | ChatThread }\n"),
        ],
    );
    let e = check_err(&sp.0, &["capture_decision", r#"source={"id":"x","text":"hi"}"#]);
    assert!(e.contains("`source` may be an EmailThread or a ChatThread, and the row passed fits both: say which with `kinds: {\"source\": \"EmailThread\"}` over MCP, or `--kind source=EmailThread` on the CLI"), "{}", e);
}

#[test]
fn an_info_rule_that_does_not_hold_is_noted_and_counted_in_words() {
    let sp = contacts("  - { id: IN-001, name: Enterprise, applies_to: Contact, rule: 'contact.plan == \"enterprise\"', severity: info, rationale: Nice to know. }\n");
    let j = check(&sp.0, "email_contact", &["contact=c1"]);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["summary"], "email_contact may proceed; 1 note: IN-001.", "{}", j);
    assert_eq!(result(&j, "IN-001")["message"], "noted for contact=c1", "{}", j);
    assert_eq!(result(&j, "CT-001")["message"], "holds for contact=c1", "{}", j);
    let sp = contacts(concat!(
        "  - { id: IN-001, name: Enterprise, applies_to: Contact, rule: 'contact.plan == \"enterprise\"', severity: info, rationale: Nice to know. }\n",
        "  - { id: IN-002, name: Team, applies_to: Contact, rule: 'contact.plan == \"team\"', severity: info, rationale: Nice to know. }\n",
    ));
    let j = check(&sp.0, "email_contact", &["contact=c1"]);
    assert_eq!(j["summary"], "email_contact may proceed; 2 notes: IN-001, IN-002.", "{}", j);
    // a blocking rule that does not hold is still violated
    let j = check(&sp.0, "email_contact", &["contact=c2"]);
    assert_eq!(result(&j, "CT-001")["message"], "violated for contact=c2", "{}", j);
}

// ---------------- validate's words: E030 on a start's own key, W139 with its colon ----------------

#[test]
fn e030_says_when_via_is_an_ends_own_key_and_w139_reads_with_a_colon() {
    let sp = Space::new(
        "e030-w139",
        &[
            ("ontology.yaml", "name: connectors\nversion: 0.1.0\nformat: 5\n"),
            ("types/workspace.yaml", "entity: Workspace\ndescription: A customer's workspace.\nproperties:\n  workspace_id: { type: string, key: true, description: The id. }\nrelationships:\n  has_connectors: { to: Connector, cardinality: one-to-many, description: Its connectors., via: workspace_id }\n"),
            ("types/connector.yaml", "entity: Connector\ndescription: A data connector.\nproperties:\n  id: { type: string, key: true, description: The id. }\n"),
            ("constraints/more.yaml", "constraints:\n  - id: TN-001\n    name: Another\n    applies_to: Workspace\n    rule: \"true\"\n    decided: [{ by: Ops, at: yesterday, statement: x }]\n"),
        ],
    );
    let ds = diags(&sp.0);
    let e = coded(&ds, "E030");
    assert!(e.iter().any(|m| m.contains("`workspace_id` is Workspace's own key and Connector has no field `workspace_id`")), "{:?}", e);
    let w = coded(&ds, "W139");
    assert!(w.iter().any(|m| m.starts_with("the decision on guardrail TN-001: ") && m.contains("not a date")), "{:?}", w);
}
