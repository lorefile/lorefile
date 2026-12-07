//! A folder of Markdown notes as a read-only data source (`kind: markdown`, #70;
//! specs/2026-12-07-issue-70-markdown-source.md), end to end with the real binary: each note's
//! front matter is a row, typed by the field and never by YAML's guess, read in place and never
//! written; notes without front matter are skipped and counted (W167); private and personal fields
//! are handled as for csv rows. Every name here is made up: Sam, a solo consultant, keeps one note
//! per client.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-md-source-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
    fn put(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str = "connection: client_notes\nkind: markdown\npath: notes/Clients\nglob: \"*.md\"\nsensitivity: internal\ndescription: One note per client, kept in a notes app.\n";

/// Sam's space: `Client` read from `notes/Clients`, two notes as the issue has them, a README with
/// no front matter, and a check that reads a client's status. `fields` replaces the entity's fields
/// after its key; `binding` its `source:`.
fn sam(tmp: &Tmp, binding: &str, fields: &str) -> PathBuf {
    let dir = tmp.0.join("sam");
    let put = |rel: &str, text: &str| tmp.put(&format!("sam/{}", rel), text);
    put("ontology.yaml", "name: sam\nformat: 5\ndescription: Sam's consulting.\nareas:\n  - name: Work\n    description: Paid work.\n");
    put("sources/client_notes.yaml", SOURCE);
    put("types/client.yaml", &format!("entity: Client\ndescription: Someone Sam works for.\narea: Work\nsource: {}\nproperties:\n  client: {{ type: string, key: true, description: The client's short name. }}\n{}", binding, fields));
    put("actions/send_invoice.yaml", "action: send_invoice\ndescription: Send a client this month's invoice.\ninputs:\n  client: Client\napprovals:\n  - by: Sam\n");
    put("constraints.yaml", "constraints:\n  - id: CL-001\n    name: Only active clients are invoiced\n    applies_to: send_invoice\n    rule: client.status == \"active\"\n    severity: block\n");
    put("notes/Clients/Acme Shop.md", "---\nclient: acme-shop\nstatus: active\nrate: 90\nnext_invoice: 2027-01-01\ncode: 007\n---\nPrefers email. Pays in 14 days.\n");
    put("notes/Clients/Blue Cafe.md", "---\nclient: blue-cafe\nstatus: paused\nrate: 75\nnext_invoice:\ncode: 120 # the old code\nsince: 2025\n---\nOn hold until spring.\n");
    put("notes/Clients/README.md", "# Clients\n\nOne note per client. This one has no front matter.\n");
    dir
}

const FIELDS: &str = "  status: { type: string, description: active or paused. }\n  rate: { type: number, description: Per hour. }\n  next_invoice: { type: date, description: When the next invoice goes out. }\n  code: { type: string, description: The client's code as written. }\n";
const BINDING: &str = "{ connection: client_notes, table: \"*.md\", key: client }";

fn cli(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

fn cli_json(dir: &Path, args: &[&str]) -> Json {
    let mut all = vec!["--json"];
    all.extend_from_slice(args);
    let (_, out, err) = cli(dir, &all);
    serde_json::from_str(&out).unwrap_or_else(|_| panic!("{:?}: {}{}", args, out, err))
}

fn coded(dir: &Path, code: &str) -> Vec<String> {
    cli_json(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn rows(dir: &Path, entity: &str) -> Vec<Json> {
    cli_json(dir, &["instances", entity])["rows"].as_array().cloned().unwrap_or_default()
}

#[test]
fn each_note_is_a_row_typed_by_its_field_and_never_by_yamls_guess() {
    let tmp = Tmp::new("rows");
    let dir = sam(&tmp, BINDING, FIELDS);
    let r = rows(&dir, "Client");
    assert_eq!(r.len(), 2, "{:?}", r);
    // in file-name order; a number field is a number, a date stays the date as written
    assert_eq!(r[0]["client"], "acme-shop");
    assert_eq!(r[0]["status"], "active");
    assert_eq!(r[0]["rate"].as_f64(), Some(90.0), "{}", r[0]);
    assert_eq!(r[0]["next_invoice"], "2027-01-01");
    // `code: 007` in a text field is the text "007", not the number 7 YAML would read
    assert_eq!(r[0]["code"], "007", "{}", r[0]);
    // an empty value is null; a comment after a value is not part of it
    assert!(r[1]["next_invoice"].is_null(), "{}", r[1]);
    assert_eq!(r[1]["code"], "120", "{}", r[1]);
    // a key no field reads is kept as text, as a csv file's extra column is
    assert_eq!(r[1]["since"], "2025", "{}", r[1]);
    // the body is not a field
    assert!(!r[0].to_string().contains("Prefers email"), "{}", r[0]);
    // one row by its key, as `instances(key=…)` finds it
    let mut a = Agent::start(&dir);
    let one: Json = serde_json::from_str(&a.tool("instances", json!({ "type": "Client", "key": "blue-cafe" }))).unwrap();
    assert_eq!(one["status"], "paused");
}

#[test]
fn where_is_says_markdown_readable_here_and_counts_the_note_it_skipped() {
    let tmp = Tmp::new("where");
    let dir = sam(&tmp, BINDING, FIELDS);
    let w = cli_json(&dir, &["where", "Client"]);
    assert_eq!(w["kind"], "markdown", "{}", w);
    assert_eq!(w["readable_here"], true, "{}", w);
    assert_eq!(w["row_count"], 2, "{}", w);
    assert_eq!(w["path"], "notes/Clients/*.md", "{}", w);
    assert_eq!(w["skipped"]["words"], "1 note skipped: no front matter", "{}", w);
    assert_eq!(w["skipped"]["first"], json!(["README.md: no front matter"]), "{}", w);
    assert!(w["hint"].as_str().unwrap().contains("1 note skipped: no front matter"), "{}", w);
    assert!(w["recipe"]["words"].as_str().unwrap().contains("instances(type=\"Client\")"), "{}", w);
    // instances says so too, beside the rows
    let i = cli_json(&dir, &["instances", "Client"]);
    assert_eq!(i["skipped"], "1 note skipped: no front matter", "{}", i);
    let mut a = Agent::start(&dir);
    let j: Json = serde_json::from_str(&a.tool("instances", json!({ "type": "Client" }))).unwrap();
    assert_eq!(j["skipped"], "1 note skipped: no front matter", "{}", j);
    // validate: a README with no front matter is a person's own note, not a mistake: no W167
    // (0.4.4 review), and the space has no error
    assert!(coded(&dir, "W167").is_empty(), "{:?}", coded(&dir, "W167"));
    assert!(cli_json(&dir, &["validate"])["ok"] == true);
    // a source kind Lorefile knows: no W138
    assert!(coded(&dir, "W138").is_empty(), "{:?}", coded(&dir, "W138"));
}

#[test]
fn bad_front_matter_and_a_duplicate_key_are_skipped_and_w167_pairs_each_note_with_its_reason() {
    let tmp = Tmp::new("skips");
    let dir = sam(&tmp, BINDING, FIELDS);
    tmp.put("sam/notes/Clients/Bad.md", "---\n- just\n- a list\n---\n");
    tmp.put("sam/notes/Clients/Broken.md", "---\nclient: [unclosed\n---\n");
    tmp.put("sam/notes/Clients/Copy of Acme.md", "---\nclient: acme-shop\nstatus: paused\n---\n");
    tmp.put("sam/notes/Clients/Empty.md", "---\n---\n");
    tmp.put("sam/notes/Clients/Scratch.md", "nothing here\n");
    let w = cli_json(&dir, &["where", "Client"]);
    assert_eq!(w["row_count"], 2, "{}", w);
    assert_eq!(w["skipped"]["notes"], 6, "{}", w);
    // the first note with a key wins, in file-name order: Acme Shop.md, then Copy of Acme.md is skipped
    assert_eq!(rows(&dir, "Client")[0]["status"], "active");
    // broken YAML and YAML that isn't `key: value` lines are said apart, in a note keeper's words
    let words = w["skipped"]["words"].as_str().unwrap();
    assert_eq!(words, "6 notes skipped: front matter that isn't `key: value` lines (2), front matter that can't be read (1), a key another note has (1), no front matter (2)", "{}", w);
    assert_eq!(w["skipped"]["first"], json!(["Bad.md: front matter that isn't `key: value` lines", "Broken.md: front matter that can't be read", "Copy of Acme.md: a key another note has"]), "{}", w);
    // W167: the mistakes only, each of the first three with its reason, and what to do
    let w167 = coded(&dir, "W167");
    assert_eq!(w167.len(), 1, "{:?}", w167);
    let m = &w167[0];
    assert!(m.starts_with("type `Client`: 4 notes skipped: front matter that isn't `key: value` lines (2), front matter that can't be read (1), a key another note has (1) in notes/Clients/*.md, so none of them is a row (Bad.md: front matter that isn't `key: value` lines; Broken.md: front matter that can't be read; Copy of Acme.md: a key another note has; and 1 more)."), "{}", m);
    assert!(m.contains("Fix each one's front matter") && m.contains("or move it out of the folder") && m.contains("a note with no front matter is never a row and needs nothing"), "{}", m);
    assert!(!m.contains("README.md") && !m.contains("Scratch.md"), "{}", m);
}

#[test]
fn a_note_with_front_matter_but_no_key_is_skipped_and_counted_not_a_row() {
    let tmp = Tmp::new("nokey");
    let dir = sam(&tmp, BINDING, FIELDS);
    tmp.put("sam/notes/Clients/Template.md", "---\ntags: [template]\n---\n");
    tmp.put("sam/notes/Clients/No Key.md", "---\nstatus: active\nrate: 60\n---\n");
    let r = rows(&dir, "Client");
    assert_eq!(r.len(), 2, "a template and a note with no `client` are not clients: {:?}", r);
    assert!(r.iter().all(|x| x["client"].is_string()), "{:?}", r);
    let w = cli_json(&dir, &["where", "Client"]);
    assert_eq!(w["row_count"], 2, "{}", w);
    assert_eq!(w["skipped"]["by"]["no `client`"], 2, "{}", w);
    let w167 = coded(&dir, "W167");
    assert!(w167.len() == 1 && w167[0].contains("No Key.md: no `client`") && w167[0].contains("Template.md: no `client`"), "{:?}", w167);
}

#[test]
fn past_5000_notes_the_rest_are_counted_and_w167_says_so() {
    let tmp = Tmp::new("many");
    let dir = sam(&tmp, BINDING, FIELDS);
    // the folder's names sort as: Acme Shop.md, Blue Cafe.md, README.md, then c0001.md …
    for i in 1..=5_003 {
        tmp.put(&format!("sam/notes/Clients/c{:04}.md", i), &format!("---\nclient: c{:04}\nstatus: active\n---\n", i));
    }
    let w = cli_json(&dir, &["where", "Client"]);
    assert_eq!(w["row_count"], 4_999, "{}", w["skipped"]);
    assert_eq!(w["skipped"]["by"]["past the first 5,000 notes"], 6, "{}", w["skipped"]);
    assert_eq!(w["skipped"]["words"], "7 notes skipped: no front matter (1), past the first 5,000 notes (6)", "{}", w["skipped"]);
    let w167 = coded(&dir, "W167");
    assert!(w167.len() == 1 && w167[0].starts_with("type `Client`: 6 notes skipped: past the first 5,000 notes in notes/Clients/*.md") && w167[0].contains("A folder is read up to its first 5,000 notes"), "{:?}", w167);
}

#[test]
fn the_file_name_is_the_key_with_key_from_filename_as_written() {
    let tmp = Tmp::new("stem");
    let dir = sam(&tmp, "{ connection: client_notes, table: \"*.md\", key: client }", FIELDS);
    tmp.put("sam/sources/client_notes.yaml", &format!("{}key_from: filename\n", SOURCE));
    let r = rows(&dir, "Client");
    let keys: Vec<&str> = r.iter().map(|x| x["client"].as_str().unwrap()).collect();
    assert_eq!(keys, vec!["Acme Shop", "Blue Cafe"], "spaces and capitals kept: {:?}", r);
    let mut a = Agent::start(&dir);
    let one: Json = serde_json::from_str(&a.tool("instances", json!({ "type": "Client", "key": "Blue Cafe" }))).unwrap();
    assert_eq!(one["status"], "paused", "{}", one);
    // the setting the README teaches validates clean: its name holds "key", and it holds none (no
    // W130), and `where_is` shows its value
    let v = cli_json(&dir, &["validate"]);
    assert!(v["ok"] == true && v["diagnostics"].as_array().unwrap().iter().all(|d| d["code"] != "W130" && d["code"] != "W167"), "{}", v);
    assert_eq!(cli_json(&dir, &["where", "Client"])["config"]["key_from"], "filename");
}

#[test]
fn a_key_from_other_than_filename_is_warned_about_naming_the_value_it_takes() {
    let tmp = Tmp::new("keyfrom");
    let dir = sam(&tmp, BINDING, FIELDS);
    tmp.put("sam/sources/client_notes.yaml", &format!("{}key_from: file\n", SOURCE));
    let w167 = coded(&dir, "W167");
    assert_eq!(w167, vec!["source `client_notes`: `key_from` takes `filename`, and `file` is not read, so each note's key comes from its front matter. Write `key_from: filename` to key each note by its file name, or take the setting out".to_string()], "{:?}", w167);
    // the notes' own `client:` keys them, as the warning says
    assert_eq!(rows(&dir, "Client")[0]["client"], "acme-shop");
}

#[test]
fn a_bindings_table_narrows_the_sources_glob_for_that_entity() {
    let tmp = Tmp::new("narrow");
    let dir = sam(&tmp, "{ connection: client_notes, table: \"A*.md\", key: client }", FIELDS);
    let r = rows(&dir, "Client");
    assert_eq!(r.len(), 1, "{:?}", r);
    assert_eq!(r[0]["client"], "acme-shop");
    // README.md doesn't match `A*.md`: nothing is skipped
    assert!(cli_json(&dir, &["where", "Client"])["skipped"].is_null());
    // `**` is refused in words, never read as one folder, and `validate` says so too
    let tmp3 = Tmp::new("deep");
    let dir3 = sam(&tmp3, "{ connection: client_notes, table: \"**/*.md\", key: client }", FIELDS);
    let (ok, _, err) = cli(&dir3, &["--json", "instances", "Client"]);
    assert!(!ok && err.contains("`**`"), "{}", err);
    let w167 = coded(&dir3, "W167");
    assert!(w167.len() == 1 && w167[0].contains("`**`, which this release does not read"), "{:?}", w167);
}

#[test]
fn a_notes_binding_with_no_table_is_e012_as_on_0_4_3() {
    // 0.4.3 gives E012 for a binding with no `table`, whatever the kind: 0.4.4 gives the same, so a
    // space that is valid here is valid on the copy before (STABILITY rule 1)
    let tmp = Tmp::new("notable");
    let dir = sam(&tmp, "{ connection: client_notes, key: client }", FIELDS);
    let e012 = coded(&dir, "E012");
    assert_eq!(e012, vec!["type `Client` binds to `client_notes` but names no `table`".to_string()], "{:?}", e012);
    assert!(cli_json(&dir, &["validate"])["ok"] == false);
}

#[test]
fn filter_and_convert_apply_to_notes_as_to_csv_rows() {
    let tmp = Tmp::new("filter");
    let dir = sam(&tmp, "{ connection: client_notes, table: \"*.md\", key: client, filter: { status: active }, convert: { rate: { divide_by: 10 } } }", FIELDS);
    let r = rows(&dir, "Client");
    assert_eq!(r.len(), 1, "{:?}", r);
    assert_eq!(r[0]["client"], "acme-shop");
    assert_eq!(r[0]["rate"].as_f64(), Some(9.0), "{}", r[0]);
}

#[test]
fn a_check_reads_a_clients_status_from_the_note() {
    let tmp = Tmp::new("check");
    let dir = sam(&tmp, BINDING, FIELDS);
    let pass = cli_json(&dir, &["check", "send_invoice", "client=acme-shop"]);
    assert_eq!(pass["verdict"], "pass", "{}", pass);
    let fail = cli_json(&dir, &["check", "send_invoice", "client=blue-cafe"]);
    assert_eq!(fail["verdict"], "fail", "{}", fail);
    // a client with no note: the rule can't be read, never a pass
    let unknown = cli_json(&dir, &["check", "send_invoice", "client=nobody"]);
    assert_ne!(unknown["verdict"], "pass", "{}", unknown);
}

#[test]
fn private_and_personal_fields_are_handled_as_for_csv_rows() {
    let tmp = Tmp::new("private");
    let fields = "  status: { type: string, description: active or paused. }\n  rate: { type: number, description: Per hour., private: true }\n  next_invoice: { type: date, description: When the next invoice goes out. }\n  code: { type: string, sensitivity: personal, description: The client's code. }\n";
    let dir = sam(&tmp, BINDING, fields);
    // the CLI: no `rate` column without --include-private, the personal code masked either way
    let plain = rows(&dir, "Client");
    assert!(plain.iter().all(|r| r.get("rate").is_none()), "{:?}", plain);
    assert_eq!(plain[0]["code"], "•••", "{:?}", plain);
    let all = cli_json(&dir, &["--include-private", "instances", "Client"])["rows"].as_array().cloned().unwrap();
    assert_eq!(all[0]["rate"].as_f64(), Some(90.0), "{:?}", all);
    assert_eq!(all[0]["code"], "•••", "{:?}", all);
    // MCP: the same door
    let mut a = Agent::start(&dir);
    let j: Json = serde_json::from_str(&a.tool("instances", json!({ "type": "Client" }))).unwrap();
    let r = j["rows"].as_array().unwrap();
    assert!(r.iter().all(|x| x.get("rate").is_none()) && r[0]["code"] == "•••", "{}", j);
    // a check still reads the values themselves
    assert_eq!(cli_json(&dir, &["check", "send_invoice", "client=acme-shop"])["verdict"], "pass");
}

#[test]
fn a_task_summary_names_a_clients_note_row() {
    // #69 and #70 together: a row read from a note is a row the task can name
    let tmp = Tmp::new("task");
    let dir = sam(&tmp, BINDING, FIELDS);
    let (ok, out, err) = cli(&dir, &["summary", "--task", "invoice blue-cafe", "--max-words", "200"]);
    assert!(ok, "{}", err);
    assert!(out.contains("\nRows\n  Client blue-cafe: status: paused · rate: 75 · code: 120\n"), "{}", out);
}

#[test]
fn a_folder_kept_elsewhere_is_read_with_data_dir_and_is_w132_without() {
    let elsewhere = Tmp::new("elsewhere");
    elsewhere.put("Acme.md", "---\nclient: acme-shop\nstatus: active\n---\n");
    let real = fs::canonicalize(&elsewhere.0).unwrap();
    let tmp = Tmp::new("far");
    let dir = sam(&tmp, BINDING, FIELDS);
    tmp.put("sam/sources/client_notes.yaml", &SOURCE.replace("path: notes/Clients", &format!("path: '{}'", real.display())));
    let w132 = coded(&dir, "W132");
    assert_eq!(w132.len(), 1, "{:?}", w132);
    let (ok, _, err) = cli(&dir, &["--json", "instances", "Client"]);
    assert!(!ok && err.contains("outside the space's folder"), "{}", err);
    let dd = real.to_str().unwrap();
    let (ok, out, err) = cli(&dir, &["--json", "instances", "Client", "--data-dir", dd]);
    assert!(ok && out.contains("acme-shop"), "{}{}", out, err);
    // the notes view never writes into a folder a source of the space reads
    let (ok, _, err) = cli(&dir, &["export", "--markdown", "--out", dd, "--data-dir", dd]);
    assert!(!ok && err.contains("that folder is a source of this space"), "{}", err);
    assert_eq!(fs::read_dir(&real).unwrap().count(), 1, "nothing was written");
}

#[test]
fn set_row_is_refused_on_an_entity_read_from_notes() {
    let tmp = Tmp::new("set-row");
    let dir = sam(&tmp, BINDING, FIELDS);
    let mut a = Agent::start(&dir);
    let (text, error) = a.call("propose_patch", json!({ "op": "set_row", "type": "Client", "key": "acme-shop", "set": { "status": "paused" }, "reason": "Sam paused Acme." }));
    assert!(error && text.contains("rows from notes are read in place; edit the note"), "{}", text);
    // and nothing was written to the note
    assert!(fs::read_to_string(dir.join("notes/Clients/Acme Shop.md")).unwrap().contains("status: active"));
}

#[test]
fn a_copy_that_doesnt_know_the_kind_keeps_the_source_with_w138() {
    // what an older Lorefile reads: the same files with a kind word it doesn't know give W138, no error
    let tmp = Tmp::new("older");
    let dir = sam(&tmp, BINDING, FIELDS);
    tmp.put("sam/sources/client_notes.yaml", &SOURCE.replace("kind: markdown", "kind: markdownx"));
    let v = cli_json(&dir, &["validate"]);
    let ds = v["diagnostics"].as_array().unwrap();
    assert!(ds.iter().all(|d| d["code"].as_str().unwrap().starts_with('W')), "{:?}", ds);
    assert!(ds.iter().any(|d| d["code"] == "W138"), "{:?}", ds);
    assert!(rows(&dir, "Client").is_empty(), "an unknown kind is declared only");
}

#[cfg(unix)]
#[test]
fn a_link_named_with_a_wildcard_never_reads_past_the_fence() {
    // 0.4.4 security review: a link whose name has `*`, `?` or `[` was taken for a pattern and
    // read without following it. Now every name on disk is judged by where it really is.
    use std::os::unix::fs::symlink;
    let outside = Tmp::new("outside");
    outside.put("secretnotes/secret.md", "---\nclient: OUTSIDE-SECRET\nstatus: leaked\n---\n");
    outside.put("secretnotes/two.md", "---\nclient: OUTSIDE-2\nstatus: leaked\n---\n");
    outside.put("csvdir/clients.csv", "client_id,name\nOUT-1,Outside Row\n");
    let far = fs::canonicalize(&outside.0).unwrap();
    let tmp = Tmp::new("fence");
    let dir = sam(&tmp, BINDING, FIELDS);
    let notes = dir.join("notes/Clients");
    for (name, target) in [("plain-link.md", "secret.md"), ("wild[1].md", "secret.md"), ("what?.md", "two.md"), ("star*.md", "two.md")] {
        symlink(far.join("secretnotes").join(target), notes.join(name)).unwrap();
    }
    // each note: only Sam's two are rows; the four links are counted, never read
    let r = rows(&dir, "Client");
    assert_eq!(r.len(), 2, "{:?}", r);
    assert!(!serde_json::to_string(&r).unwrap().contains("OUTSIDE"), "{:?}", r);
    let w = cli_json(&dir, &["where", "Client"]);
    assert_eq!(w["skipped"]["by"]["a link to a file outside the space"], 4, "{}", w);
    // a whole folder under a wildcard name: W132, and refused
    symlink(far.join("secretnotes"), dir.join("notes/out[1]")).unwrap();
    tmp.put("sam/sources/client_notes.yaml", &SOURCE.replace("path: notes/Clients", "path: \"notes/out[1]\""));
    let (ok, out, err) = cli(&dir, &["--json", "instances", "Client"]);
    assert!(!ok && err.contains("outside the space's folder") && !out.contains("OUTSIDE"), "{}{}", out, err);
    assert_eq!(coded(&dir, "W132").len(), 1, "{:?}", coded(&dir, "W132"));
    // a csv folder under a wildcard name, which 0.4.3 read: refused too
    symlink(far.join("csvdir"), dir.join("da?a")).unwrap();
    tmp.put("sam/sources/far_files.yaml", "connection: far_files\nkind: csv\npath: \"da?a\"\n");
    tmp.put("sam/types/far.yaml", "entity: Far\ndescription: Rows kept by a link.\narea: Work\nsource: { connection: far_files, table: clients, key: client_id }\nproperties:\n  client_id: { type: string, key: true, description: The id. }\n  name: { type: string, description: The name. }\n");
    let (ok, out, err) = cli(&dir, &["--json", "instances", "Far"]);
    assert!(!out.contains("Outside Row"), "{}{}", out, err);
    assert!(!ok || cli_json(&dir, &["instances", "Far"])["rows"].as_array().map_or(true, |r| r.is_empty()), "{}{}", out, err);
    assert!(coded(&dir, "W132").iter().any(|m| m.contains("far_files")), "{:?}", coded(&dir, "W132"));
}
