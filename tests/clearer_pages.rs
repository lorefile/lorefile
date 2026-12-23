//! 0.4.19, end to end with the real program, every name made up (Harbor & Pine, Fennel Outdoor, Priya Shah,
//! Sam Lee). A chat agent fixed a space's two warnings by itself and its review said "The space has 2 other
//! warnings this proposal did not cause"; a row's "Open. Meta is a candidate…" was never flagged; Needs you
//! said "Nothing waits for you" beside 15 open questions; the Picture's cards said "~ changed" and nothing of
//! what; and People listed an archive, a form and a partner company as people, and one person twice.
#![cfg(unix)]
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../src/ui/index.html");

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

const CLIENT: &str = "entity: Client
area: Client Onboarding
description: A company being onboarded.
properties:
  client_id: { type: string, key: true }
  name: string
  budget_note: string
  pilot_note: string
instances:
  - client_id: harbor-pine
    name: Harbor & Pine
    budget_note: \"Open: who approves the first pilot budget.\"
    pilot_note: \"Open. Meta is a candidate, not a selection.\"
    status_note: \"Open.\"
    decided:
      - { by: Priya Shah, at: 2026-12-12, statement: Who owns Harbor & Pine's data access?, status: open }
      - { by: Fennel public ad archive, at: 2026-12-14, source: { kind: url, ref: ads.example.com listing }, statement: Fennel Outdoor runs paid social ads., status: decided }
      - { by: Harbor intake form, at: 2026-12-14, source: { kind: document, ref: intake answers of 14 Dec }, statement: Which markets does the pilot cover?, status: open }
";

const CONTRACT: &str = "entity: MarketingDataContract
area: Marketing Data Contracts
description: A versioned data contract that can be reused across clients.
properties:
  contract_id: { type: string, key: true }
  requirements: string
instances:
  - contract_id: marketing-data-v1
    requirements: \"Optional delivery columns: impressions as INT64, reach as INT64, frequency as FLOAT64.\"
";

/// The agency-handoff space (tests/fixtures/agency-handoff), with a client row keeping two notes as text, one
/// with a full stop, and a contract listing typed columns.
fn space(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("lorefile-clearer-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&d);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agency-handoff/before"), &d);
    // a bare status word on its own field: never an open question
    fs::write(d.join("types/client.yaml"), CLIENT.replace("  pilot_note: string\n", "  pilot_note: string\n  status_note: string\n")).unwrap();
    fs::write(d.join("types/marketing_data_contract.yaml"), CONTRACT).unwrap();
    d
}

fn diags(dir: &Path) -> Vec<Json> {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--json", "validate", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    serde_json::from_slice::<Json>(&out.stdout).unwrap()["diagnostics"].as_array().cloned().unwrap_or_default()
}

/// One MCP session: `initialize`, then each request; the replies after the first.
fn talk(dir: &Path, requests: &[Json]) -> Vec<Json> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["mcp", "--dir", dir.to_str().unwrap(), "--no-examples"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"chat"}}})).unwrap();
        for r in requests {
            writeln!(stdin, "{}", r).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn answer(reply: &Json) -> Json {
    let text = reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {}", reply))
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

/// The program, serving `root` on a free port. A port picked here is free only for a moment: another test of this file
/// can take it before the program does (0.4.29's CI run: "Connection refused" three seconds in). So the program counts
/// as up only once it answers HTTP itself, and one that stops (its port was taken) starts again on another.
fn serve(root: &Path) -> Server {
    for _ in 0..5 {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .args(["serve", "--dir", root.to_str().unwrap(), "--host", "127.0.0.1", "--port", &port.to_string(), "--no-examples", "--allow-edit", "--no-auth"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if answers(port) {
                return Server { child, port };
            }
            assert!(Instant::now() < deadline, "the server never answered on port {}", port);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    panic!("the server stopped five times: no free port");
}

/// Whether the program answers on `port`: an HTTP status line, not only a connection another test's listener took.
fn answers(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let asked = format!("GET /api/auth HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", port);
    if s.write_all(asked.as_bytes()).is_err() {
        return false;
    }
    let mut first = [0u8; 12];
    s.read_exact(&mut first).is_ok() && first.starts_with(b"HTTP/1.1 ")
}

fn http(port: u16, method: &str, path: &str, body: Option<&Json>) -> Json {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nX-Lorefile: page\r\nX-Lorefile-Me: Sam Lee\r\n", method, path, port, text.len());
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&text);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let rest = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&bytes) } else { rest.to_string() };
    serde_json::from_str(&rest).unwrap_or(Json::String(rest))
}

/// The body of a chunked reply, put back together from the reply's raw bytes. The chunks are joined as
/// bytes before they are read as text, so a chunk that ends inside a character (a long answer with "…"
/// or "·" in it) never breaks the text.
fn dechunk(reply: &[u8]) -> String {
    let start = reply.windows(4).position(|w| w == b"\r\n\r\n").map_or(reply.len(), |i| i + 4);
    let (mut out, mut rest) = (Vec::new(), &reply[start..]);
    while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
        let after = &rest[i + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn q(statement: &str) -> Json {
    json!({ "by": "Priya Shah", "at": "2026-12-15", "source": { "kind": "call", "ref": "Kick-off call" }, "statement": statement, "status": "open" })
}

/// The suggestion a chat agent sends to fix the two warnings: the notes become questions, the typed columns
/// become fields of the daily spend entity.
fn fix_ops() -> Json {
    json!([
        { "op": "set_row", "type": "Client", "key": "harbor-pine", "set": { "budget_note": null, "pilot_note": null },
          "decided": [q("Who approves the first pilot budget?"), q("Which channel goes first?"), q("Which market does the pilot start in?")] },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "impressions", "datatype": "integer", "description": "Times an ad was shown that day. Empty when not reported." },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "reach", "datatype": "integer", "description": "People who saw an ad that day." },
        { "op": "add_property", "type": "MediaSpendDaily", "property": "frequency", "datatype": "number", "description": "Impressions per person reached." },
        { "op": "set_row", "type": "MarketingDataContract", "key": "marketing-data-v1", "set": { "requirements": "Marketing Data v1 defines MediaSpendDaily, with its optional delivery fields." } }
    ])
}

#[test]
fn a_suggestion_that_fixes_the_spaces_warnings_says_so_to_the_agent_and_on_its_review() {
    let dir = space("fixes");
    // "Open. …" with a full stop is an open question kept as text; a bare "Open." is a status word
    let w175: Vec<String> = diags(&dir).iter().filter(|d| d["code"] == "W175").map(|d| d["message"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(w175.len(), 1, "{:?}", w175);
    assert!(w175[0].contains("`budget_note`") && w175[0].contains("`pilot_note`") && !w175[0].contains("status_note"), "{}", w175[0]);
    assert!(diags(&dir).iter().any(|d| d["code"] == "W176"));

    // the agent hears what its change fixes
    let r = talk(&dir, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "ops": fix_ops(), "reason": "Turn the notes into questions." } } })]);
    let a = answer(&r[0]);
    assert_eq!(a["fixes"], "Fixes 2 warnings the space had (W175, W176).", "{}", a);
    let id = a["queued"].as_str().expect("queued").to_string();

    // the review says it fixes them and what is left after it, never "2 other warnings this did not cause"
    let srv = serve(&dir);
    let rv = http(srv.port, "GET", &format!("/api/proposals/{}/review", id), None);
    assert_eq!((rv["fixes_warnings"].as_u64(), rv["other_warnings"].as_u64()), (Some(2), Some(0)), "{}", rv);
    assert_eq!(rv["warnings_line"], "Fixes your 2 warnings. After this: 0 warnings.");
    // each card on the Picture says what changes on it, in words
    let card = |name: &str| rv["picture"]["cards"].as_array().unwrap().iter().find(|c| c["name"] == name).cloned().unwrap_or(Json::Null);
    assert_eq!(card("Client")["what"], json!(["2 notes became 3 questions"]), "{}", rv["picture"]);
    assert_eq!(card("MediaSpendDaily")["what"], json!(["+ 3 fields: impressions, reach, frequency"]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn needs_you_lists_the_open_questions_and_counts_them() {
    let dir = space("settle");
    let srv = serve(&dir);
    let all = http(srv.port, "GET", "/api/settle?limit=500", None);
    let board = http(srv.port, "GET", "/api/areas", None);
    assert_eq!(all["total"].as_u64(), Some(board["to_settle"].as_array().unwrap().len() as u64), "the board's To settle, the same list: {} / {}", all, board["to_settle"]);
    assert_eq!(all["total"].as_u64(), Some(2), "{}", all);
    let first = http(srv.port, "GET", "/api/settle?limit=2", None);
    assert_eq!((first["total"].as_u64(), first["rows"].as_array().unwrap().len()), (all["total"].as_u64(), 2));
    // each says what is asked, and whose row it is on
    let row = all["rows"].as_array().unwrap().iter().find(|r| r["statement"] == "Which markets does the pilot cover?").cloned().unwrap();
    assert_eq!((row["on"].as_str(), row["name"].as_str(), row["open"].as_str()), (Some("row"), Some("Client:harbor-pine"), Some("Client")));
    // the page: the first few, "Show all N", and the badge counts them
    assert!(PAGE.contains("api(B + '/api/settle?part=questions&limit=' + SETTLE_FIRST)") && PAGE.contains("g.total = g.branch + g.flags + g.move + g.back + g.seen + g.proposals + g.settle"));
    assert!(PAGE.contains("sec('Open questions', g.settle") && PAGE.contains("Show all ${grouped(g.settle)}"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn people_hold_only_people_and_one_person_once() {
    let dir = space("people");
    let srv = serve(&dir);
    // a grade given under a sign-in's name ("priyashah at harborpine.example")
    let ok = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["trust", "accept", "Client", "--kind", "entity", "--by", "priyashah at harborpine.example", "--no-examples", "--dir", dir.to_str().unwrap()]).output().unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let names = |j: &Json| j["people"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    let p = http(srv.port, "GET", "/api/people", None);
    let got = names(&p);
    assert!(got.contains(&"Priya Shah".to_string()) && !got.iter().any(|n| n.contains(" at ")), "one person, not two: {:?}", got);
    assert!(got.contains(&"Fennel public ad archive".to_string()) && got.contains(&"Harbor intake form".to_string()), "{:?}", got);
    // Not a person: kept in people.yaml, gone from the list, and back again
    for n in ["Fennel public ad archive", "Harbor intake form"] {
        let r = http(srv.port, "POST", "/api/people", Some(&json!({ "op": "not_person", "name": n, "by": "Sam Lee" })));
        assert_eq!(r["written"], true, "{}", r);
    }
    let text = fs::read_to_string(dir.join("people.yaml")).unwrap();
    assert!(text.contains("name: Not a person") && text.contains("- Fennel public ad archive") && text.contains("- Harbor intake form"), "{}", text);
    let p = http(srv.port, "GET", "/api/people", None);
    assert!(!names(&p).iter().any(|n| n.contains("archive") || n.contains("form") || n == "Not a person"), "{:?}", names(&p));
    assert_eq!(p["not_people"], json!(["Fennel public ad archive", "Harbor intake form"]));
    assert!(diags(&dir).iter().all(|d| d["code"] != "W121" && d["code"] != "W119"), "people.yaml stays sound");
    // and a decision whose `by` is one of them says so (W181), with no guessing about companies
    let w181: Vec<Json> = diags(&dir).into_iter().filter(|d| d["code"] == "W181").collect();
    assert_eq!(w181.len(), 2, "{:?}", w181);
    let r = http(srv.port, "POST", "/api/people", Some(&json!({ "op": "is_person", "name": "Harbor intake form", "by": "Sam Lee" })));
    assert_eq!(r["written"], true, "{}", r);
    assert!(names(&http(srv.port, "GET", "/api/people", None)).contains(&"Harbor intake form".to_string()));
    // what every agent is told: `by` is a person; a document, an archive, a form or a company goes in `source`
    let r = talk(&dir, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })]);
    let tools = r[0]["result"]["tools"].to_string();
    assert!(tools.contains("a document, an archive, a form, a system or another company goes in `source`, never in `by`"), "propose_patch says it");
    let _ = fs::remove_dir_all(&dir);
}

const PARTNER: &str = "entity: Partner
description: A company we exchange data with under an agreement.
properties:
  partner_id: { type: string, key: true }
  name: string
  status: string
  warehouse_status: string
instances:
  - { partner_id: acme, name: Acme, status: open, warehouse_status: Snowflake share. }
  - { partner_id: globex, name: Globex, status: disputed, warehouse_status: Nightly BigQuery export. }
  - { partner_id: initech, name: Initech, status: open, warehouse_status: CSV drop each month. }
  - { partner_id: hooli, name: Hooli, status: disputed, warehouse_status: Postgres replica. }
";

/// Items 8 to 10 (added to 0.4.19, every name made up): a review shows the rows it adds as a table and a changed row
/// field by field; a row field filled with "doesn't apply" text is W182 and a few repeated values kept as text W183,
/// each with its fix in the agent's answer.
#[test]
fn rows_show_as_a_table_on_the_review_and_filler_and_untyped_values_are_asked() {
    let dir = space("rows");
    fs::write(dir.join("types/partner.yaml"), PARTNER).unwrap();
    let ops = json!([
        { "op": "set_row", "type": "Partner", "key": "globex", "set": { "warehouse_status": "Nightly BigQuery export, kept 400 days." } },
        { "op": "set_row", "type": "Partner", "key": "umbrella", "set": { "name": "Umbrella", "status": "open", "warehouse_status": "Not applicable for this partner." },
          "decided": { "by": "Priya Shah", "at": "2026-12-15", "source": { "kind": "call", "ref": "Kick-off call" }, "statement": "Umbrella joins as a partner.", "status": "decided" } },
        { "op": "set_row", "type": "Partner", "key": "hooli-2", "set": { "name": "Hooli Two", "status": "open", "warehouse_status": "Replica at postgres://svc:s3cret@db.example.com/hooli" } }
    ]);
    let r = talk(&dir, &[json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "propose_patch", "arguments": { "ops": ops, "reason": "Umbrella joins." } } })]);
    let a = answer(&r[0]);
    let w182 = a["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == "W182").cloned().unwrap_or_else(|| panic!("W182 in what it adds: {}", a));
    assert!(w182["message"].as_str().unwrap().contains("row `umbrella`") && w182["fix"].as_str().unwrap().contains("Leave those fields empty"), "{}", w182);
    // W183 was there before (status repeats open), so it is still open in what the change touched, with its fix
    let w183 = a["still_open"].as_array().into_iter().flatten().find(|d| d["code"] == "W183").cloned().unwrap_or_else(|| panic!("W183 still open: {}", a));
    assert!(w183["message"].as_str().unwrap().contains("`status` (disputed, open: `type: enum`"), "{}", w183);
    assert!(w183["fix"].as_str().unwrap().contains("`type: enum`"), "{}", w183);
    // the review: the new row as a row of fields, the changed row field by field
    let id = a["queued"].as_str().unwrap().to_string();
    let srv = serve(&dir);
    let rv = http(srv.port, "GET", &format!("/api/proposals/{}/review", id), None);
    let partner = rv["changes"].as_array().unwrap().iter().find(|c| c["name"] == "Partner").cloned().unwrap();
    let diffs = partner["diffs"].as_array().unwrap();
    let added = diffs.iter().find(|d| d["row"]["partner_id"] == "umbrella").unwrap_or_else(|| panic!("the new row's fields: {}", partner));
    assert_eq!((added["before"].as_str(), added["row"]["name"].as_str()), (Some(""), Some("Umbrella")));
    assert!(added["row"].get("decided").is_none(), "who decided it is said apart: {}", added);
    let secret = diffs.iter().find(|d| d["row"]["partner_id"] == "hooli-2").unwrap();
    assert!(!secret["row"].to_string().contains("s3cret") && !secret["after"].as_str().unwrap().contains("s3cret"), "a password in a row is masked as in the line's words: {}", secret);
    assert!(diffs.iter().any(|d| d["what"] == "row globex › warehouse status" && d["before"] == "Nightly BigQuery export." && d["after"] == "Nightly BigQuery export, kept 400 days." && d.get("row").is_none()), "{}", partner);
    let _ = fs::remove_dir_all(&dir);
}

/// The page's rows table (item 8) and the review's rows table, run in node: the first 25 rows then Show all, a
/// filter, sort by a column, an open question marked on its row, an empty cell, columns in plain words.
#[test]
fn the_rows_table_filters_sorts_and_marks_open_questions() {
    let has_node = Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed for the rows table checks, and CI has it");
        return;
    }
    let cut = |from: &str, to: &str| -> String {
        let a = PAGE.find(from).unwrap_or_else(|| panic!("{}", from));
        let b = a + PAGE[a..].find(to).unwrap_or_else(|| panic!("{}", to));
        PAGE[a..b].to_string()
    };
    let table = cut("// ---------- an entity's rows as a table you can use", "async function dataTab(d){");
    let mini = cut("// rows a suggestion adds or takes out, as a small table", "function changeHtml(c){");
    let stubs = r#"
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const jq = (s) => esc(JSON.stringify(String(s ?? '')));
const grouped = (n) => Number(n || 0).toLocaleString('en-US'), fmtN = grouped;
const plural = (n, word, many) => `${n} ${n === 1 ? word : (many || word + 's')}`;
const labelOf = (n) => { const s = String(n).replace(/_/g, ' '); return s.charAt(0).toUpperCase() + s.slice(1); };
const foldName = (s) => String(s || '').toLowerCase().split(/\s+/).filter(Boolean).join(' ');
const skey = (s) => String(s).replace(/[^\w-]/g, '_');
const $ = () => null;
"#;
    let body = r#"
const rows = []; for (let i = 1; i <= 30; i++) rows.push({ partner_id: 'p' + String(i).padStart(2, '0'), name: i === 7 ? 'Globex <b>Freight</b>' : 'Acme ' + i, status: ['open', 'disputed', 'resolved'][i % 3], note: i === 3 ? null : 'x'.repeat(i) });
RT.Partner = { rows, total: 30, cols: ['partner_id', 'name', 'status', 'note'], key: 'partner_id', open: { p05: ['Which warehouse holds the rows?'] }, q: '', sort: '', dir: 1, shown: 25 };
const first = rtTable('Partner');
RT.Partner.q = 'disputed'; const filtered = rtTable('Partner');
RT.Partner.q = ''; RT.Partner.sort = 'status'; RT.Partner.dir = -1; const sorted = rtTable('Partner');
RT.Partner.sort = ''; RT.Partner.shown = 30; const all = rtTable('Partner');
const nums = ['0.5', '0.25', '10', '2'].sort(rtCmp);
const longCell = rtValue('x'.repeat(81)), shortCell = rtValue('short');
const mini = rowsMini(rows.slice(0, 7).map(r => ({ partner_id: r.partner_id, name: r.name })), 'new');
const count = (h, re) => (h.match(re) || []).length;
console.log(JSON.stringify({ firstRows: count(first, /<tr>/g) - 1, showAll: /Show all 30/.test(first), filtered: count(filtered, /<tr>/g) - 1, filterSaid: /10 of 30 rows match/.test(filtered),
  sortedFirst: (/<tbody><tr><td><span[^>]*>([^<]*)</.exec(sorted) || [])[1], allRows: count(all, /<tr>/g) - 1, marked: /p05<\/span> <span class="tag warn small" title="Which warehouse holds the rows\?">1 open question/.test(first),
  empty: /<span class="hint">—<\/span>/.test(first), header: /Partner id/.test(first) && /title="partner_id"/.test(first), escaped: !/<b>Freight/.test(all) && /&lt;b&gt;Freight/.test(all),
  mini: { caption: /<caption>7 new rows<\/caption>/.test(mini), more: /Show all 7/.test(mini), firstFive: count(mini.split('<details')[0], /<tr>/g) - 1 },
  nums, longOpens: /role="button"/.test(longCell), shortPlain: !/role="button"|tabindex/.test(shortCell), sortOnTh: /<th scope="col" aria-sort="none"><button/.test(all) }));
"#;
    let script = format!("{}\n{}\n{}\n{}", stubs, table, mini, body);
    let out = Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let got: Json = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(got["firstRows"], 25, "the first 25: {}", got);
    assert_eq!(got["showAll"], true);
    assert_eq!((got["filtered"].as_u64(), got["filterSaid"].as_bool()), (Some(10), Some(true)), "{}", got);
    assert_eq!(got["sortedFirst"], "p02", "sorted by status, z to a (resolved first), ties in the rows' order: {}", got);
    assert_eq!(got["allRows"], 30);
    assert_eq!(got["marked"], true, "the open question on its row: {}", got);
    assert_eq!((got["empty"].as_bool(), got["header"].as_bool(), got["escaped"].as_bool()), (Some(true), Some(true), Some(true)), "{}", got);
    assert_eq!(got["mini"], json!({ "caption": true, "more": true, "firstFive": 5 }));
    assert_eq!(got["nums"], json!(["0.25", "0.5", "2", "10"]), "numbers sort as numbers");
    assert_eq!((got["longOpens"].as_bool(), got["shortPlain"].as_bool(), got["sortOnTh"].as_bool()), (Some(true), Some(true), Some(true)), "only a long cell is a button; aria-sort on the heading: {}", got);
}
