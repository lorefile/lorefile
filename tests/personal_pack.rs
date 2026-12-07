//! The personal pack (#9), end to end with the real binary: built on with `uses:`, copied as a
//! space of its own, its five guardrails, the fields `Account` must never carry, and loading it
//! beside an ad-platform pack. That it validates clean and round-trips is asserted for every pack
//! elsewhere (`tests/cli.rs`, `tests/ossie.rs`). Every name here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn pack() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/personal")
}

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-personal-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&n)) } else { fs::copy(e.path(), dst.join(&n)).unwrap(); }
    }
}

/// A copy of the pack as a space of its own, with `params: { owner: Sam }` as its README says.
fn copied(tmp: &Tmp) -> PathBuf {
    let dir = tmp.0.join("me");
    copy_dir(&pack(), &dir);
    let file = dir.join("ontology.yaml");
    let text = fs::read_to_string(&file).unwrap();
    let start = text.find("params:\n").expect("the pack declares params");
    let end = start + text[start..].find("\nareas:").expect("domains follow params");
    fs::write(&file, format!("{}params: {{ owner: Sam }}{}", &text[..start], &text[end..])).unwrap();
    dir
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// (errors, warnings) as `validate` lists them, each "CODE message".
fn diagnostics(dir: &Path) -> (Vec<String>, Vec<String>) {
    let ds = cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default();
    let of = |level: &str| ds.iter().filter(|d| d["level"] == level).map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect::<Vec<_>>();
    (of("error"), of("warning"))
}

/// `check` as (verdict, [(rule id, passed)], the whole answer as text).
fn check(dir: &Path, action: &str, inputs: &[&str]) -> (String, Vec<(String, bool)>, String) {
    let mut args = vec!["check", action];
    args.extend_from_slice(inputs);
    let j = cli(dir, &args);
    let results = j["results"].as_array().unwrap_or_else(|| panic!("{}", j)).iter().map(|r| (r["id"].as_str().unwrap().to_string(), r["passed"].as_bool().unwrap())).collect();
    (j["verdict"].as_str().unwrap().to_string(), results, j.to_string())
}

fn passed(rs: &[(String, bool)], id: &str) -> bool {
    rs.iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("{} did not run: {:?}", id, rs)).1
}

/// One MCP session over stdio with edits allowed: one reply per request, in order.
fn mcp(dir: &Path, calls: &[(&str, Json)]) -> Vec<Json> {
    let mut child = bin().args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples", "--allow-edit", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for (i, (tool, a)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":i + 1,"method":"tools/call","params":{"name":tool,"arguments":a}})).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn built_on_with_uses_it_validates_and_approval_is_the_owners() {
    let tmp = Tmp::new("uses");
    let out = bin().args(["new", "me", "--from", "pack:personal", "--param", "owner=Sam", "--no-examples", "--dir"]).arg(&tmp.0).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let me = tmp.0.join("me");
    assert!(fs::read_to_string(me.join("ontology.yaml")).unwrap().contains("pack: personal"));
    let (errors, warnings) = diagnostics(&me);
    assert!(errors.is_empty() && warnings.is_empty(), "{:?} {:?}", errors, warnings);
    let d = cli(&me, &["describe", "send_invoice"]);
    assert_eq!(d["requires_approval_from"], "Sam", "{}", d);
    assert!(d["description"].as_str().unwrap().contains("once Sam says yes"), "{}", d);
}

#[test]
fn a_copy_with_its_owner_set_validates_and_takes_a_project_row() {
    let tmp = Tmp::new("copy");
    let me = copied(&tmp);
    let (errors, warnings) = diagnostics(&me);
    assert!(errors.is_empty() && warnings.is_empty(), "{:?} {:?}", errors, warnings);
    // the one row that ships is the owner, and no project is there until one is added
    let people = cli(&me, &["instances", "Person"]);
    let rows = people["rows"].as_array().unwrap_or_else(|| panic!("{}", people));
    assert_eq!(rows.len(), 1, "{}", people);
    assert_eq!(rows[0]["person_id"], "me");
    assert_eq!(rows[0]["name"], "Sam");
    let projects = cli(&me, &["instances", "Project"]);
    assert!(projects["rows"].as_array().map(|r| r.is_empty()).unwrap_or(true), "{}", projects);

    let r = mcp(&me, &[("propose_patch", json!({ "op": "set_row", "type": "Project", "key": "acme-site", "set": { "name": "Acme homepage", "status": "active", "client_id": "jo-acme" }, "reason": "Sam started it" }))]);
    let reply: Json = serde_json::from_str(r[0]["result"]["content"][0]["text"].as_str().unwrap()).unwrap_or_else(|_| panic!("{}", r[0]));
    assert_eq!(reply["ok"], true, "{}", reply);
    assert_eq!(reply["errors"], 0, "{}", reply);
    assert_eq!(reply["warnings"], 0, "{}", reply);
    let (errors, warnings) = diagnostics(&me);
    assert!(errors.is_empty() && warnings.is_empty(), "{:?} {:?}", errors, warnings);
}

#[test]
fn per_001_blocks_an_invoice_for_a_closed_project_and_per_005_only_warns_a_message() {
    let tmp = Tmp::new("per1");
    let me = copied(&tmp);
    let closed = r#"project={"project_id":"acme-site","status":"closed"}"#;
    let (verdict, rs, _) = check(&me, "send_invoice", &[closed, r#"account={"account_id":"work-mail"}"#]);
    assert_eq!(verdict, "fail");
    assert!(!passed(&rs, "PER-001"));
    let (verdict, _, _) = check(&me, "send_invoice", &[r#"project={"project_id":"acme-site","status":"active"}"#, r#"account={"account_id":"work-mail"}"#]);
    assert_eq!(verdict, "pass");

    // the same closed project in a message: a warning, and nothing about invoices
    let (verdict, rs, all) = check(&me, "send_message", &[r#"account={"account_id":"work-mail"}"#, closed]);
    assert_eq!(verdict, "warn", "{}", all);
    assert!(!passed(&rs, "PER-005"));
    assert!(!rs.iter().any(|r| r.0 == "PER-001"), "{:?}", rs);
    assert!(!all.to_lowercase().contains("invoice"), "{}", all);
}

#[test]
fn per_002_blocks_another_projects_account_and_passes_a_message_about_no_project() {
    let tmp = Tmp::new("per2");
    let me = copied(&tmp);
    let home_mail = r#"account={"account_id":"personal-mail","project_id":"home"}"#;
    let (verdict, rs, _) = check(&me, "send_message", &[home_mail, r#"project={"project_id":"acme-site","status":"active"}"#]);
    assert_eq!(verdict, "fail");
    assert!(!passed(&rs, "PER-002"));
    let (verdict, rs, _) = check(&me, "send_message", &[home_mail, r#"project={"project_id":"home","status":"active"}"#]);
    assert_eq!(verdict, "pass", "{:?}", rs);
    let (verdict, rs, _) = check(&me, "send_message", &[home_mail]);
    assert_eq!(verdict, "pass", "{:?}", rs);
    assert!(passed(&rs, "PER-002"));
}

#[test]
fn per_003_blocks_a_post_from_an_account_the_site_does_not_sign_in_with() {
    let tmp = Tmp::new("per3");
    let me = copied(&tmp);
    let blog = r#"site={"site_id":"blog","account_id":"blog-login"}"#;
    let (verdict, rs, _) = check(&me, "publish_post", &[blog, r#"account={"account_id":"work-mail"}"#]);
    assert_eq!(verdict, "fail");
    assert!(!passed(&rs, "PER-003"));
    let (verdict, _, _) = check(&me, "publish_post", &[blog, r#"account={"account_id":"blog-login"}"#]);
    assert_eq!(verdict, "pass");
}

#[test]
fn per_004_blocks_a_routine_that_needs_review_until_it_is_reviewed() {
    let tmp = Tmp::new("per4");
    let me = copied(&tmp);
    let report = r#"routine={"routine_id":"friday-report","needs_review":true}"#;
    let (verdict, rs, _) = check(&me, "run_routine", &[report, "reviewed=false"]);
    assert_eq!(verdict, "fail");
    assert!(!passed(&rs, "PER-004"));
    let (verdict, _, _) = check(&me, "run_routine", &[report, "reviewed=true"]);
    assert_eq!(verdict, "pass");
    let (verdict, _, _) = check(&me, "run_routine", &[r#"routine={"routine_id":"backup","needs_review":false}"#, "reviewed=false"]);
    assert_eq!(verdict, "pass");
}

#[test]
fn an_account_never_carries_a_password_or_a_token() {
    let tmp = Tmp::new("forbidden");
    let me = copied(&tmp);
    // a row passed with one is refused before any rule runs
    let out = bin().args(["--json", "check", "send_message", r#"account={"account_id":"work-mail","password":"x"}"#, "--no-examples", "--dir"]).arg(&me).output().unwrap();
    assert!(!out.status.success());
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("password") && said.contains("forbidden"), "{}", said);
    assert!(!said.contains("PER-00"), "no rule ran: {}", said);

    // a copy that declares one as a field is an error
    let file = me.join("types/work.yaml");
    let text = fs::read_to_string(&file).unwrap();
    let anchor = "    relationships:\n      for_project: { to: Project, cardinality: many-to-one, via: project_id }\n    owner: \"{{owner}}\"\n    tags: [work, accounts]";
    assert!(text.contains(anchor), "the Account block moved: {}", text);
    fs::write(&file, text.replacen(anchor, &format!("      token:      {{ type: string, description: \"a mistake\" }}\n{}", anchor), 1)).unwrap();
    let (errors, _) = diagnostics(&me);
    assert!(errors.iter().any(|e| e.starts_with("E034") && e.contains("Account.token")), "{:?}", errors);
}

#[test]
fn beside_meta_ads_under_a_prefix_no_entity_is_duplicated() {
    let tmp = Tmp::new("meta");
    let dir = tmp.0.join("both");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: both\nversion: 0.1.0\nformat: 5\nuses:\n  - { pack: personal }\n  - { pack: meta-ads, prefix: Meta }\nparams: { owner: Sam }\n").unwrap();
    let (errors, warnings) = diagnostics(&dir);
    assert!(errors.is_empty() && warnings.is_empty(), "{:?} {:?}", errors, warnings);
    let d = cli(&dir, &["describe", "Account"]);
    assert!(d["description"].as_str().unwrap().starts_with("A login by name only"), "the personal Account keeps its name: {}", d);
    let m = cli(&dir, &["describe", "MetaAccount"]);
    assert_eq!(m["kind"], "type", "{}", m);
}

// ---------- adding to a used entity (preview `extend@1`, #71) ----------

/// A space built on the pack with `lorefile new`, as its README says, and `preview on extend` when asked.
fn built_on(tmp: &Tmp, extend: bool) -> PathBuf {
    let out = bin().args(["new", "me", "--from", "pack:personal", "--param", "owner=Sam", "--no-examples", "--dir"]).arg(&tmp.0).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let me = tmp.0.join("me");
    if extend {
        let out = bin().args(["preview", "on", "extend", "--no-examples", "--dir"]).arg(&me).output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(fs::read_to_string(me.join("ontology.yaml")).unwrap().contains("preview: [extend@1]"));
    }
    me
}

const SAMS_ROWS: &str = "entity: Project\nextend: true\nproperties:\n  rate: { type: number, unit: USD, description: \"What an hour costs the client\" }\ninstances:\n  - { project_id: acme-site, name: Acme Shop site, status: active, rate: 90 }\n  - { project_id: home, name: The house move, status: paused }\n";

/// The reply text of one MCP call, as JSON when it is.
fn reply(r: &Json) -> (bool, String) {
    let text = r["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    (r["result"]["isError"] == true, text)
}

#[test]
fn sam_adds_a_rate_and_two_projects_without_an_override() {
    let tmp = Tmp::new("extend");
    let me = built_on(&tmp, true);
    fs::create_dir_all(me.join("types")).unwrap();
    fs::write(me.join("types/my-rows.yaml"), SAMS_ROWS).unwrap();
    let (errors, warnings) = diagnostics(&me);
    assert!(errors.is_empty(), "{:?}", errors);
    // no override (W147), no missing field (W104): only that a preview is on (W153)
    assert!(warnings.iter().all(|w| w.starts_with("W153")), "{:?}", warnings);
    // the count line `validate` ends with
    let out = bin().args(["validate", "--no-examples", "--dir"]).arg(&me).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("Project: 5 fields from pack personal, 1 added here · 2 rows here"), "{}", said);
    // describe says what is added here; the pack's fields and words stay
    let d = cli(&me, &["describe", "Project"]);
    assert!(d["description"].as_str().unwrap().starts_with("A piece of work"), "{}", d);
    let props = d["properties"].as_array().unwrap();
    assert_eq!(props.len(), 6, "{}", d);
    let rate = props.iter().find(|p| p["name"] == "rate").unwrap();
    assert_eq!(rate["added_in"], "types/my-rows.yaml", "{}", d);
    assert!(props.iter().filter(|p| p["name"] != "rate").all(|p| p.get("added_in").is_none()), "{}", d);
    assert_eq!(d["comes_from"], "pack personal", "{}", d);
    assert!(d.get("overrides").is_none(), "{}", d);
    let md = String::from_utf8_lossy(&bin().args(["describe", "Project", "--no-examples", "--dir"]).arg(&me).output().unwrap().stdout).to_string();
    assert!(md.contains("| rate | number (added here) |"), "{}", md);
    // instances say where each row comes from, beside the rows
    let all = cli(&me, &["instances", "Project"]);
    let rows = all["rows"].as_array().unwrap_or_else(|| panic!("{}", all));
    assert_eq!(rows.len(), 2);
    assert_eq!(all["row_from"], json!(["types/my-rows.yaml", "types/my-rows.yaml"]), "{}", all);
    assert!(rows.iter().all(|r| r.get("from").is_none()), "{:?}", rows);
    assert_eq!(rows[0]["rate"], 90);
    // where_is names the file the rows live in
    let w = cli(&me, &["where", "Project"]);
    assert_eq!(w["extension"], "types/my-rows.yaml", "{}", w);
    // a grade on Project holds while only the rows this space adds change: they are data
    let out = bin().args(["trust", "accept", "Project", "--kind", "entity", "--by", "Sam", "--no-examples", "--dir"]).arg(&me).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let graded = |me: &Path| -> Json {
        let all = cli(me, &["trust", "list"]);
        all["items"].as_array().unwrap().iter().find(|i| i["kind"] == "entity" && i["name"] == "Project").cloned().unwrap_or_else(|| panic!("{}", all))
    };
    assert_eq!(graded(&me)["grade"], "accepted", "{}", graded(&me));
    fs::write(me.join("types/my-rows.yaml"), format!("{}  - {{ project_id: blog, name: The blog, status: active }}\n", SAMS_ROWS)).unwrap();
    let g = graded(&me);
    assert_eq!(g["grade"], "accepted", "{}", g);
    assert!(g.get("changed_since").map(|c| c.is_null()).unwrap_or(true), "{}", g);
}

#[test]
fn a_rule_from_the_pack_runs_over_rows_an_extension_adds() {
    let tmp = Tmp::new("extend-rule");
    let me = built_on(&tmp, true);
    fs::create_dir_all(me.join("types")).unwrap();
    fs::write(me.join("types/routines.yaml"), "entity: Routine\nextend: true\ninstances:\n  - { routine_id: friday-report, name: Friday report, schedule: every Friday 9am, needs_review: true }\n").unwrap();
    let (errors, _) = diagnostics(&me);
    assert!(errors.is_empty(), "{:?}", errors);
    // the row is found by its key, and PER-004 reads it
    let (verdict, rs, all) = check(&me, "run_routine", &["routine=friday-report", "reviewed=false"]);
    assert_eq!(verdict, "fail", "{}", all);
    assert!(!passed(&rs, "PER-004"));
    let (verdict, _, all) = check(&me, "run_routine", &["routine=friday-report", "reviewed=true"]);
    assert_eq!(verdict, "pass", "{}", all);
}

#[test]
fn set_row_on_a_used_entity_names_the_pack_until_the_preview_is_on_then_writes_the_extension() {
    let tmp = Tmp::new("extend-row");
    // preview off: the sentence naming the pack and the preview, not a file error
    let me = built_on(&tmp, false);
    let set = |key: &str, name: &str| json!({ "op": "set_row", "type": "Project", "key": key, "set": { "name": name, "status": "active" }, "reason": "Sam started it" });
    let r = mcp(&me, &[("propose_patch", set("acme-site", "Acme homepage"))]);
    let (failed, text) = reply(&r[0]);
    assert!(failed, "{}", text);
    assert!(text.contains("Project comes from pack personal; turn on the `extend` preview (`lorefile preview on extend`) to add to it here, or copy the entity"), "{}", text);
    assert!(!text.contains("No such file"), "{}", text);
    assert!(!me.join("types").exists(), "nothing written");
    // a field op on a used entity says the same kind of thing
    let r = mcp(&me, &[("propose_patch", json!({ "op": "set_type_description", "type": "Project", "text": "Mine", "reason": "x" }))]);
    let (failed, text) = reply(&r[0]);
    assert!(failed && text.contains("Project comes from pack personal, so this space can't change it"), "{}", text);

    // preview on: the first row makes types/project.yaml, the second goes into it
    let tmp2 = Tmp::new("extend-row-on");
    let me = built_on(&tmp2, true);
    let r = mcp(&me, &[("propose_patch", set("acme-site", "Acme homepage")), ("propose_patch", set("home", "The house move"))]);
    for x in &r {
        let (failed, text) = reply(x);
        assert!(!failed, "{}", text);
        let j: Json = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{}", text));
        assert_eq!(j["errors"], 0, "{}", j);
    }
    let file = fs::read_to_string(me.join("types/project.yaml")).unwrap();
    assert!(file.contains("entity: Project") && file.contains("extend: true") && file.contains("acme-site") && file.contains("home"), "{}", file);
    assert!(!file.contains("description:"), "only rows: {}", file);
    let (errors, warnings) = diagnostics(&me);
    assert!(errors.is_empty() && warnings.iter().all(|w| w.starts_with("W153")), "{:?} {:?}", errors, warnings);
    assert_eq!(cli(&me, &["instances", "Project"])["total"], 2);
    // a new field on a used entity goes into the same file
    let r = mcp(&me, &[("propose_patch", json!({ "op": "add_property", "type": "Project", "property": "rate", "datatype": "number", "reason": "billing" }))]);
    let (failed, text) = reply(&r[0]);
    assert!(!failed, "{}", text);
    assert!(fs::read_to_string(me.join("types/project.yaml")).unwrap().contains("rate:"));
    let d = cli(&me, &["describe", "Project"]);
    assert_eq!(d["properties"].as_array().unwrap().iter().find(|p| p["name"] == "rate").unwrap()["added_in"], "types/project.yaml", "{}", d);
    // with the preview on, a change to the pack's entity says what is true here (the 0.4.4 review, engineer 4)
    let r = mcp(&me, &[("propose_patch", json!({ "op": "set_type_description", "type": "Project", "text": "Mine", "reason": "x" }))]);
    let (failed, text) = reply(&r[0]);
    assert!(failed && text.contains("an extension (`extend: true`) only adds fields and rows") && !text.contains("turn on the `extend` preview"), "{}", text);
}

#[test]
fn an_extension_only_adds_and_says_what_it_cannot_do() {
    let tmp = Tmp::new("extend-no");
    let me = built_on(&tmp, true);
    fs::create_dir_all(me.join("types")).unwrap();
    let errors_for = |text: &str| -> Vec<String> {
        fs::write(me.join("types/x.yaml"), text).unwrap();
        diagnostics(&me).0
    };
    // a field the pack has
    let e = errors_for("entity: Project\nextend: true\nproperties:\n  status: { type: string }\n");
    assert!(e.iter().any(|e| e.starts_with("E044 `status` already exists on Project from pack personal; a change to a pack field needs an override")), "{:?}", e);
    // a row the pack has: Person ships the owner, `me`
    let e = errors_for("entity: Person\nextend: true\ninstances:\n  - { person_id: me, name: Someone else }\n");
    assert!(e.iter().any(|e| e.starts_with("E044 Person's row `me` already exists in pack personal")), "{:?}", e);
    // a binding (the issue's first attempt): an extension holds fields and rows only
    let e = errors_for("entity: Project\nextend: true\nsource: { connection: sheet, table: projects }\n");
    assert!(e.iter().any(|e| e.starts_with("E044 `source:` on Project in types/x.yaml: an extension adds fields and rows to pack personal's Project, nothing else")), "{:?}", e);
    // words of its own
    let e = errors_for("entity: Project\nextend: true\ndescription: Mine now.\n");
    assert!(e.iter().any(|e| e.starts_with("E044 `description:` on Project")), "{:?}", e);
    // a key field
    let e = errors_for("entity: Project\nextend: true\nproperties:\n  code: { type: string, key: true }\n");
    assert!(e.iter().any(|e| e.starts_with("E044 `code` on Project in types/x.yaml is a key field")), "{:?}", e);
    // an entity no base defines
    let e = errors_for("entity: Invoice\nextend: true\nproperties:\n  invoice_id: { type: string, key: true }\n");
    assert!(e.iter().any(|e| e.starts_with("E044 Invoice in types/x.yaml says `extend: true`, but no pack or space this one uses defines Invoice")), "{:?}", e);
    // a plain copy is still an override (W147), as before
    fs::remove_file(me.join("types/x.yaml")).unwrap();
    fs::write(me.join("types/x.yaml"), "entity: Routine\ndescription: Mine.\nproperties:\n  routine_id: { type: string, key: true }\n").unwrap();
    let (_, w) = diagnostics(&me);
    assert!(w.iter().any(|w| w.starts_with("W147")), "{:?}", w);
}

/// The 0.4.4 security review, 1: an extension under `private/` (which never leaves this computer) of
/// an entity that is shown is E044, and nothing of it is laid on: its rows are in no answer, export
/// or edit, with or without private.
#[test]
fn an_extension_under_private_of_a_shown_entity_is_refused_and_its_rows_never_show() {
    let tmp = Tmp::new("extend-private");
    let me = built_on(&tmp, true);
    fs::create_dir_all(me.join("private")).unwrap();
    fs::write(me.join("private/project-extra.yaml"), "entity: Project\nextend: true\nproperties:\n  margin: { type: number, description: SECRETEXT our margin. }\ninstances:\n  - { project_id: SECRETROW, name: Hidden, status: active, margin: 5 }\n").unwrap();
    let (errors, _) = diagnostics(&me);
    assert!(errors.iter().any(|e| e.starts_with("E044 Project in private/project-extra.yaml extends pack personal's Project, which is shown") && e.contains("so a file under `private/` can't hold them")), "{:?}", errors);
    let said = |args: &[&str]| -> String {
        let out = bin().args(args).args(["--no-examples", "--dir"]).arg(&me).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    for args in [vec!["--json", "instances", "Project"], vec!["--json", "--include-private", "instances", "Project"], vec!["--json", "describe", "Project"], vec!["--json", "where", "Project"]] {
        let out = said(&args);
        assert!(!out.contains("SECRETROW") && !out.contains("SECRETEXT") && !out.contains("project-extra"), "{:?}: {}", args, out);
    }
    let r = mcp(&me, &[("instances", json!({ "type": "Project" }))]);
    let (_, text) = reply(&r[0]);
    assert!(!text.contains("SECRETROW"), "{}", text);
    // the exports
    let out_dir = tmp.0.join("exp");
    let o = bin().args(["export", "--ossie", "--no-examples", "--dir"]).arg(&me).arg("--out").arg(&out_dir).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    for e in fs::read_dir(&out_dir).unwrap() {
        let text = fs::read_to_string(e.unwrap().path()).unwrap_or_default();
        assert!(!text.contains("SECRETROW") && !text.contains("SECRETEXT"), "{}", text);
    }
    // Turtle needs the `rdf` feature; the CSV-only program has no `export --rdf`
    #[cfg(feature = "rdf")]
    {
        let ttl = tmp.0.join("x.ttl");
        let o = bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(&me).arg("--out").arg(&ttl).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let text = fs::read_to_string(&ttl).unwrap();
        assert!(!text.contains("SECRETROW") && !text.contains("SECRETEXT"), "{}", text);
    }
    // an agent's set_row on the hidden row's key never writes the private file
    let before = fs::read_to_string(me.join("private/project-extra.yaml")).unwrap();
    let _ = mcp(&me, &[("propose_patch", json!({ "op": "set_row", "type": "Project", "key": "SECRETROW", "set": { "name": "x", "status": "active" }, "reason": "r" }))]);
    assert_eq!(fs::read_to_string(me.join("private/project-extra.yaml")).unwrap(), before);
}
