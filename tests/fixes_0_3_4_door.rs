//! Lorefile 0.3.4 release-review fixes around the SQL door and inline rows, end to end with the
//! real binary: the door reads its views only (security B2), a guardrail's `sql:` about a personal
//! field reads the value itself (engineering B2), and `set_row` on a composite key edits the row it
//! names (engineering B4). Every space here is a made-up business written for the test.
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
        let dir = std::env::temp_dir().join(format!("lorefile-door-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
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
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap()
    }
    /// The space's folder as DuckDB sees it (links resolved), for a path a query names.
    #[cfg(feature = "duckdb")]
    fn real(&self) -> PathBuf {
        fs::canonicalize(&self.0).unwrap()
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

/// One MCP session over stdio (`--allow-edit` when asked): one reply per request, in order.
fn mcp(dir: &Path, edit: bool, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut args = vec!["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"];
    if edit {
        args.extend(["--allow-edit", "--no-history"]);
    }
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

fn is_error(reply: &Json) -> bool {
    reply["result"]["isError"].as_bool().unwrap_or(false)
}

#[cfg(feature = "duckdb")]
fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

fn diags(dir: &Path, rows: bool) -> Vec<Json> {
    let args: &[&str] = if rows { &["validate", "--rows"] } else { &["validate"] };
    cli(dir, args)["diagnostics"].as_array().cloned().unwrap_or_default()
}

/// One rule's outcome in a check: (passed, error).
#[cfg(feature = "duckdb")]
fn verdict_of(j: &Json, id: &str) -> (bool, Option<String>) {
    let r = j["results"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no {} in {}", id, j));
    (r["passed"].as_bool().unwrap(), r["error"].as_str().map(|s| s.to_string()))
}

/// A CRM whose contacts' emails are personal: two share one, read from a csv. Only the tests of
/// the SQL door use it, which need the `duckdb` feature.
#[cfg(feature = "duckdb")]
fn crm(extra_constraints: &str) -> Space {
    Space::new(
        "crm",
        &[
            ("ontology.yaml", "name: crm\nversion: 0.1.0\nformat: 5\n"),
            ("sources/files.yaml", "connection: files\nkind: csv\npath: data\ndescription: A CRM export.\n"),
            ("data/contacts.csv", "contact_id,email,plan\nc1,ana@example.com,pro\nc2,ana@example.com,free\nc3,bo@example.com,pro\n"),
            ("types/contact.yaml", "entity: Contact\ndescription: A person we may email.\nproperties:\n  contact_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Where to write. }\n  plan: { type: string, description: Their plan. }\nsource: { connection: files, table: contacts, key: contact_id }\n"),
            ("constraints/c.yaml", &format!("constraints:\n  - {{ id: CT-001, name: Only our own test domain, applies_to: Contact, rule: 'contact.email != null && contact.email.endsWith(\"@example.com\")', severity: block, rationale: For the test. }}\n{}", extra_constraints)),
            ("actions/send.yaml", "action: email_contact\ndescription: Write to a contact.\ninputs: { contact: Contact }\n"),
        ],
    )
}

// ---------------- security B2: the door reads its views only ----------------

/// The fence keeps the data folders readable for the views, so the door itself must refuse a
/// statement that names a file by path, a file-reading table function, an attached source or the
/// raw schema, in every spelling tried here; the views, masked, keep answering.
#[cfg(feature = "duckdb")]
#[test]
fn security_b2_the_door_refuses_a_file_read_by_path_an_attached_source_and_the_raw_schema() {
    let sp = crm("");
    // a `kind: duckdb` source beside the csv: attached as `src_erp`
    #[cfg(feature = "duckdb")]
    {
        let dbfile = sp.0.join("data/erp.duckdb");
        let c = duckdb::Connection::open(&dbfile).unwrap();
        c.execute_batch("CREATE TABLE parts (part_no VARCHAR, name VARCHAR, buyer_email VARCHAR); INSERT INTO parts VALUES ('P-1', 'Caliper', 'kim@example.com'), ('P-2', 'Bolt', 'lee@example.com');").unwrap();
        drop(c);
        sp.write("sources/erp.yaml", "connection: erp\nkind: duckdb\npath: data/erp.duckdb\ndescription: The parts list.\n");
        sp.write("types/part.yaml", "entity: Part\ndescription: A part we buy.\nproperties:\n  part_id: { type: string, key: true, description: The number. }\n  name: { type: string, description: What it is. }\n  buyer_email: { type: string, sensitivity: personal, description: Who buys it. }\nsource: { connection: erp, table: parts, key: part_id, columns: { part_id: part_no } }\n");
    }
    assert!(errors(&diags(&sp.0, false)).is_empty(), "{:?}", diags(&sp.0, false));
    let csv = sp.real().join("data/contacts.csv").display().to_string();
    let data = sp.real().join("data").display().to_string();

    let refused: Vec<String> = vec![
        format!("select * from read_csv('{}', header=true)", csv),
        format!("select * from READ_CSV_AUTO ('{}')", csv),
        format!("select * from \"read_csv\"('{}')", csv),
        format!("select * from '{}'", csv),
        format!("select * from \"{}\"", csv),
        format!("select * from $${}$$", csv),
        format!("select * from ''\n'{}'", csv),
        format!("select * from E'{}'", csv.replace('/', "\\x2f").replace('.', "\\x2e")),
        format!("select * from glob('{}/*')", data),
        "select * from read_text('/etc/passwd')".to_string(),
        "select * from read_parquet('~/x.parquet')".to_string(),
        "select * from parquet_scan('./data/x.parquet')".to_string(),
        "select * from src_erp.main.parts".to_string(),
        "select * from \"SRC_ERP\".\"main\".\"parts\"".to_string(),
        "select * from lorefile_raw.\"Contact\"".to_string(),
        "select * from memory.\"LOREFILE_RAW\".Contact".to_string(),
        "select * from query('select email from lorefile_raw.Contact')".to_string(),
        "select * from query_table('lorefile_raw.Contact')".to_string(),
        "select * from read_csv /* a comment */ ('x')".to_string(),
    ];
    let allowed: Vec<String> = vec![
        "select contact_id, email from Contact order by contact_id".to_string(),
        "select source_link from decisions where source_link = 'https://mail.example/abc123'".to_string(),
        "select contact_id from Contact where plan = 'pro' -- see data/notes.csv".to_string(),
        "select count(*) as n from Contact where plan like '%/report.pdf'".to_string(),
        "select name, source_kind from nodes where kind = 'type' order by name".to_string(),
    ];
    let mut calls: Vec<(&str, Json)> = refused.iter().map(|q| ("query", json!({ "sql": q }))).collect();
    calls.extend(allowed.iter().map(|q| ("query", json!({ "sql": q }))));
    #[cfg(feature = "duckdb")]
    calls.push(("query", json!({ "sql": "select part_id, buyer_email from Part order by part_id" })));
    let r = mcp(&sp.0, false, &calls);
    for (i, q) in refused.iter().enumerate() {
        assert!(is_error(&r[i]), "should be refused: {}\n{}", q, text(&r[i]));
        assert!(text(&r[i]).contains("does not read files by path or attached sources directly") || text(&r[i]).contains("the data door is read-only"), "{}\n{}", q, text(&r[i]));
    }
    for (j, q) in allowed.iter().enumerate() {
        let x = &r[refused.len() + j];
        assert!(!is_error(x), "should run: {}\n{}", q, text(x));
    }
    // the views answer, masked
    let first = text(&r[refused.len()]);
    assert!(first.contains("•••") && !first.contains("ana@example.com"), "{}", first);
    #[cfg(feature = "duckdb")]
    {
        let parts = text(r.last().unwrap());
        assert!(!is_error(r.last().unwrap()) && parts.contains("P-1") && parts.contains("•••") && !parts.contains("kim@example.com"), "{}", parts);
    }
    // nothing the door said carries a personal value
    for x in &r {
        let t = text(x);
        assert!(!t.contains("ana@example.com") && !t.contains("kim@example.com"), "{}", t);
    }
}

/// Inline rows with a personal field: the door masks them like `instances` does, and a check
/// still reads the value itself.
#[test]
fn security_b2_the_door_masks_inline_rows_too() {
    let sp = Space::new(
        "inline",
        &[
            ("ontology.yaml", "name: crm\nversion: 0.1.0\nformat: 5\n"),
            ("types/owner.yaml", "entity: AccountOwner\ndescription: Who owns an account.\nproperties:\n  owner_id: { type: string, key: true, description: The id. }\n  email: { type: string, sensitivity: personal, description: Their email. }\n  region: { type: string, description: Where. }\ninstances:\n  - { owner_id: o1, email: lee@example.com, region: EMEA }\n  - { owner_id: o2, region: APAC }\n"),
            ("constraints/c.yaml", "constraints:\n  - { id: AO-001, name: Owners have our domain, applies_to: AccountOwner, rule: 'account_owner.email == null || account_owner.email.endsWith(\"@example.com\")', severity: block, rationale: For the test. }\n"),
            ("actions/a.yaml", "action: assign_owner\ndescription: Hand an account to an owner.\ninputs: { account_owner: AccountOwner }\n"),
        ],
    );
    assert!(errors(&diags(&sp.0, false)).is_empty(), "{:?}", diags(&sp.0, false));
    // the door: `query` needs the `duckdb` feature (tests/README.md)
    if cfg!(feature = "duckdb") {
        let q = cli(&sp.0, &["query", "select owner_id, email, region from AccountOwner order by owner_id"]);
        assert_eq!(q["rows"][0]["email"], "•••", "{}", q);
        assert!(q["rows"][1]["email"].is_null(), "null stays null: {}", q);
        assert_eq!(q["rows"][0]["region"], "EMEA", "{}", q);
        assert!(!q.to_string().contains("lee@example.com"), "{}", q);
    }
    let j = cli(&sp.0, &["check", "assign_owner", "account_owner=o1"]);
    assert_eq!(j["verdict"], "pass", "the check reads the value itself: {}", j);
    if cfg!(feature = "duckdb") {
        let r = mcp(&sp.0, false, &[("query", json!({ "sql": "select email from lorefile_raw.\"AccountOwner\"" }))]);
        assert!(is_error(&r[0]) && !text(&r[0]).contains("lee@example.com"), "{}", text(&r[0]));
    }
}

// ---------------- engineering B2: a guardrail's sql reads the value itself ----------------

/// Two contacts share an email marked personal. A guardrail whose `sql:` compares emails must
/// block, as it does when the field is not personal: Lorefile's own SQL reads the rows unmasked,
/// while what the door and `validate --rows` show stays masked.
#[cfg(feature = "duckdb")]
#[test]
fn engineering_b2_a_guardrails_sql_about_a_personal_field_reads_the_value_itself() {
    let sp = crm(concat!(
        "  - id: CT-002\n    name: No two contacts share an email\n    applies_to: email_contact\n    rule: \"true\"\n    sql: \"SELECT contact_id FROM Contact WHERE email = {{contact.email}} AND contact_id != {{contact.contact_id}}\"\n    severity: block\n    rationale: One person, one row.\n",
        "  - id: CT-003\n    name: Emails are unique\n    applies_to: Contact\n    rule: \"true\"\n    sql: \"select a.contact_id, a.email from Contact a join Contact b on a.email = b.email and a.contact_id <> b.contact_id order by a.contact_id\"\n    severity: warn\n    rationale: One person, one row.\n"
    ));
    assert!(errors(&diags(&sp.0, false)).is_empty(), "{:?}", diags(&sp.0, false));
    // c1 shares its email with c2: blocked; c3 is alone: may proceed
    let j = cli(&sp.0, &["check", "email_contact", "contact=c1"]);
    assert_eq!(verdict_of(&j, "CT-002"), (false, None), "{}", j);
    assert_eq!(j["verdict"], "fail", "{}", j);
    let j = cli(&sp.0, &["check", "email_contact", "contact=c3"]);
    assert_eq!(verdict_of(&j, "CT-002"), (true, None), "{}", j);
    assert_eq!(j["verdict"], "pass", "{}", j);
    // validate --rows finds the pair, and says it without the email
    let w = coded(&diags(&sp.0, true), "W143");
    let ct3 = w.iter().find(|m| m.contains("CT-003")).unwrap_or_else(|| panic!("{:?}", w));
    assert!(ct3.contains("2 rows"), "{}", ct3);
    assert!(ct3.contains("•••") && !ct3.contains("ana@example.com"), "{}", ct3);
    // the door itself still masks
    let q = cli(&sp.0, &["query", "select contact_id, email from Contact order by contact_id"]);
    assert_eq!(q["rows"][0]["email"], "•••", "{}", q);
    assert!(!q.to_string().contains("ana@example.com"), "{}", q);
}

// ---------------- engineering B4: set_row on a composite key ----------------

/// A day of modelling per location, keyed by date and location.
fn modelling() -> Space {
    Space::new(
        "composite",
        &[
            ("ontology.yaml", "name: studio\nversion: 0.1.0\nformat: 5\n"),
            ("types/day.yaml", "entity: ModellingDay\ndescription: One location's day of modelling.\nproperties:\n  date: { type: date, key: true, description: The day. }\n  location: { type: string, key: true, description: Where. }\n  spend: { type: number, description: What it cost. }\ninstances:\n  - { date: 2026-11-01, location: NYC, spend: 3 }\n  - { date: 2026-11-01, location: LA, spend: 4 }\n"),
        ],
    )
}

fn rows_of(sp: &Space) -> Vec<serde_yaml::Mapping> {
    let y: serde_yaml::Value = serde_yaml::from_str(&sp.read("types/day.yaml")).unwrap();
    y["instances"].as_sequence().unwrap().iter().map(|r| r.as_mapping().unwrap().clone()).collect()
}

fn word(v: Option<&serde_yaml::Value>) -> String {
    match v {
        Some(serde_yaml::Value::String(s)) => s.clone(),
        Some(serde_yaml::Value::Number(n)) => n.to_string(),
        Some(other) => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
        None => String::new(),
    }
}

#[test]
fn engineering_b4_set_row_on_a_composite_key_edits_the_row_it_names() {
    let sp = modelling();
    assert!(errors(&diags(&sp.0, false)).is_empty(), "{:?}", diags(&sp.0, false));
    let dec = json!({ "by": "Head of production", "at": "2026-11-25", "source": { "kind": "gmail", "ref": "abc123", "link": "https://mail.example/abc123" }, "statement": "LA's spend is five." });
    let r = mcp(
        &sp.0,
        true,
        &[
            ("propose_patch", json!({ "op": "set_row", "type": "ModellingDay", "key": "2026-11-01|LA", "set": { "spend": 5 }, "reason": "r" })),
            ("propose_patch", json!({ "op": "set_row", "type": "ModellingDay", "key": "2026-11-02|SF", "set": { "spend": 7 }, "reason": "r" })),
            ("propose_patch", json!({ "op": "set_row", "type": "ModellingDay", "key": "2026-11-01", "set": { "spend": 9 }, "reason": "r" })),
            ("propose_patch", json!({ "op": "set_row", "type": "ModellingDay", "key": "2026-11-01|LA|extra", "set": { "spend": 9 }, "reason": "r" })),
            ("propose_patch", json!({ "op": "add_decision", "kind": "row", "name": "ModellingDay", "row": "2026-11-01|LA", "decided": dec, "reason": "r" })),
        ],
    );
    assert!(!is_error(&r[0]), "{}", text(&r[0]));
    assert!(text(&r[0]).contains("set spend of ModellingDay's row 2026-11-01|LA"), "edited, not added: {}", text(&r[0]));
    assert!(!is_error(&r[1]), "{}", text(&r[1]));
    assert!(text(&r[1]).contains("added ModellingDay's row 2026-11-02|SF"), "{}", text(&r[1]));
    for x in [&r[2], &r[3]] {
        assert!(is_error(x), "a key with the wrong number of parts is refused: {}", text(x));
        assert!(text(x).contains("joined with `|`") && text(x).contains("`date` and `location`"), "{}", text(x));
    }
    assert!(!is_error(&r[4]), "{}", text(&r[4]));

    let rows = rows_of(&sp);
    assert_eq!(rows.len(), 3, "{:?}", rows);
    let at = |date: &str, loc: &str| rows.iter().find(|m| word(m.get("date")) == date && word(m.get("location")) == loc).unwrap_or_else(|| panic!("no {}|{} in {:?}", date, loc, rows));
    assert_eq!(word(at("2026-11-01", "LA").get("spend")), "5", "the LA row changed");
    assert_eq!(word(at("2026-11-01", "NYC").get("spend")), "3", "the NYC row did not");
    assert_eq!(word(at("2026-11-02", "SF").get("spend")), "7", "the new row has its key fields apart");
    assert!(at("2026-11-01", "LA").contains_key("decided"), "the decision landed on the LA row: {:?}", rows);
    let file = sp.read("types/day.yaml");
    assert!(!file.contains("2026-11-01|LA") && !file.contains("|SF"), "no key is written joined: {}", file);
    assert!(errors(&diags(&sp.0, false)).is_empty(), "{:?}", diags(&sp.0, false));
    // the edited row reads back by its composite key
    let j = cli(&sp.0, &["instances", "ModellingDay"]);
    let la = j["rows"].as_array().unwrap().iter().find(|r| r["location"] == "LA").unwrap_or_else(|| panic!("{}", j));
    assert_eq!(la["spend"], 5, "{}", j);
}

/// A single-key entity keeps working as before: an existing row is changed, a new one added.
#[test]
fn engineering_b4_set_row_on_a_single_key_is_unchanged() {
    let sp = Space::new(
        "single",
        &[
            ("ontology.yaml", "name: studio\nversion: 0.1.0\nformat: 5\n"),
            ("types/settings.yaml", "entity: Settings\ndescription: One client's numbers.\nproperties:\n  client: { type: string, key: true, description: Who. }\n  margin: { type: number, description: Their margin. }\ninstances:\n  - { client: acme, margin: 0.3 }\n"),
        ],
    );
    let r = mcp(
        &sp.0,
        true,
        &[
            ("propose_patch", json!({ "op": "set_row", "type": "Settings", "key": "acme", "set": { "margin": 0.42 }, "reason": "r" })),
            ("propose_patch", json!({ "op": "set_row", "type": "Settings", "key": "globex", "set": { "margin": 0.1 }, "reason": "r" })),
        ],
    );
    assert!(!is_error(&r[0]) && text(&r[0]).contains("set margin of Settings's row acme"), "{}", text(&r[0]));
    assert!(!is_error(&r[1]) && text(&r[1]).contains("added Settings's row globex"), "{}", text(&r[1]));
    let file = sp.read("types/settings.yaml");
    assert!(file.contains("margin: 0.42") && file.contains("client: globex"), "{}", file);
    assert_eq!(file.matches("- client:").count(), 2, "{}", file);
}
