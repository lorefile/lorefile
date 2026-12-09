//! `lorefile migrate` on disk (format 5 spec, build step 2): the same table as the in-memory read,
//! applied to text so comments and layout stay; a dry run that writes nothing; one commit; grades
//! kept; refused when the result would not compile or proposals wait; a backup folder for a space
//! with no history; bases first on a folder of spaces; going down a format is a report only.
//! Every space here is made up.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::Value as Json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dir(PathBuf);
impl Dir {
    fn new(tag: &str) -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-mig-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

/// `lorefile migrate …` in `dir`: (exit code, stdout, stderr).
fn migrate(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("migrate").args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

fn migrate_json(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("migrate").args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn validate(dir: &Path) -> Vec<Json> {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stdout)));
    j["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn count(ds: &[Json], code: &str) -> usize {
    ds.iter().filter(|d| d["code"] == code).count()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Every file's text under a folder, by path: what "nothing written" compares.
fn snapshot(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, String)>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                walk(base, &e.path(), out);
            } else {
                out.push((e.path().strip_prefix(base).unwrap().to_string_lossy().to_string(), fs::read_to_string(e.path()).unwrap_or_default()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// The fixtures kept in older formats on purpose (every shipped example and pack moved to format 5
/// with this command, build step 3).
fn older() -> Vec<PathBuf> {
    ["tests/fixtures/format2", "tests/fixtures/format3", "tests/fixtures/format4-everything", "tests/fixtures/website-0-3-5"].iter().map(|d| root().join(d)).collect()
}

/// A small format 4 shop with comments, an approver that reads as a sentence and a link written in
/// another spelling.
fn shop4(d: &Dir) {
    d.write("ontology.yaml", "# The shop.\nname: shop\nformat: 4\ndomains:\n  - name: Orders\n    types: [Order]\n");
    d.write("types/order.yaml", "# One order.\ntype: Order\ndescription: One order.\ndomain: Orders\nproperties:\n  order_id: { type: string, key: true, description: The id. }   # never reused\n\n  total: { type: number, description: What it cost. }\nrelationships:\n  lines: { to: Line, cardinality: 1:N, description: Its lines. }\n");
    d.write("types/line.yaml", "type: Line\ndescription: One line.\ndomain: Orders\nproperties:\n  line_id: { type: string, key: true, description: The id. }\n");
    d.write("actions/refund.yaml", "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\n# who says yes\nrequires_approval_from: Nobody under $50; Store manager up to $500; Owner above\n");
}

#[test]
fn every_shipped_space_is_format_5_already() {
    for group in ["examples", "packs"] {
        for e in fs::read_dir(root().join(group)).unwrap().flatten() {
            if !e.path().join("ontology.yaml").exists() {
                continue;
            }
            let (code, out, _) = migrate(&e.path(), &["--dry-run"]);
            assert_eq!(code, 0, "{}", e.path().display());
            assert!(out.contains("already format 5"), "{}: {}", e.path().display(), out);
        }
    }
}

#[test]
fn every_older_fixture_moves_as_text_and_compiles() {
    for src in older() {
        let top = Dir::new("shipped");
        // each fixture beside the base it uses (`uses: [{ space: format4-base }]`)
        let name = src.file_name().unwrap().to_string_lossy().to_string();
        copy_dir(&src, &top.0.join(&name));
        copy_dir(&root().join("tests/fixtures/format4-base"), &top.0.join("format4-base"));
        let d = Dir(top.0.join(&name));
        let before = validate(&d.0);
        let plan = migrate_json(&d.0, &["--dry-run"]);
        let files = plan["files"].as_array().cloned().unwrap_or_default();
        let rewritten: Vec<&Json> = files.iter().filter(|f| f["rewritten"] == true).collect();
        assert!(rewritten.is_empty(), "{}: every line moves as text (the text result, parsed, equals the in-memory one): {:?}", src.display(), rewritten);
        if src.ends_with("format4-everything") {
            // it keeps a key a param doesn't read on purpose (W165 in format 4), which format 5
            // refuses: the move takes it out and lists it for a person (0.4.0 review, O3)
            assert!(plan["wants_you"].to_string().contains("param `region`: `unit:` taken out"), "{}", plan);
        }
        assert!(plan["new_errors"].as_array().map(|a| a.is_empty()).unwrap_or(true), "{}: {}", src.display(), plan);
        let (code, out, err) = migrate(&d.0, &[]);
        assert_eq!(code, 0, "{}: {}{}", src.display(), out, err);
        let after = validate(&d.0);
        assert!(errors(&after).is_empty(), "{}: {:?}", src.display(), errors(&after));
        assert_eq!(count(&after, "W157"), 0, "{}", src.display());
        assert_eq!(count(&after, "W165"), 0, "{}", src.display());
        assert_eq!(count(&after, "W113"), count(&before, "W113"), "{}: grades that matched still match, and one that didn't still says W113", src.display());
        // the same comment lines, in the same order
        for (rel, text) in snapshot(&src).into_iter().filter(|(r, _)| r.ends_with(".yaml")) {
            let now = d.read(&rel);
            let comments = |t: &str| t.lines().filter(|l| l.trim_start().starts_with('#')).map(|l| l.trim().to_string()).collect::<Vec<_>>();
            assert_eq!(comments(&now), comments(&text), "{}/{}: comments kept", src.display(), rel);
        }
        let (_, again, _) = migrate(&d.0, &[]);
        assert!(again.contains("Already format 5"), "{}", again);
        std::mem::forget(d); // removed with `top`
    }
}

#[test]
fn a_dry_run_writes_nothing() {
    let d = Dir::new("dry");
    shop4(&d);
    let before = snapshot(&d.0);
    let (code, out, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 0);
    assert!(out.contains("format 4 -> 5  (dry run, nothing written)"), "{}", out);
    assert!(out.contains("Approvals") && out.contains("-> approvals:") && out.contains("W160"), "{}", out);
    assert!(out.contains("The result compiles: 0 errors"), "{}", out);
    assert!(out.contains("Lorefile 0.3.x will not read this space afterwards (E019)."), "{}", out);
    assert_eq!(snapshot(&d.0), before, "nothing written");
    let (_, all, _) = migrate(&d.0, &["--dry-run", "--all"]);
    assert!(!all.contains("use --all"), "--all lists every file");
    // and the move keeps every comment and blank line where it was
    let (code, _, _) = migrate(&d.0, &[]);
    assert_eq!(code, 0);
    assert_eq!(d.read("types/order.yaml"), "# One order.\nentity: Order\ndescription: One order.\narea: Orders\nproperties:\n  order_id: { type: string, key: true, description: The id. }   # never reused\n\n  total: { type: number, description: What it cost. }\nrelationships:\n  lines: { to: Line, cardinality: one-to-many, description: Its lines. }\n");
    assert_eq!(d.read("actions/refund.yaml"), "action: refund_order\ndescription: Give money back.\ninputs: { order: Order }\n# who says yes\napprovals:\n  - by: Nobody under $50; Store manager up to $500; Owner above\n");
}

/// 0.4.6 lane F: the built-in runs no git filter program, so a move that would commit a file
/// `.gitattributes` sends through one (git-crypt, Git LFS) stops before it writes anything, in
/// words that name the file and the filter. The git program (a build without `git-builtin`) runs
/// the filter, so there the move is committed as before.
#[cfg(feature = "git-builtin")]
#[test]
fn a_move_that_would_commit_a_filtered_file_writes_nothing() {
    if !has_git() {
        return;
    }
    let d = Dir::new("filtered");
    copy_dir(&root().join("tests/fixtures/format3"), &d.0);
    d.write(".gitattributes", "ontology.yaml filter=sealed\n");
    git(&d.0, &["init", "-q", "-b", "main"]);
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "add", "-A"]);
    // (and no upkeep of git's own in the background, whose lock file comes and goes)
    git(&d.0, &["-c", "maintenance.auto=false", "-c", "gc.auto=0", "-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "start"]);
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &[]);
    if cfg!(feature = "test-history") && std::env::var("LOREFILE_HISTORY").is_ok_and(|v| v.trim() == "shell") {
        assert_eq!((code, git(&d.0, &["rev-list", "--count", "HEAD"]).as_str()), (0, "2"), "the git program commits the move: {}{}", out, err);
        return;
    }
    assert_ne!(code, 0, "{}{}", out, err);
    let said = format!("{}{}", out, err);
    assert!(said.contains("ontology.yaml is set to go through a git filter (`filter=sealed` in .gitattributes), which Lorefile can't run, so it was not saved. Edit it outside Lorefile and commit it with git, or remove the filter for this file. Nothing was moved."), "{}", said);
    assert_eq!(snapshot(&d.0), before, "nothing written, inside .git or out");
    assert_eq!(git(&d.0, &["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn a_move_is_one_commit_and_undo_brings_format_4_back() {
    if !has_git() {
        return;
    }
    let d = Dir::new("commit");
    copy_dir(&root().join("tests/fixtures/format3"), &d.0);
    git(&d.0, &["init", "-q", "-b", "main"]);
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "add", "-A"]);
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "start"]);
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("Committed as"), "{}", out);
    assert_eq!(git(&d.0, &["log", "--format=%s", "-1"]), "Migrate to format 5");
    assert_eq!(git(&d.0, &["rev-list", "--count", "HEAD"]), "2", "one commit");
    assert!(git(&d.0, &["status", "--porcelain"]).is_empty(), "everything it wrote is in the commit");
    assert!(!d.0.join(".lorefile/migrate-backup").exists(), "a space with history needs no backup");
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "revert", "--no-edit", "HEAD"]);
    assert_eq!(snapshot(&d.0).into_iter().filter(|(r, _)| !r.starts_with(".git")).collect::<Vec<_>>(), before.into_iter().filter(|(r, _)| !r.starts_with(".git")).collect::<Vec<_>>(), "taking the commit back gives format 4's files");
}

#[test]
fn a_space_with_no_history_gets_a_backup() {
    let d = Dir::new("backup");
    copy_dir(&root().join("tests/fixtures/format2"), &d.0);
    let before = d.read("ontology.yaml");
    let (code, out, _) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}", out);
    assert!(out.contains(".lorefile/migrate-backup/format-2-"), "{}", out);
    let backups: Vec<PathBuf> = fs::read_dir(d.0.join(".lorefile/migrate-backup")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read_to_string(backups[0].join("ontology.yaml")).unwrap(), before);
}

#[test]
fn a_result_that_would_not_compile_is_refused_with_nothing_written() {
    // a format 4 base keeps a key its param doesn't read (W165); a format 5 space built on it
    // refuses it, and the move of the space alone can't take it out of the base
    let top = Dir::new("refuse");
    top.write("base/ontology.yaml", "name: base\nformat: 4\nparams:\n  region: { description: Which region., values: [eu, us], default: eu, unit: a code }\n");
    top.write("base/types/customer.yaml", "type: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true }\n");
    top.write("shop/ontology.yaml", "name: shop\nformat: 4\nuses:\n  - { space: base }\n");
    top.write("shop/types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n");
    let d = Dir(top.0.join("shop"));
    let before = snapshot(&d.0);
    let (code, out, _) = migrate(&d.0, &["--dry-run"]);
    assert_eq!(code, 1, "{}", out);
    assert!(out.contains("would not compile") && out.contains("unknown field `unit`"), "{}", out);
    assert!(!out.contains("Run without --dry-run"), "a move that would be refused is never offered: {}", out);
    let (code, _, err) = migrate(&d.0, &[]);
    assert_eq!(code, 1);
    assert!(err.contains("would not compile") && err.contains("unknown field `unit`"), "{}", err);
    assert_eq!(snapshot(&d.0), before, "nothing written");
    std::mem::forget(d); // removed with `top`
}

#[test]
fn waiting_proposals_stop_the_move_unless_left() {
    let d = Dir::new("waiting");
    copy_dir(&root().join("tests/fixtures/format2"), &d.0);
    d.write(".lorefile/proposals/p-1.json", r#"{"id":"p-1","file":"glossary.yaml","content":"terms: []\n","created_at":"2026-12-01T10:00:00Z","status":"pending","ok":true}"#);
    let before = snapshot(&d.0);
    let (code, _, err) = migrate(&d.0, &[]);
    assert_eq!(code, 1);
    assert!(err.contains("1 proposal waits") && err.contains("--leave-waiting"), "{}", err);
    assert_eq!(snapshot(&d.0), before);
    let (code, out, err) = migrate(&d.0, &["--leave-waiting"]);
    assert_eq!(code, 0, "{}{}", out, err);
    let p = d.read(".lorefile/proposals/p-1.json");
    assert!(p.contains("written for format 2; propose it again"), "{}", p);
}

#[test]
fn a_folder_moves_a_base_before_the_space_built_on_it() {
    let d = Dir::new("folder");
    // `zz-base` sorts after `aa-shop`, which uses it
    d.write("aa-shop/ontology.yaml", "name: aa-shop\nformat: 4\nuses:\n  - { space: zz-base }\n");
    d.write("aa-shop/types/order.yaml", "type: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  customer: { type: string }\n");
    d.write("zz-base/ontology.yaml", "name: zz-base\nformat: 4\n");
    d.write("zz-base/types/customer.yaml", "type: Customer\ndescription: Someone who buys.\nproperties:\n  customer_id: { type: string, key: true }\n");
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    let base = out.find("zz-base").unwrap_or(usize::MAX);
    let shop = out.find("aa-shop").unwrap_or(0);
    assert!(base < shop, "the base first: {}", out);
    assert!(d.read("zz-base/types/customer.yaml").starts_with("entity: Customer"));
    assert!(d.read("aa-shop/types/order.yaml").starts_with("entity: Order"));
}

#[test]
fn going_down_is_a_report_only() {
    let d = Dir::new("down");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    d.write("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  amount: { type: number }\n");
    d.write("actions/refund.yaml", "action: refund_order\ndescription: Money back.\ninputs: { order: Order, amount: number }\nmay_be_called_by: [support-agent]\napprovals:\n  - { when: amount < 50, by: nobody }\n  - { when: amount <= 500, by: Store manager }\n  - by: Owner\n");
    let before = snapshot(&d.0);
    let (code, out, _) = migrate(&d.0, &["--to", "4", "--dry-run"]);
    assert_eq!(code, 0, "{}", out);
    assert!(out.contains("Format 4 can't hold what this space uses:") && out.contains("approvals with `when`") && out.contains("actions/refund.yaml"), "{}", out);
    assert!(out.contains("Lorefile never writes an older format."), "{}", out);
    let (code, _, err) = migrate(&d.0, &["--to", "4"]);
    assert_ne!(code, 0);
    assert!(err.contains("never writes an older format"), "{}", err);
    assert_eq!(snapshot(&d.0), before, "nothing written either way");
}

// ---------------- --nobody-words (#35) ----------------

/// Mira's format 4 shop: ten actions on an invoice; seven say a word for no one, one `Nobody`, one
/// a name and one a sentence.
const SAID: [&str; 10] = ["none", "None", "N/A", "n/a", "no one", "No-One", "noone", "Nobody", "Store manager", "Owner above $500; Clerk otherwise"];

fn shop10(d: &Dir) {
    d.write("ontology.yaml", "name: shop\nformat: 4\n");
    d.write("types/invoice.yaml", "type: Invoice\ndescription: One invoice.\nproperties:\n  invoice_id: { type: string, key: true, description: The id. }\ninstances:\n  - { invoice_id: I-1 }\n");
    for (i, w) in SAID.iter().enumerate() {
        d.write(&format!("actions/act_{}.yaml", i + 1), &format!("action: act_{}\ndescription: Look at an invoice.\ninputs: {{ invoice: Invoice }}\nrequires_approval_from: {}\n", i + 1, w));
    }
}

/// `lorefile check <action> invoice=I-1 --json`.
fn check(dir: &Path, action: &str) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["check", action, "invoice=I-1", "--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// The W160 lines `validate` gives about a word for no one.
fn no_one_w160(dir: &Path) -> usize {
    validate(dir).iter().filter(|d| d["code"] == "W160" && d["message"].as_str().is_some_and(|m| m.contains("which reads as someone's name"))).count()
}

#[test]
fn migrate_nobody_words_moves_and_the_checks_name_no_approver() {
    let d = Dir::new("nobody-words");
    shop10(&d);
    let (code, out, err) = migrate(&d.0, &["--nobody-words"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains(&format!("{:<64}7 approvers\n", "Approvers written as nobody")) && out.contains("  act_1: by: none -> by: nobody\n") && out.contains("  act_7: by: noone -> by: nobody\n"), "{}", out);
    for i in 1..=7 {
        assert!(d.read(&format!("actions/act_{}.yaml", i)).ends_with("approvals:\n  - by: nobody\n"), "{}", d.read(&format!("actions/act_{}.yaml", i)));
    }
    assert!(d.read("actions/act_9.yaml").ends_with("approvals:\n  - by: Store manager\n"));
    assert_eq!(no_one_w160(&d.0), 0);
    assert_eq!(validate(&d.0).iter().filter(|x| x["code"] == "W160" && x["message"].as_str().is_some_and(|m| m.contains("reads as a sentence"))).count(), 1, "the sentence still warns");
    let c = check(&d.0, "act_1");
    assert_eq!(c["requires_approval_from"], "", "{}", c);
    assert_eq!(c["approval"]["by"], serde_json::json!([]), "{}", c);
    let c = check(&d.0, "act_9");
    assert_eq!(c["requires_approval_from"], "Store manager", "{}", c);
    assert_eq!(c["approval"]["by"], serde_json::json!(["Store manager"]), "{}", c);
}

#[test]
fn migrate_without_the_flag_is_as_before() {
    let d = Dir::new("no-flag");
    shop10(&d);
    let (code, out, err) = migrate(&d.0, &[]);
    assert_eq!(code, 0, "{}{}", out, err);
    for (i, w) in SAID.iter().take(7).enumerate() {
        assert!(d.read(&format!("actions/act_{}.yaml", i + 1)).ends_with(&format!("approvals:\n  - by: {}\n", w)), "{}", d.read(&format!("actions/act_{}.yaml", i + 1)));
    }
    assert!(out.contains("  (lorefile migrate --nobody-words would have written these as nobody. Now, change each by hand.)"), "{}", out);
    assert_eq!(no_one_w160(&d.0), 7);
    let c = check(&d.0, "act_1");
    assert_eq!(c["requires_approval_from"], "none", "{}", c);
}

#[test]
fn a_format_4_space_still_names_none_before_the_move() {
    let d = Dir::new("rule-8");
    shop10(&d);
    let c = check(&d.0, "act_1");
    assert_eq!(c["requires_approval_from"], "none", "{}", c);
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &["--nobody-words", "--dry-run"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.contains("Approvers written as none, n/a or no one, now written as nobody"), "{}", out);
    assert_eq!(snapshot(&d.0), before, "a dry run writes nothing");
    let (_, out, _) = migrate(&d.0, &["--dry-run"]);
    assert!(out.contains("Run with --nobody-words to write each as `by: nobody`"), "{}", out);
}

#[test]
fn migrate_json_lists_the_no_one_words() {
    let d = Dir::new("json");
    shop10(&d);
    for asked in [false, true] {
        let args: Vec<&str> = if asked { vec!["--dry-run", "--nobody-words"] } else { vec!["--dry-run"] };
        let j = migrate_json(&d.0, &args);
        assert_eq!(j["nobody_words"]["asked"], asked, "{}", j);
        let list = j["nobody_words"]["approvers"].as_array().unwrap();
        assert_eq!(list.len(), 7, "{}", j);
        assert_eq!(list[0]["action"], "act_1");
        assert_eq!(list[0]["file"], "actions/act_1.yaml");
        assert_eq!(list[0]["from"], "none");
        assert_eq!(list[0]["written"], if asked { "nobody" } else { "none" });
    }
}

#[test]
fn nobody_words_on_a_format_5_space_writes_nothing() {
    let d = Dir::new("five");
    d.write("ontology.yaml", "name: shop\nformat: 5\n");
    d.write("types/invoice.yaml", "entity: Invoice\ndescription: One invoice.\nproperties:\n  invoice_id: { type: string, key: true, description: The id. }\n");
    d.write("actions/act_1.yaml", "action: act_1\ndescription: Look at an invoice.\ninputs: { invoice: Invoice }\napprovals:\n  - by: none\n");
    let before = snapshot(&d.0);
    let (code, out, err) = migrate(&d.0, &["--nobody-words"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert!(out.to_lowercase().contains("already format 5") && out.contains("--nobody-words only applies during the move: change `by:` to `nobody` in the file."), "{}", out);
    assert_eq!(snapshot(&d.0), before);
    assert_eq!(no_one_w160(&d.0), 1);
}

#[test]
fn the_move_with_the_flag_is_one_commit() {
    if !has_git() {
        return;
    }
    let d = Dir::new("flag-commit");
    shop10(&d);
    git(&d.0, &["init", "-q", "-b", "main"]);
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "add", "-A"]);
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "start"]);
    let (code, out, err) = migrate(&d.0, &["--nobody-words"]);
    assert_eq!(code, 0, "{}{}", out, err);
    assert_eq!(git(&d.0, &["log", "--format=%s", "-1"]), "Migrate to format 5");
    assert_eq!(git(&d.0, &["rev-list", "--count", "HEAD"]), "2", "one commit");
    assert!(git(&d.0, &["status", "--porcelain"]).is_empty());
    git(&d.0, &["-c", "user.name=t", "-c", "user.email=t@localhost", "revert", "--no-edit", "HEAD"]);
    assert!(d.read("actions/act_1.yaml").ends_with("requires_approval_from: none\n"), "{}", d.read("actions/act_1.yaml"));
}
