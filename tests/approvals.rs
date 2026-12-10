//! Approvals by input and who may call an action (format 5 spec, part A; build step 8; #14), end to
//! end: the entry that applies and its answer fields, the caller check over the CLI, stdio and HTTP
//! (a name a person bound to an OAuth connection, "Acts as", wins, amendment M1 and #42), a function's list honoured only in a space
//! that is format 5 on disk, E040/W159/W160 in `validate`, `describe` and `summary`, the ops and
//! what always waits for a person (amendments M3, M4), people, sheets and both exports. Every space
//! here is made up. Ports 7730 to 7739 are this file's own.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const TOKEN: &str = "approvals-test-login-token-0123456789abcdefgh";
const AGENT_TOKEN: &str = "approvals-test-agent-token-0123456789abcdefgh";

struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-approvals-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Space(dir)
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_default()
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = bin().args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn text_of(dir: &Path, args: &[&str]) -> String {
    let out = bin().args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, text))
}

fn coded(dir: &Path, code: &str) -> Vec<String> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default().iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn problems(dir: &Path) -> Vec<String> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default().iter().map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

const ORDER: &str = "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  total: { type: number, description: What was paid. }\n";

/// The shop of spec A2: nobody under 50, the Store manager up to 500, the Owner above; and who may ask.
const REFUND: &str = "# who says yes\naction: refund_order\ndescription: Return money on an order.\ninputs:\n  order: Order\n  amount: number\nmay_be_called_by: [support-agent]\napprovals:\n  - when: amount < 50\n    by: nobody\n  - when: amount <= 500\n    by: Store manager\n  - by: Owner\n";

fn shop(tag: &str) -> Space {
    Space::new(tag, &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", REFUND)])
}

fn check(dir: &Path, action: &str, args: &[&str]) -> Json {
    let mut all = vec!["check", action];
    all.extend_from_slice(args);
    cli(dir, &all)
}

const O: &str = r#"order={"order_id":"1042","total":412}"#;

// ---------------------------------------------------------------------------------------------
// The entry that applies
// ---------------------------------------------------------------------------------------------

#[test]
fn the_shops_three_tiers_name_nobody_the_store_manager_and_the_owner() {
    let sp = shop("tiers");
    assert!(problems(&sp.0).is_empty(), "{:?}", problems(&sp.0));
    for (amount, who, entry, when) in [("30", "", 1, json!("amount < 50")), ("300", "Store manager", 2, json!("amount <= 500")), ("900", "Owner", 3, Json::Null)] {
        let a = format!("amount={}", amount);
        let j = check(&sp.0, "refund_order", &[O, &a, "--caller", "support-agent"]);
        assert_eq!(j["verdict"], "pass", "{}: {}", amount, j);
        assert_eq!(j["requires_approval_from"], who, "{}: {}", amount, j);
        let by: Vec<&str> = if who.is_empty() { vec![] } else { vec![who] };
        assert_eq!(j["approval"], json!({ "by": by, "entry": entry, "of": 3, "when": when }), "{}: {}", amount, j);
    }
    // the same over MCP, as the spec's answer writes it (A4)
    let mut a = Agent::start(&sp.0);
    let j = json_of(&a.tool("validate", json!({ "action": "refund_order", "inputs": { "order": { "order_id": "1042", "total": 412 }, "amount": 300 }, "caller": "support-agent" })));
    assert_eq!(j["requires_approval_from"], "Store manager");
    assert_eq!(j["approval"], json!({ "by": ["Store manager"], "entry": 2, "of": 3, "when": "amount <= 500" }));
    assert_eq!(j["caller"], json!({ "name": "support-agent", "known_by": "said", "allowed": true }));
    // the CLI says which entry applied, and who asked
    let t = text_of(&sp.0, &["check", "refund_order", O, "amount=300", "--caller", "support-agent"]);
    assert!(t.contains("approval: Store manager (entry 2 of 3: amount <= 500)") && t.contains("caller: support-agent may call this action (as said)"), "{}", t);
}

#[test]
fn a_migrated_one_entry_action_answers_its_old_sentence_byte_for_byte() {
    let sentence = "Nobody under $50; Store manager up to $500; Owner above";
    // format 4, read in memory: the old key moves to one entry, and the answer is the old text
    let old = Space::new("byte4", &[("ontology.yaml", "name: shop\nformat: 4\n"), ("types/order.yaml", &ORDER.replace("entity:", "type:")), ("actions/refund.yaml", &format!("action: refund_order\ndescription: Give money back.\ninputs: {{ order: Order }}\nrequires_approval_from: {}\n", sentence))]);
    // format 5 on disk, as `migrate` writes it
    let new = Space::new("byte5", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", &format!("action: refund_order\ndescription: Give money back.\ninputs: {{ order: Order }}\napprovals:\n  - by: {}\n", sentence))]);
    for sp in [&old, &new] {
        let j = check(&sp.0, "refund_order", &[O]);
        assert_eq!(j["requires_approval_from"], sentence, "{}", j);
        assert_eq!(j["approval"], json!({ "by": [sentence], "entry": 1, "of": 1, "when": null }), "{}", j);
        assert_eq!(j["verdict"], "pass", "{}", j);
        assert!(j.get("caller").is_none(), "nobody said who asked: {}", j);
    }
    // the sentence is W160 once the space is format 5; an older space is listed by migrate instead
    assert_eq!(coded(&new.0, "W160"), vec!["`by` on refund_order reads as a sentence, not a name. Split it into entries with `when:` so the check can name the one that applies.".to_string()]);
    assert!(coded(&old.0, "W160").is_empty());
}

#[test]
fn a_row_missing_the_field_a_when_reads_is_unknown_and_no_later_entry_is_used() {
    let action = "action: refund_order\ndescription: Return money.\ninputs:\n  order: Order\napprovals:\n  - when: order.total <= 500\n    by: Store manager\n  - by: Owner\n";
    let sp = Space::new("missing", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", action)]);
    let j = check(&sp.0, "refund_order", &[r#"order={"order_id":"1042"}"#]);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    assert_eq!(j["requires_approval_from"], "", "the Owner (a later entry) is never named: {}", j);
    assert!(j.get("approval").is_none(), "{}", j);
    assert_eq!(
        j["summary"],
        "refund_order's approver could not be worked out: entry 1 of 2 (`order.total <= 500`) reads `order.total`, which was not given. Fetch it with your own connector and pass it inline. No later entry is used in its place."
    );
    // given, it is worked out; and a `when` whose answer doesn't need the field is worked out too
    assert_eq!(check(&sp.0, "refund_order", &[O])["requires_approval_from"], "Store manager");
    let guarded = action.replace("order.total <= 500", "has(order.total) && order.total <= 500");
    fs::write(sp.0.join("actions/refund.yaml"), guarded).unwrap();
    let j = check(&sp.0, "refund_order", &[r#"order={"order_id":"1042"}"#]);
    assert_eq!((j["verdict"].as_str(), j["requires_approval_from"].as_str()), (Some("pass"), Some("Owner")), "{}", j);
}

// ---------------------------------------------------------------------------------------------
// Who may ask
// ---------------------------------------------------------------------------------------------

#[test]
fn a_limited_action_passes_the_right_caller_fails_the_wrong_one_and_is_unknown_with_none() {
    let sp = shop("callers");
    let j = check(&sp.0, "refund_order", &[O, "amount=300", "--caller", " SUPPORT-agent "]);
    assert_eq!(j["verdict"], "pass", "names compare without capitals or spaces: {}", j);
    let j = check(&sp.0, "refund_order", &[O, "amount=300", "--caller", "marketing-agent"]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert_eq!(j["summary"], "refund_order is blocked: marketing-agent is not in may_be_called_by [support-agent].");
    assert_eq!(j["caller"], json!({ "name": "marketing-agent", "known_by": "said", "allowed": false }));
    let j = check(&sp.0, "refund_order", &[O, "amount=300"]);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    assert_eq!(j["summary"], "refund_order is limited to [support-agent]. Say who is asking: pass `caller`.");
    // the CLI's exit codes follow the verdict
    let code = |args: &[&str]| bin().args(["check", "refund_order", O, "amount=30"]).args(args).args(["--no-examples", "--dir"]).arg(&sp.0).output().unwrap().status.code();
    assert_eq!((code(&["--caller", "support-agent"]), code(&["--caller", "marketing-agent"]), code(&[])), (Some(0), Some(2), Some(3)));
    // over stdio the argument is the caller, taken as said
    let mut a = Agent::start(&sp.0);
    let inputs = json!({ "order": { "order_id": "1042", "total": 412 }, "amount": 30 });
    let j = json_of(&a.tool("validate", json!({ "action": "refund_order", "inputs": inputs, "caller": "marketing-agent" })));
    assert_eq!((j["verdict"].as_str(), j["caller"]["known_by"].as_str()), (Some("fail"), Some("said")), "{}", j);
    let j = json_of(&a.tool("validate", json!({ "action": "refund_order", "inputs": inputs })));
    assert_eq!(j["verdict"], "unknown", "{}", j);
    // [nobody]: no agent, whoever asks
    fs::write(sp.0.join("actions/refund.yaml"), REFUND.replace("[support-agent]", "[nobody]")).unwrap();
    for c in [&["--caller", "support-agent"][..], &[]] {
        let mut args = vec![O, "amount=30"];
        args.extend_from_slice(c);
        let j = check(&sp.0, "refund_order", &args);
        assert_eq!(j["verdict"], "fail", "{}", j);
        assert!(j["summary"].as_str().unwrap().contains("refund_order is never done by an agent: its may_be_called_by is [nobody]. A person does it by hand"), "{}", j);
    }
    assert!(cli(&sp.0, &["describe", "refund_order"])["agents"].as_str().unwrap().starts_with("never"));
}

#[test]
fn a_functions_list_behind_does_is_honoured_in_format_5_and_not_in_format_4() {
    let files = |format: u32| -> Vec<(String, String)> {
        let entity = if format >= 5 { "entity" } else { "type" };
        vec![
            ("ontology.yaml".into(), format!("name: reports\nformat: {}\n", format)),
            ("types/report.yaml".into(), format!("{}: Report\ndescription: A report.\nproperties:\n  report_id: {{ type: string, key: true }}\n  kind: {{ type: string }}\n", entity)),
            ("functions/send.yaml".into(), "function: send_report_email\ndescription: Mail a report.\nruns: { kind: manual }\nmay_be_called_by: [reporting-agent]\n".into()),
            ("functions/print.yaml".into(), "function: print_report\ndescription: Print a report.\nruns: { kind: manual }\n".into()),
            ("actions/send.yaml".into(), "action: send_report\ndescription: Send it.\ninputs: { report: Report }\ndoes:\n  - { when: 'report.kind == \"paper\"', function: print_report }\n  - { function: send_report_email }\n".into()),
        ]
    };
    let mk = |f: u32| {
        let fs_: Vec<(String, String)> = files(f);
        let refs: Vec<(&str, &str)> = fs_.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        Space::new(&format!("fn{}", f), &refs)
    };
    let (five, four) = (mk(5), mk(4));
    let mail = r#"report={"report_id":"R-1","kind":"mail"}"#;
    let paper = r#"report={"report_id":"R-1","kind":"paper"}"#;
    // format 5: the function `does:` picks for these inputs limits who may ask
    assert_eq!(check(&five.0, "send_report", &[mail, "--caller", "reporting-agent"])["verdict"], "pass");
    let j = check(&five.0, "send_report", &[mail]);
    assert_eq!(j["verdict"], "unknown", "{}", j);
    assert_eq!(j["summary"], "send_report does send_report_email, which is limited to [reporting-agent]. Say who is asking: pass `caller`.");
    let j = check(&five.0, "send_report", &[mail, "--caller", "marketing-agent"]);
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(j["summary"].as_str().unwrap().contains("marketing-agent is not in may_be_called_by [reporting-agent] on send_report_email, the function send_report does"), "{}", j);
    // a paper report is printed: the mail function is not picked, so its list doesn't apply
    assert_eq!(check(&five.0, "send_report", &[paper])["verdict"], "pass");
    // format 4 read in memory keeps its old verdict, with or without a caller
    for c in [&[][..], &["--caller", "marketing-agent"]] {
        let mut args = vec![mail];
        args.extend_from_slice(c);
        let j = check(&four.0, "send_report", &args);
        assert_eq!(j["verdict"], "pass", "{:?}: {}", c, j);
    }
}

// ---------------------------------------------------------------------------------------------
// Over HTTP: the agent token says; a name a person bound to an OAuth connection ("Acts as") wins (M1, #42)
// ---------------------------------------------------------------------------------------------

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Server {
    let child = bin()
        .args(["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--token", TOKEN])
        .env_remove("LOREFILE_TOKEN")
        .env_remove("LOREFILE_PUBLIC_URL")
        .env("LOREFILE_AGENT_TOKEN", AGENT_TOKEN)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && TcpStream::connect(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
    Server(child)
}

/// One raw HTTP/1.1 request: status, head and body (a chunked body put back together).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: 127.0.0.1:{}\r\n", port));
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut body = bytes[at..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut rest) = (Vec::new(), &body[..]);
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            let after = &rest[i + 2..];
            if n == 0 || after.len() < n {
                break;
            }
            out.extend_from_slice(&after[..n]);
            rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
        }
        body = out;
    }
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, head, String::from_utf8_lossy(&body).into_owned())
}

const PUBLIC: &str = "approvals-otter.example";
const LOOPBACK: &str = "http://127.0.0.1:33418/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// An OAuth connection named `client_name`, approved by a person signed in on the page with "Acts
/// as" set to `acts_as` (empty: none): its token.
fn connect(port: u16, client_name: &str, acts_as: &str) -> String {
    let tunnel = |more: &[(&'static str, String)]| -> Vec<(&'static str, String)> {
        let mut v = vec![("Host", PUBLIC.to_string()), ("X-Forwarded-Proto", "https".to_string())];
        v.extend_from_slice(more);
        v
    };
    let req = |method: &str, path: &str, h: Vec<(&'static str, String)>, body: &str| {
        let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        http(port, method, path, &hs, body)
    };
    let body = json!({ "client_name": client_name, "redirect_uris": [LOOPBACK], "grant_types": ["authorization_code", "refresh_token"], "token_endpoint_auth_method": "none" }).to_string();
    let (status, _, r) = req("POST", "/oauth/register", tunnel(&[("Content-Type", "application/json".into())]), &body);
    assert_eq!(status, 201, "{}", r);
    let client = json_of(&r)["client_id"].as_str().unwrap().to_string();
    let resource = format!("https://{}/mcp", PUBLIC);
    let q = format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state=st&scope={}&resource={}", client, enc(LOOPBACK), CHALLENGE, enc("lorefile:read"), enc(&resource));
    let (_, _, page) = req("GET", &q, tunnel(&[]), "");
    let id = page.split("name=\"request\" value=\"").nth(1).map(|s| s.split('"').next().unwrap().to_string()).unwrap_or_else(|| panic!("{}", page));
    let (_, head, _) = http(port, "POST", "/api/login", &[("Content-Type", "application/json")], &json!({ "token": TOKEN }).to_string());
    let cookie = head.lines().find(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).map(|l| l.split_once(':').unwrap().1.split(';').next().unwrap().trim().to_string()).unwrap();
    let (status, head, r) = req("POST", "/oauth/authorize", tunnel(&[("Content-Type", "application/x-www-form-urlencoded".into()), ("Origin", format!("https://{}", PUBLIC)), ("Cookie", cookie)]), &format!("request={}&decision=allow&acts_as={}", id, enc(acts_as)));
    assert_eq!(status, 302, "{}", r);
    let loc = head.lines().find(|l| l.to_ascii_lowercase().starts_with("location:")).unwrap().split_once(':').unwrap().1.trim().to_string();
    let code = loc.split_once('?').unwrap().1.split('&').find_map(|p| p.strip_prefix("code=")).unwrap().to_string();
    let form = format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}", code, enc(LOOPBACK), client, VERIFIER, enc(&resource));
    let (status, _, r) = req("POST", "/oauth/token", tunnel(&[("Content-Type", "application/x-www-form-urlencoded".into())]), &form);
    assert_eq!(status, 200, "{}", r);
    json_of(&r)["access_token"].as_str().unwrap().to_string()
}

fn validate_over_http(port: u16, bearer: &str, oauth: bool, args: Json) -> Json {
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "validate", "arguments": args } });
    let auth = format!("Bearer {}", bearer);
    let mut h: Vec<(&str, &str)> = vec![("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    let proto = [("Host", PUBLIC), ("X-Forwarded-Proto", "https")];
    if oauth {
        h.extend_from_slice(&proto);
    }
    let (status, _, r) = http(port, "POST", "/mcp", &h, &msg.to_string());
    assert_eq!(status, 200, "{}", r);
    let reply = json_of(&r);
    json_of(reply["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", reply)))
}

const UNNAMED: &str = "This connection acts as no caller: a person sets \"Acts as\" for it in Settings › Connections.";

/// #42, the issue's own case: an app that registers under a caller's name, allowed with "Acts as"
/// left empty, does not pass as that caller, whether or not it says the name. The agent token keeps
/// taking `caller` as said.
#[test]
fn an_app_that_names_itself_after_a_caller_does_not_pass_as_it() {
    let sp = shop("oauth");
    let port = 7730;
    let _srv = serve(&sp.0, port);
    let args = json!({ "action": "refund_order", "inputs": { "order": { "order_id": "1042", "total": 412 }, "amount": 300 }, "caller": "support-agent" });
    // the agent token names no agent: the argument is the caller, as said
    let j = validate_over_http(port, AGENT_TOKEN, false, args.clone());
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["caller"], json!({ "name": "support-agent", "known_by": "said", "allowed": true }));
    // an app that called itself "support-agent", and a person left "Acts as" empty
    let token = connect(port, "support-agent", "");
    let j = validate_over_http(port, &token, true, args.clone());
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(j.get("caller").is_none(), "nobody Lorefile can name is asking: {}", j);
    assert!(j["summary"].as_str().unwrap().contains(&format!("refund_order is limited to [support-agent]. {}", UNNAMED)), "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n.as_str() == Some(&format!("caller \"support-agent\" ignored. {}", UNNAMED))), "{}", j);
    // without the argument: the same fail, and no note about it
    let mut none = args.clone();
    none.as_object_mut().unwrap().remove("caller");
    let j = validate_over_http(port, &token, true, none);
    assert_eq!(j["verdict"], "fail", "{}", j);
    assert!(j.get("caller").is_none(), "{}", j);
    assert!(j["summary"].as_str().unwrap().contains("Settings › Connections"), "{}", j);
    assert!(!j["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap_or("").contains("ignored")), "{}", j);
}

/// #42: the caller is the name a person set at Allow, whatever the app is called and whatever it
/// says; a different `caller` is ignored with a note.
#[test]
fn a_connection_asks_as_the_name_a_person_set_at_allow() {
    let sp = shop("acts-as");
    let port = 7732;
    let _srv = serve(&sp.0, port);
    let token = connect(port, "ChatGPT", "support-agent");
    let mut args = json!({ "action": "refund_order", "inputs": { "order": { "order_id": "1042", "total": 412 }, "amount": 300 } });
    let j = validate_over_http(port, &token, true, args.clone());
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["caller"], json!({ "name": "support-agent", "known_by": "connection", "allowed": true }), "{}", j);
    args["caller"] = json!("billing-agent");
    let j = validate_over_http(port, &token, true, args);
    assert_eq!(j["verdict"], "pass", "{}", j);
    assert_eq!(j["caller"], json!({ "name": "support-agent", "known_by": "connection", "allowed": true }), "{}", j);
    assert!(j["notes"].as_array().unwrap().iter().any(|n| n == "caller \"billing-agent\" ignored: this connection is support-agent"), "{}", j);
}

// ---------------------------------------------------------------------------------------------
// validate: E040, W159, W160
// ---------------------------------------------------------------------------------------------

#[test]
fn validate_names_e040_w159_and_w160() {
    let action = "action: refund_order\ndescription: Return money.\ninputs:\n  order: Order\n  amount: number\nmay_be_called_by: [nobody, support-agent]\napprovals:\n  - when: ordr.total <= 500\n    by: Store manager\n  - when: amount > 500\n    by: refund-bot\n";
    let function = "function: issue_refund\ndescription: Refund through the till.\nruns: { kind: manual }\nmay_be_called_by: [till@shop.example]\n";
    let sp = Space::new("codes", &[("ontology.yaml", "name: shop\nformat: 5\n"), ("types/order.yaml", ORDER), ("actions/refund.yaml", action), ("functions/refund.yaml", function)]);
    let e = coded(&sp.0, "E040");
    assert!(e.contains(&"`approvals` entry 1 on refund_order reads `ordr.total`; its inputs are order, amount.".to_string()), "{:?}", e);
    assert!(e.iter().any(|m| m.contains("`may_be_called_by` on refund_order says `nobody` beside support-agent")), "{:?}", e);
    let w = coded(&sp.0, "W159");
    assert_eq!(w.len(), 1, "{:?}", w);
    assert!(w[0].starts_with("The last `approvals` entry on refund_order has a `when`"), "{:?}", w);
    let w = coded(&sp.0, "W160");
    assert!(w.iter().any(|m| m.contains("names an agent (refund-bot)")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("`may_be_called_by` on issue_refund names an address (till@shop.example)")), "{:?}", w);
}

// ---------------------------------------------------------------------------------------------
// describe and summary
// ---------------------------------------------------------------------------------------------

#[test]
fn describe_gives_the_entries_with_their_words_and_summary_says_by_what() {
    let sp = shop("describe");
    let d = cli(&sp.0, &["describe", "refund_order"]);
    assert_eq!(
        d["approvals"],
        json!([
            { "when": "amount < 50", "by": "nobody", "words": "nobody when amount < 50" },
            { "when": "amount <= 500", "by": "Store manager", "words": "Store manager when amount <= 500" },
            { "by": "Owner", "words": "Owner otherwise" },
        ]),
        "{}",
        d
    );
    assert_eq!(d["may_be_called_by"], json!(["support-agent"]));
    assert_eq!(d["agents"], "run when amount < 50; ask first: Store manager when amount <= 500; ask first: Owner otherwise");
    let s = text_of(&sp.0, &["summary"]);
    assert!(s.contains("Approval: nobody, Store manager or Owner, by amount."), "{}", s);
    let mut a = Agent::start(&sp.0);
    let t = a.summary(json!({ "task": "refund an order", "max_words": 300 }));
    assert!(t.contains("refund_order (nobody, Store manager or Owner, by amount)") || t.contains("approval: nobody, Store manager or Owner, by amount"), "{}", t);
}

// ---------------------------------------------------------------------------------------------
// The ops, and what always waits for a person (M3, M4)
// ---------------------------------------------------------------------------------------------

/// A shop where an agent's clean change is written straight away.
fn editable(tag: &str) -> Space {
    Space::new(tag, &[
        ("ontology.yaml", "name: shop\nformat: 5\nchecked_with: 0.4.0\n"),
        ("types/order.yaml", ORDER),
        ("actions/refund.yaml", REFUND),
        ("functions/refund.yaml", "function: issue_refund\ndescription: Refund through the till.\nruns: { kind: manual }\nmay_be_called_by: [billing-agent]\n"),
    ])
}

fn held(sp: &Space, tool: &str, args: Json) -> Json {
    let before: Vec<String> = ["actions/refund.yaml", "functions/refund.yaml", "ontology.yaml"].iter().map(|f| sp.read(f)).collect();
    let mut a = Agent::start_with(&sp.0, &["--allow-edit", "--no-history"]);
    let (text, error) = a.call(tool, args.clone());
    assert!(!error, "{}: {}", args, text);
    let j = json_of(&text);
    assert_eq!(j["written"], false, "written with no person: {}", j);
    assert!(j["queued"].as_str().is_some() && text.contains("waits for a person"), "{}", text);
    let after: Vec<String> = ["actions/refund.yaml", "functions/refund.yaml", "ontology.yaml"].iter().map(|f| sp.read(f)).collect();
    assert_eq!(before, after, "nothing was written: {}", args);
    j
}

#[test]
fn set_approvals_and_set_callers_wait_for_a_person_even_on_a_server_that_writes_clean_changes() {
    let sp = editable("held");
    let list = json!([{ "when": "amount < 100", "by": "nobody" }, { "by": "Owner" }]);
    let j = held(&sp, "propose_patch", json!({ "op": "set_approvals", "action": "refund_order", "approvals": list, "reason": "Two tiers now." }));
    assert!(j["note"].as_str().unwrap_or("").contains("changes who approves `refund_order`") || j.to_string().contains("changes who approves `refund_order`"), "{}", j);
    held(&sp, "propose_patch", json!({ "op": "set_callers", "action": "refund_order", "may_be_called_by": ["support-agent", "billing-agent"], "reason": "r" }));
    held(&sp, "propose_patch", json!({ "op": "set_callers", "function": "issue_refund", "may_be_called_by": [], "reason": "r" }));
    // the whole file through propose_change: an entry removed, entries reordered, the list gone
    for new in [REFUND.replace("  - by: Owner\n", ""), REFUND.replace("  - when: amount < 50\n    by: nobody\n  - when: amount <= 500\n    by: Store manager\n", "  - when: amount <= 500\n    by: Store manager\n  - when: amount < 50\n    by: nobody\n"), REFUND.replace("may_be_called_by: [support-agent]\n", "")] {
        held(&sp, "propose_change", json!({ "file": "actions/refund.yaml", "content": new, "reason": "r" }));
    }
    // renaming the action away, and an agent silencing W156
    held(&sp, "propose_change", json!({ "file": "actions/refund.yaml", "content": REFUND.replace("action: refund_order", "action: refund_order_old"), "reason": "r" }));
    held(&sp, "propose_change", json!({ "file": "ontology.yaml", "content": "name: shop\nformat: 5\nchecked_with: 9.9.9\n", "reason": "r" }));
    // a new action's approvals follow the server's mode: written straight away
    let mut a = Agent::start_with(&sp.0, &["--allow-edit", "--no-history"]);
    let text = a.tool("propose_patch", json!({ "op": "add_action", "action": "void_order", "description": "Void an unpaid order.", "inputs": { "order": "Order", "amount": "number" }, "approvals": [{ "when": "amount > 1000", "by": "Owner" }, { "by": "nobody" }], "reason": "r" }));
    assert_eq!(json_of(&text)["written"], true, "{}", text);
    let d = cli(&sp.0, &["describe", "void_order"]);
    assert_eq!(d["approvals"][0]["words"], "Owner when amount > 1000", "{}", d);
}

/// What a blocking guardrail stops waits for a person too, whichever tool and file it comes through, and
/// the check answers as before; a change that leaves it alone is written.
#[test]
fn an_agent_can_not_weaken_a_blocking_guardrail_on_a_server_that_writes_clean_changes() {
    let rules = "constraints:\n  - { id: OR-1, name: Small ones only, applies_to: Order, rule: total <= 100.0, severity: block, rationale: r }\n  - { id: OR-2, name: Gifts are free, applies_to: Gift, rule: total == 0.0, severity: block, rationale: r }\n";
    let sp = Space::new("weaken", &[
        ("ontology.yaml", "name: shop\nformat: 5\n"),
        ("types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true }\n  total: { type: number, description: What was paid. }\n  kind: { type: string, description: gift or sale. }\ninstances:\n  - { order_id: O-1, total: 500, kind: sale }\n  - { order_id: O-2, total: 5, kind: gift }\n"),
        ("types/gift.yaml", "entity: Gift\ndescription: A gift.\nextends: Order\nwhere: { kind: gift }\n"),
        ("constraints/orders.yaml", rules),
        ("actions/ship.yaml", "action: ship_order\ndescription: Send it.\ninputs: { order: Order }\n"),
    ]);
    let verdicts = || ["order=O-1", "order=O-2"].map(|o| cli(&sp.0, &["check", "ship_order", o])["verdict"].clone());
    assert_eq!(verdicts(), [json!("fail"), json!("fail")]);
    let mut a = Agent::start_with(&sp.0, &["--allow-edit", "--no-history"]);
    for (tool, args, why) in [
        ("propose_change", json!({ "file": "constraints/orders.yaml", "content": rules.replacen("severity: block", "severity: warn", 1), "reason": "r" }), "it turns the blocking guardrail OR-1 to warn (only a person makes one softer)"),
        ("propose_patch", json!({ "op": "set_kind_of", "type": "Gift", "extends": "Order", "where": { "kind": "none" }, "reason": "r" }), "it changes which rows are of the kind Gift, which the blocking guardrail OR-2 is on (only a person does)"),
    ] {
        let (text, error) = a.call(tool, args);
        let j = json_of(&text);
        assert!(!error && j["written"] == false && j["queued"].is_string(), "{}", text);
        assert_eq!(j["held"], format!("{}, so this change waits for a person", why));
    }
    assert_eq!(verdicts(), [json!("fail"), json!("fail")]);
    // a file with a mistake in it is refused with its errors: it does not wait
    let (text, _) = a.call("propose_change", json!({ "file": "constraints/orders.yaml", "content": "constraints: [", "reason": "r" }));
    let j = json_of(&text);
    assert!(j["written"] == false && j["queued"].is_null() && j["held"].is_null(), "{}", text);
    let (text, _) = a.call("propose_change", json!({ "file": "constraints/orders.yaml", "content": rules.replace("Small ones only", "Only small ones"), "reason": "r" }));
    assert_eq!(json_of(&text)["written"], true, "{}", text);
}

/// The guardrail is in `bank`, and the action it guards in `core`, which `bank` is built on: an agent's
/// change to `core` waits when a check in `bank` would stop less for it, through a word too, and when
/// `core` is a link to a folder kept elsewhere.
#[test]
fn an_agent_can_not_weaken_a_guardrail_from_the_space_it_is_built_on() {
    let entity = |n: &str| format!("entity: {}\ndescription: One.\nproperties:\n  id: {{ type: string, key: true }}\n  balance: {{ type: number, description: Money. }}\ninstances:\n  - {{ id: X-1, balance: 50 }}\n", n);
    let close = "action: close_account\ndescription: Close it.\ninputs: { account: Account }\n";
    for linked in [false, true] {
        if linked && !cfg!(unix) {
            continue;
        }
        let sp = Space::new("base", &[
            ("spaces/core/ontology.yaml", "name: core\nformat: 5\n"),
            ("spaces/core/types/account.yaml", &entity("Account")),
            ("spaces/core/types/customer.yaml", &entity("Customer")),
            ("spaces/core/glossary.yaml", "terms:\n  - { term: wallet, means: Account }\n"),
            ("spaces/core/actions/close.yaml", close),
            ("spaces/bank/ontology.yaml", "name: bank\nformat: 5\nuses: [{ space: core }]\n"),
            ("spaces/bank/constraints/a.yaml", "constraints:\n  - { id: AC-1, name: Empty first, applies_to: wallet, rule: balance == 0.0, severity: block, rationale: r }\n  - { id: AC-2, name: Never, applies_to: close_account, rule: account.balance < 0.0, severity: block, rationale: r }\n"),
        ]);
        let spaces = sp.0.join("spaces");
        #[cfg(unix)]
        if linked {
            fs::create_dir_all(sp.0.join("elsewhere")).unwrap();
            fs::rename(spaces.join("core"), sp.0.join("elsewhere/kept")).unwrap();
            std::os::unix::fs::symlink(sp.0.join("elsewhere/kept"), spaces.join("core")).unwrap();
        }
        let answer = || cli(&spaces, &["check", "close_account", "account=X-1", "--space", "bank"])["summary"].clone();
        assert_eq!(answer(), "close_account is blocked by AC-1, AC-2.");
        let mut a = Agent::start_with(&spaces, &["--allow-edit", "--no-history"]);
        for (file, content) in [
            ("actions/close.yaml", close.replace("account: Account", "account: string")),
            ("glossary.yaml", "terms:\n  - { term: wallet, means: Customer }\n".to_string()),
            ("glossary.yaml", "terms:\n  - { term: wallet, means: Account }\n  - { term: close_account, means: Customer }\n".to_string()),
        ] {
            let (text, error) = a.call("propose_change", json!({ "space": "core", "file": file, "content": content, "reason": "r" }));
            let j = json_of(&text);
            assert!(!error && j["written"] == false, "linked {}: {}", linked, text);
            assert_eq!(j["held"], "it may make a blocking guardrail stop less in a space beside this one that is built on it (only a person does that), so this change waits for a person", "linked {}: {}", linked, content);
        }
        assert_eq!(answer(), "close_account is blocked by AC-1, AC-2.");
        // what changes nothing for `bank` is written
        let (text, _) = a.call("propose_change", json!({ "space": "core", "file": "glossary.yaml", "content": "terms:\n  - { term: wallet, means: Account }\n  - { term: client, means: Customer }\n", "reason": "r" }));
        assert_eq!(json_of(&text)["written"], true, "linked {}: {}", linked, text);
    }
}

#[test]
fn set_approvals_and_set_callers_write_what_a_person_accepts() {
    let sp = editable("write");
    let mut a = Agent::start_with(&sp.0, &["--no-history"]);
    let text = a.tool("propose_patch", json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "when": "amount < 100", "by": "nobody" }, { "by": ["Owner", "Finance"] }], "reason": "r" }));
    let id = json_of(&text)["queued"].as_str().unwrap_or_else(|| panic!("{}", text)).to_string();
    let p: Json = serde_json::from_str(&sp.read(&format!(".lorefile/proposals/{}.json", id))).unwrap();
    let file = p["files"].as_array().and_then(|f| f.iter().find(|x| x["file"] == "actions/refund.yaml")).map(|x| x["content"].as_str().unwrap_or("").to_string()).unwrap_or_else(|| p.to_string());
    assert!(file.contains("# who says yes"), "the file's comment is kept: {}", file);
    assert!(file.contains("approvals: [{ when: amount < 100, by: nobody }, { by: [Owner, Finance] }]"), "{}", file);
    // set_callers on a function writes its list on one line
    let text = a.tool("propose_patch", json!({ "op": "set_callers", "function": "issue_refund", "may_be_called_by": ["billing-agent", "support-agent"], "reason": "r" }));
    assert!(json_of(&text)["queued"].is_string(), "{}", text);
    // refusals in words
    let (t, e) = a.call("propose_patch", json!({ "op": "set_callers", "action": "refund_order", "may_be_called_by": ["nobody", "support-agent"] }));
    assert!(e && t.contains("`nobody` stands alone"), "{}", t);
    let (t, e) = a.call("propose_patch", json!({ "op": "set_callers", "action": "refund_order", "may_be_called_by": ["ops@shop.example"] }));
    assert!(e && t.contains("is an address"), "{}", t);
    let (t, e) = a.call("propose_patch", json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "when": "ordr.total > 5", "by": "Owner" }] }));
    assert!(e && t.contains("reads `ordr.total`; its inputs are order, amount"), "{}", t);
    let (t, e) = a.call("propose_patch", json!({ "op": "set_approvals", "action": "refund_order", "approvals": [{ "by": ["nobody", "Owner"] }] }));
    assert!(e && t.contains("`nobody` stands alone"), "{}", t);
}

#[test]
fn set_approval_is_refused_over_three_entries_and_writes_one_entry_otherwise() {
    let sp = editable("m4");
    let mut a = Agent::start_with(&sp.0, &["--no-history"]);
    let (t, e) = a.call("propose_patch", json!({ "op": "set_approval", "action": "refund_order", "requires_approval_from": "Store manager", "reason": "r" }));
    assert!(e, "{}", t);
    assert!(t.contains("refund_order has 3 approval entries. Send the whole list with set_approvals."), "{}", t);
    // over one entry with no `when` it writes one entry, and empty takes it out
    fs::write(sp.0.join("actions/refund.yaml"), "action: refund_order\ndescription: Return money.\ninputs:\n  order: Order\napprovals:\n  - by: Owner\n").unwrap();
    let mut a = Agent::start_with(&sp.0, &["--no-history"]);
    let text = a.tool("propose_patch", json!({ "op": "set_approval", "action": "refund_order", "requires_approval_from": "Store manager", "reason": "r" }));
    assert!(json_of(&text)["queued"].is_string(), "a change of approver waits: {}", text);
    let text = a.tool("propose_patch", json!({ "op": "set_approval", "action": "refund_order", "requires_approval_from": "", "reason": "r" }));
    assert!(json_of(&text)["queued"].is_string(), "{}", text);
    // add_action's one-line field writes one entry
    let mut a = Agent::start_with(&sp.0, &["--allow-edit", "--no-history"]);
    let text = a.tool("propose_patch", json!({ "op": "add_action", "action": "void_order", "description": "Void it.", "inputs": { "order": "Order" }, "approval": "Store manager", "reason": "r" }));
    assert_eq!(json_of(&text)["written"], true, "{}", text);
    assert_eq!(cli(&sp.0, &["describe", "void_order"])["approvals"], json!([{ "by": "Store manager", "words": "Store manager otherwise" }]));
    let (t, e) = a.call("propose_patch", json!({ "op": "add_action", "action": "void_again", "inputs": { "order": "Order" }, "approval": "Owner", "approvals": [{ "by": "Owner" }] }));
    assert!(e && t.contains("not both"), "{}", t);
}

// ---------------------------------------------------------------------------------------------
// People, sheets, exports
// ---------------------------------------------------------------------------------------------

#[test]
fn people_count_by_names_exactly_and_a_sentence_the_old_way() {
    let deal = "action: approve_deal\ndescription: Approve a deal.\ninputs:\n  deal: Deal\napprovals:\n  - when: deal.value > 250000\n    by: [Deal Desk, VP Sales for EMEA]\n  - by: Sales manager\n";
    let old = "action: reopen_deal\ndescription: Reopen a deal.\ninputs:\n  deal: Deal\napprovals:\n  - by: Sales manager; the VP Sales for strategic accounts\n";
    let sp = Space::new("people", &[("ontology.yaml", "name: sales\nformat: 5\n"), ("types/deal.yaml", "entity: Deal\ndescription: A deal.\nproperties:\n  deal_id: { type: string, key: true }\n  value: { type: number }\n"), ("actions/approve.yaml", deal), ("actions/reopen.yaml", old)]);
    let mut a = Agent::start(&sp.0);
    // the actions `list` names, one line each: "- approve_deal(deal: Deal): …"
    let list = |who: &str, a: &mut Agent| -> Vec<String> {
        let t = a.tool("list", json!({ "kind": "action", "approver": who }));
        t.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.split('(').next().unwrap_or("").to_string()).collect()
    };
    // a name in `by` is taken exactly as written, "VP Sales for EMEA" whole
    assert_eq!(list("vp sales for emea", &mut a), vec!["approve_deal"]);
    assert_eq!(list("deal desk", &mut a), vec!["approve_deal"]);
    // a sentence moved from format 4 is read the old way: "the VP Sales for strategic accounts" is the VP Sales
    let mut both = list("sales manager", &mut a);
    both.sort();
    assert_eq!(both, vec!["approve_deal", "reopen_deal"]);
    assert_eq!(list("vp sales", &mut a).len(), 2);
}

#[test]
fn the_sheets_approvals_column_reads_one_entry_per_line_and_the_old_column_still_reads() {
    let s = Space::new("sheets", &[]);
    let sheets = s.0.join("sheets");
    let ok = bin().args(["import", "--template", "sheets", "--into", sheets.to_str().unwrap()]).output().unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let actions = fs::read_to_string(sheets.join("actions.csv")).unwrap();
    let head = actions.lines().next().unwrap().to_string();
    assert!(head.split(',').any(|c| c == "approvals"), "{}", head);
    let cols: Vec<&str> = head.split(',').collect();
    let row = |approvals: &str| -> String {
        cols.iter().map(|c| match *c { "name" => "close_gate".to_string(), "description" => "Close a gate for boarding.".to_string(), "inputs" => "gate: Gate".to_string(), "approvals" | "approval" => format!("\"{}\"", approvals), _ => String::new() }).collect::<Vec<_>>().join(",")
    };
    let mut lines: Vec<String> = actions.lines().map(str::to_string).collect();
    lines.truncate(1);
    lines.push(row("gate.code == \"\"A1\"\" => Duty manager\n[Duty manager, Station lead]"));
    fs::write(sheets.join("actions.csv"), lines.join("\n") + "\n").unwrap();
    let into = s.0.join("space");
    let out = bin().args(["import", "--from-sheets", sheets.to_str().unwrap(), "--into", into.to_str().unwrap(), "--by", "Priya"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let d = cli(&into, &["describe", "close_gate"]);
    assert_eq!(d["approvals"], json!([{ "when": "gate.code == \"A1\"", "by": "Duty manager", "words": "Duty manager when gate.code == \"A1\"" }, { "by": ["Duty manager", "Station lead"], "words": "Duty manager and Station lead otherwise" }]), "{}", d);
    // the old one-line column, by its old name
    let s2 = Space::new("sheets-old", &[]);
    let sheets2 = s2.0.join("sheets");
    assert!(bin().args(["import", "--template", "sheets", "--into", sheets2.to_str().unwrap()]).output().unwrap().status.success());
    let old = fs::read_to_string(sheets2.join("actions.csv")).unwrap().replacen(",approvals,", ",approval,", 1);
    fs::write(sheets2.join("actions.csv"), old).unwrap();
    let into2 = s2.0.join("space");
    let out = bin().args(["import", "--from-sheets", sheets2.to_str().unwrap(), "--into", into2.to_str().unwrap(), "--by", "Priya"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(cli(&into2, &["describe", "close_gate"])["requires_approval_from"], "Duty manager");
}

#[test]
fn both_exports_carry_approvals_and_callers() {
    let sp = editable("exports");
    let ossie = sp.0.join("out-ossie");
    let out = bin().args(["export", "--ossie", "--no-examples", "--dir"]).arg(&sp.0).arg("--out").arg(&ossie).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut all = String::new();
    for e in fs::read_dir(&ossie).unwrap() {
        all.push_str(&fs::read_to_string(e.unwrap().path()).unwrap_or_default());
    }
    assert!(all.contains("approvals") && all.contains("amount <= 500") && all.contains("support-agent") && all.contains("billing-agent"), "{}", all);
    // the Turtle export needs the `rdf` feature (tests/README.md)
    if cfg!(feature = "rdf") {
        let ttl = sp.0.join("out.ttl");
        let out = bin().args(["export", "--rdf", "--no-examples", "--dir"]).arg(&sp.0).arg("--out").arg(&ttl).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let t = fs::read_to_string(&ttl).unwrap();
        assert!(t.contains("approvals") && t.contains("amount <= 500") && t.contains("support-agent") && t.contains("billing-agent"), "{}", t);
        assert!(!t.contains("sh:property") || !t.contains("approvals\" ;"), "no SHACL shape for approvals");
    }
}
