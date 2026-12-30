//! Promote (#75): one definition of a space, or one decided fact of it, moved up into a space it
//! builds on, as a proposal that waits in that space's inbox for a person there. With the real
//! binary for the command line and MCP, and the library to accept it. Every name here is made up: a
//! sales team's space and Sam's own space built on it.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use lorefile::{Decider, Space as Lib};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A folder of spaces, made for one test and removed after it.
struct Folder(PathBuf);
impl Folder {
    fn new(tag: &str, files: &[(&str, &str)]) -> Folder {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-promote-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Folder(dir)
    }
    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SALES: &str = "name: acme-sales\nversion: 0.1.0\nformat: 5\nareas:\n  - name: Sales\n    description: Leads and deals.\n    entities: [Lead]\n    reviewer: Sales lead\n";
const LEAD: &str = "entity: Lead\ndescription: Someone sales spoke to.\narea: Sales\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n  score: { type: number, description: How likely they buy. }\n";
const SALES_WORDS: &str = "terms:\n  - term: qualified lead\n    means: Lead\n    description: A lead someone replied to.\n  - term: deal\n    means: Lead\n    description: A lead with a price.\n";
const SAM: &str = "name: sam\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: acme-sales }\n";
const SAM_WORDS: &str = "terms:\n  - term: qualified lead\n    means: Lead\n    description: A lead with a score of 60 or more who answered a call.\n    decided:\n      - { id: d1, by: Sam, at: 2026-12-01, statement: Score 60 or more and a call answered. }\n";

fn team() -> Folder {
    Folder::new("team", &[("acme-sales/ontology.yaml", SALES), ("acme-sales/types/lead.yaml", LEAD), ("acme-sales/glossary.yaml", SALES_WORDS), ("sam/ontology.yaml", SAM), ("sam/glossary.yaml", SAM_WORDS)])
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn run(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// Every diagnostic `validate` gives, as "CODE message".
fn diags(dir: &Path) -> Vec<String> {
    let out = bin().args(["--json", "validate", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    let j: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    j["diagnostics"].as_array().cloned().unwrap_or_default().iter().map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

/// The proposals waiting in a space's inbox, as their files hold them.
fn inbox(dir: &Path) -> Vec<Json> {
    let d = dir.join(".lorefile/proposals");
    let mut out: Vec<Json> = fs::read_dir(&d).map(|r| r.filter_map(|e| e.ok()).filter_map(|e| fs::read_to_string(e.path()).ok()).filter_map(|t| serde_json::from_str(&t).ok()).collect()).unwrap_or_default();
    out.sort_by_key(|p: &Json| p["id"].as_str().unwrap_or("").to_string());
    out
}

#[test]
fn a_word_promoted_from_sams_space_waits_in_the_team_space_for_its_reviewer() {
    let f = team();
    let (sam, sales) = (f.at("sam"), f.at("acme-sales"));
    // before: Sam's copy overrides the team's word
    assert!(diags(&sam).iter().any(|d| d.starts_with("W147 word qualified lead=Lead overrides the one from space acme-sales")), "{:?}", diags(&sam));
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales", "--by", "Sam", "--reason", "The team's meaning is too loose"]);
    assert!(ok, "{}", said);
    assert!(said.starts_with("Queued in acme-sales as p-") && said.contains("(promote from sam): it waits there for a person; suggested reviewer: Sales lead."), "{}", said);
    // nothing was written in either space
    assert_eq!(f.read("acme-sales/glossary.yaml"), SALES_WORDS);
    assert_eq!(f.read("sam/glossary.yaml"), SAM_WORDS);
    assert!(inbox(&sam).is_empty(), "nothing in Sam's own inbox");
    // the proposal, in the team space's inbox: kind, card words, the full text with its decided fact
    let ps = inbox(&sales);
    assert_eq!(ps.len(), 1, "{:?}", ps);
    let p = &ps[0];
    assert_eq!(p["kind"], "promote", "{}", p);
    assert_eq!(p["status"], "pending");
    assert_eq!(p["via"], "Sam via CLI");
    assert_eq!(p["reason"], "The team's meaning is too loose");
    assert_eq!(p["promote"]["space"], "sam", "{}", p);
    assert_eq!(p["promote"]["suggested_reviewers"], json!(["Sales lead"]), "{}", p);
    let summary = p["summary"].as_str().unwrap();
    assert!(summary.starts_with("promote from sam: the word \"qualified lead\", in place of acme-sales's own") && summary.ends_with("(suggested reviewer: Sales lead)"), "{}", summary);
    assert_eq!(p["file"], "glossary.yaml", "{}", p);
    let content = p["content"].as_str().unwrap();
    assert!(content.contains("score of 60 or more") && content.contains("id: d1") && content.contains("term: deal"), "{}", content);

    // a person in the team space accepts it
    let lib = Lib::load(&sales).unwrap();
    let waiting = lib.proposals().unwrap();
    assert_eq!(waiting.len(), 1);
    // the review the person there reads says it is a promote, from where, by whom and for whom
    let d = &waiting[0].detail;
    assert_eq!(d["headline"].as_str().unwrap_or(""), "Promote from sam: the word \"qualified lead\", in place of acme-sales's own (suggested reviewer: Sales lead)", "{}", d);
    assert_eq!(d["context"]["how"], "promoted from the space sam by Sam", "{}", d);
    assert_eq!(d["context"]["promote"]["suggested_reviewers"], json!(["Sales lead"]), "{}", d);
    // the person's own words are said as theirs, and the decided fact that comes with the word is in the changes
    assert_eq!(d["context"]["agent"], "Sam", "{}", d);
    assert!(d.to_string().contains("d1, by Sam on 2026-12-01: Score 60 or more and a call answered."), "{}", d);
    let accepted = lib.accept(&waiting[0], &Decider::person("Priya")).unwrap();
    assert_eq!(accepted.by, "Priya via library");
    assert_eq!(accepted.summary, "Accepted: Sam's promote from sam: qualified lead", "{:?}", accepted);
    assert!(f.read("acme-sales/glossary.yaml").contains("score of 60 or more"));
    // Sam's copy is now the same as the team's: W168 says to remove it, and no W147
    let ds = diags(&sam);
    assert!(ds.iter().any(|d| d.starts_with("W168 word qualified lead is the same as space acme-sales's; remove this copy")), "{:?}", ds);
    assert!(!ds.iter().any(|d| d.starts_with("W147")), "{:?}", ds);
    // promoting it again: the base already says it
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(!ok && said.contains("acme-sales already says the word \"qualified lead\" word for word, so there is nothing to promote"), "{}", said);
}

/// The 0.4.4 review, notes: the same promote twice is one card.
#[test]
fn the_same_promote_twice_is_one_card() {
    let f = team();
    let (ok, said) = run(&f.at("sam"), &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    let (ok, said) = run(&f.at("sam"), &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(!ok && said.contains("the same promote already waits in acme-sales as p-"), "{}", said);
    assert_eq!(inbox(&f.at("acme-sales")).len(), 1);
}

#[test]
fn one_decided_fact_is_promoted_as_one_decision_on_the_teams_word() {
    let f = team();
    let (ok, said) = run(&f.at("sam"), &["propose", "promote", "--term", "qualified lead", "--decision", "d1", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    let ps = inbox(&f.at("acme-sales"));
    assert_eq!(ps.len(), 1);
    let content = ps[0]["content"].as_str().unwrap();
    // the team's own description stays; the fact is recorded on its word
    assert!(content.contains("A lead someone replied to.") && content.contains("id: d1") && !content.contains("score of 60 or more who answered"), "{}", content);
    assert!(ps[0]["summary"].as_str().unwrap().starts_with("promote from sam: the decided fact d1 of the word \"qualified lead\""), "{}", ps[0]);
    let (ok, said) = run(&f.at("sam"), &["propose", "promote", "--term", "qualified lead", "--decision", "d9", "--to", "acme-sales"]);
    assert!(!ok && said.contains("has no decided fact with id `d9`") && said.contains("(nothing was queued)"), "{}", said);
}

#[test]
fn a_new_entity_is_promoted_into_a_file_of_its_own() {
    let f = team();
    fs::create_dir_all(f.at("sam/types")).unwrap();
    fs::write(f.at("sam/types/call.yaml"), "entity: Call\ndescription: One phone call with a lead.\narea: Sales\nproperties:\n  call_id: { type: string, key: true, description: The id. }\n").unwrap();
    let (ok, said) = run(&f.at("sam"), &["--json", "propose", "promote", "--entity", "Call", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    let j: Json = serde_json::from_str(&said).unwrap();
    assert_eq!(j["kind"], "promote");
    assert_eq!(j["suggested_reviewers"], json!(["Sales lead"]));
    let ps = inbox(&f.at("acme-sales"));
    assert_eq!(ps[0]["file"], "types/call.yaml", "{}", ps[0]);
    assert!(ps[0]["content"].as_str().unwrap().contains("entity: Call"));
}

/// Fresh look at 0.4.38: a customer's rows went up into the base every customer's space builds on, and neither the answer
/// nor the card said so.
#[test]
fn a_promote_says_which_rows_go_with_it_and_who_reads_them() {
    let f = team();
    fs::create_dir_all(f.at("sam/types")).unwrap();
    fs::write(f.at("sam/types/call.yaml"), "entity: Call\ndescription: One phone call with a lead.\nproperties:\n  call_id: { type: string, key: true, description: The id. }\ninstances:\n  - { call_id: k-1 }\n  - { call_id: k-2 }\n").unwrap();
    let (ok, said) = run(&f.at("sam"), &["--json", "propose", "promote", "--entity", "Call", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    let j: Json = serde_json::from_str(&said).unwrap();
    assert!(j["words"].as_str().unwrap().ends_with("Everybody who reads acme-sales, or a space built on it, reads those rows there."), "{}", j);
    let card = inbox(&f.at("acme-sales"))[0]["summary"].as_str().unwrap().to_string();
    assert!(card.starts_with("promote from sam: the entity Call and its 2 rows ("), "{}", card);
}

#[test]
fn what_promote_refuses() {
    let f = team();
    let sam = f.at("sam");
    // a private word, without --include-private
    fs::write(f.at("sam/glossary.yaml"), SAM_WORDS.replace("    means: Lead\n    description: A lead with", "    means: Lead\n    private: true\n    description: A lead with")).unwrap();
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(!ok && said.contains("the word qualified lead is private in sam: promote it with `include_private`"), "{}", said);
    assert!(inbox(&f.at("acme-sales")).is_empty());
    // with it, it lands private
    let (ok, said) = run(&sam, &["--include-private", "propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    assert!(inbox(&f.at("acme-sales"))[0]["content"].as_str().unwrap().contains("private: true"));
    // into a pack: a pack's definitions are the release's
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "pack:personal"]);
    assert!(!ok && said.contains("ships with Lorefile: a pack's definitions are the release's (rule 9)"), "{}", said);
    // into a space it doesn't build on
    fs::create_dir_all(f.at("other")).unwrap();
    fs::write(f.at("other/ontology.yaml"), "name: other\nformat: 5\n").unwrap();
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "other"]);
    assert!(!ok && said.contains("other is not a space sam builds on"), "{}", said);
    // a definition that comes from the base itself
    let (ok, said) = run(&sam, &["propose", "promote", "--entity", "Lead", "--to", "acme-sales"]);
    assert!(!ok && said.contains("the entity Lead comes from space acme-sales, not from sam"), "{}", said);
    // a folder that isn't there, or a path
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "deal", "--to", "../x"]);
    assert!(!ok && said.contains("--to names a space beside this one"), "{}", said);
}

#[test]
fn an_agents_promote_over_mcp_waits_in_the_team_space() {
    let f = team();
    let mut child = bin().args(["mcp", "--dir"]).arg(&f.0).args(["--no-examples", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"space":"sam","op":"promote","kind":"term","name":"qualified lead","to":"acme-sales","reason":"the agent heard Sam say it"}}});
        writeln!(stdin, "{}", call).unwrap();
        // the op is refused inside a batch, where it can't be queued in another space
        let batch = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"propose_patch","arguments":{"space":"sam","ops":[{"op":"promote","kind":"term","name":"deal","to":"acme-sales"}]}}});
        writeln!(stdin, "{}", batch).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let replies: Vec<Json> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let text = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert_ne!(replies[0]["result"]["isError"], true, "{}", text);
    let j: Json = serde_json::from_str(text).unwrap_or_else(|_| panic!("{}", text));
    assert_eq!(j["queued"], true);
    assert_eq!(j["space"], "acme-sales");
    assert!(j["words"].as_str().unwrap().contains("suggested reviewer: Sales lead"), "{}", j);
    let ps = inbox(&f.at("acme-sales"));
    assert_eq!(ps.len(), 1);
    assert!(ps[0]["via"].as_str().unwrap().starts_with("agent via MCP"), "{}", ps[0]);
    assert_eq!(replies[1]["result"]["isError"], true, "{}", replies[1]);
    assert!(replies[1]["result"]["content"][0]["text"].as_str().unwrap().contains("promote is queued in the space it goes up into"), "{}", replies[1]);
}

/// The 0.4.4 review, security 2 and 3: a private part of a shown definition (a decided fact, a field)
/// moves only with include_private, and a definition kept in `private/` goes into the base's
/// `private/` folder, never into a file the base shares.
#[test]
fn private_parts_and_private_folders_stay_private() {
    let f = team();
    let sam = f.at("sam");
    // a private decided fact on a shown word: neither the word nor the fact goes without private
    fs::write(f.at("sam/glossary.yaml"), "terms:\n  - term: qualified lead\n    means: Lead\n    description: A lead with a score of 60 or more who answered a call.\n    decided:\n      - { id: d1, by: Sam, at: 2026-12-01, statement: Score 60 or more. }\n      - { id: d2, by: Sam, at: 2026-12-02, statement: SECRETFACT the board asked for it., private: true }\n").unwrap();
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--to", "acme-sales"]);
    assert!(!ok && said.contains("holds 1 private part (a field, a link or a decided fact kept private)") && !said.contains("SECRETFACT"), "{}", said);
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--decision", "d2", "--to", "acme-sales"]);
    assert!(!ok && said.contains("the decided fact d2 of the word qualified lead is private in sam"), "{}", said);
    // the shown fact alone may go
    let (ok, said) = run(&sam, &["propose", "promote", "--term", "qualified lead", "--decision", "d1", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    // a private field on a shown entity
    fs::create_dir_all(f.at("sam/types")).unwrap();
    fs::write(f.at("sam/types/deal.yaml"), "entity: Deal\ndescription: A priced lead.\narea: Sales\nproperties:\n  deal_id: { type: string, key: true, description: The id. }\n  kickback: { type: number, private: true, description: SECRETFIELD what we pay the broker. }\n").unwrap();
    let (ok, said) = run(&sam, &["propose", "promote", "--entity", "Deal", "--to", "acme-sales"]);
    assert!(!ok && said.contains("holds 1 private part") && !said.contains("SECRETFIELD") && !said.contains("kickback"), "{}", said);
    let (ok, said) = run(&sam, &["--include-private", "propose", "promote", "--entity", "Deal", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    // a word kept in sam's private/ folder goes into acme-sales's private/ folder
    fs::create_dir_all(f.at("sam/private")).unwrap();
    fs::write(f.at("sam/private/glossary.yaml"), "terms:\n  - { term: golden goose, means: Lead, description: SECRETSAM the client we never name. }\n").unwrap();
    let (ok, said) = run(&sam, &["--include-private", "propose", "promote", "--term", "golden goose", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    assert!(said.contains("It goes into acme-sales's private/ folder (private/glossary.yaml), which never leaves that computer"), "{}", said);
    let ps = inbox(&f.at("acme-sales"));
    let p = ps.iter().find(|p| p["name"] == "golden goose").unwrap_or_else(|| panic!("{:?}", ps));
    assert_eq!(p["file"], "private/glossary.yaml", "{}", p);
    assert!(p.get("branch").map(|b| b.is_null()).unwrap_or(true), "no branch for a private file: {}", p);
    // a private-folder word over the base's own word in a shared file: refused
    fs::write(f.at("sam/private/glossary.yaml"), "terms:\n  - { term: deal, means: Lead, description: SECRETSAM a priced lead. }\n").unwrap();
    let (ok, said) = run(&sam, &["--include-private", "propose", "promote", "--term", "deal", "--to", "acme-sales"]);
    assert!(!ok && said.contains("is kept in sam's private/ folder, and acme-sales's own deal is in a file it shares (glossary.yaml)"), "{}", said);
}

/// The 0.4.4 review, security 4: who a promote is suggested to is read from the base before the
/// change too, so a copy that drops its `area:` still names the area's reviewer.
#[test]
fn a_copy_without_its_area_still_names_the_reviewer_it_replaces() {
    let f = team();
    fs::create_dir_all(f.at("sam/types")).unwrap();
    fs::write(f.at("sam/types/lead.yaml"), "entity: Lead\ndescription: Someone who answered a call.\nproperties:\n  lead_id: { type: string, key: true, description: The id. }\n  score: { type: number, description: How likely they buy. }\n").unwrap();
    let (ok, said) = run(&f.at("sam"), &["--json", "propose", "promote", "--entity", "Lead", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    let j: Json = serde_json::from_str(&said).unwrap();
    assert_eq!(j["suggested_reviewers"], json!(["Sales lead"]), "{}", j);
}

/// The 0.4.4 re-check, 1: a private link written inside a shown entity moves only with
/// include_private, on the command line, over stdio MCP and over HTTP `/mcp` with a named token
/// made without `--private`.
#[test]
fn a_private_link_moves_only_with_include_private_on_every_route() {
    use std::io::Read;
    use std::net::TcpStream;
    use std::time::{Duration, Instant};
    let f = team();
    fs::create_dir_all(f.at("sam/types")).unwrap();
    fs::write(f.at("sam/types/contract.yaml"), "entity: Contract\ndescription: A signed deal.\narea: Sales\nproperties:\n  contract_id: { type: string, key: true, description: The id. }\n  lead_id: { type: string, description: The lead it came from. }\nrelationships:\n  with_lead: { to: Lead, cardinality: many-to-one, via: lead_id, private: true, description: SECRETLINK the lead we never name. }\n").unwrap();
    let refused = |text: &str| text.contains("holds 1 private part") && !text.contains("SECRETLINK") && !text.contains("with_lead");
    // the command line
    let (ok, said) = run(&f.at("sam"), &["propose", "promote", "--entity", "Contract", "--to", "acme-sales"]);
    assert!(!ok && refused(&said), "{}", said);
    // stdio MCP, which may ask for private, but didn't
    let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"propose_patch","arguments":{"space":"sam","op":"promote","kind":"entity","name":"Contract","to":"acme-sales"}}});
    let mut child = bin().args(["mcp", "--dir"]).arg(&f.0).args(["--no-examples", "--no-history"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    writeln!(child.stdin.take().unwrap(), "{}", call).unwrap();
    let out = child.wait_with_output().unwrap();
    let reply: Json = serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    assert!(reply["result"]["isError"] == true && refused(&text), "{}", text);
    // HTTP /mcp with a named token made without --private
    let made = bin().args(["--json", "token", "add", "nightly", "--level", "propose", "--dir"]).arg(&f.0).output().unwrap();
    let token = serde_json::from_slice::<Json>(&made.stdout).unwrap()["token"].as_str().unwrap().to_string();
    let port = 7987u16;
    let mut srv = bin().args(["serve", "--no-examples", "--no-history", "--port", &port.to_string(), "--token", "promote-test-login-0123456789abcdef", "--agent-token", "promote-test-agent-0123456789abcdef", "--dir"]).arg(&f.0).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    let body = call.to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(s, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", port, token, body.len(), body).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let _ = srv.kill();
    let _ = srv.wait();
    let raw = String::from_utf8_lossy(&raw).to_string();
    assert!(raw.contains("holds 1 private part") && !raw.contains("SECRETLINK"), "{}", raw);
    assert!(inbox(&f.at("acme-sales")).is_empty(), "nothing was queued");
    // with private, it goes, and the link lands private
    let (ok, said) = run(&f.at("sam"), &["--include-private", "propose", "promote", "--entity", "Contract", "--to", "acme-sales"]);
    assert!(ok, "{}", said);
    assert!(inbox(&f.at("acme-sales"))[0]["content"].as_str().unwrap().contains("private: true"));
}
