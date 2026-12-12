//! Rule functions an app gives (#114): a guardrail reads `app("name", …)`, a function the app
//! running Lorefile gives by name. With the function given, the check passes or blocks as it says;
//! without it, or when it fails, panics or is slow, the guardrail is unknown and never passes, and
//! `validate` warns once (W170). `app` is a normal part of format 5 from 0.4.11 (the maintainer's
//! decision), so the format guard allows that one line in `stability/format-5.txt` and nothing else.

use lorefile::{Inputs, Space, Verdict};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A scratch folder of its own, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-app-fn-{}-{}-{}", name, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A shop whose refund is guarded by `rule`, with two orders written in: O-1 and O-2.
fn shop(name: &str, rule: &str) -> Scratch {
    let s = Scratch::new(name);
    let files = [
        ("ontology.yaml", "name: shop\nformat: 5\n".to_string()),
        ("types/order.yaml", "entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\ninstances:\n  - { order_id: O-1 }\n  - { order_id: O-2 }\n".to_string()),
        ("actions/refund.yaml", "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n".to_string()),
        (
            "constraints/refunds.yaml",
            format!("constraints:\n  - id: RF-010\n    name: No refund on a risky order\n    applies_to: refund\n    rule: '{}'\n    severity: block\n    rationale: The fraud model says this order is likely fraud.\n", rule.replace('\'', "''")),
        ),
    ];
    for (rel, text) in files {
        let p = s.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    s
}

const RISKY: &str = r#"app("fraud_score", order.order_id) <= 80"#;

/// The app's own model: O-1 is likely fraud, every other order isn't.
fn fraud_score(args: &[Json]) -> Result<Json, String> {
    match args.first().and_then(|a| a.as_str()) {
        Some("O-1") => Ok(json!(95)),
        Some(_) => Ok(json!(10)),
        None => Err("no order number".into()),
    }
}

fn order(key: &str) -> Inputs {
    Inputs::new().set("order", json!({ "order_id": key }))
}

fn w170(space: &Space) -> Vec<String> {
    space.validate().diagnostics().iter().filter(|d| d.code == "W170").map(|d| d.message.clone()).collect()
}

#[test]
fn a_guardrail_reading_an_app_function_passes_and_blocks_as_it_says() {
    let s = shop("given", RISKY);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let space = Space::load(&s.0).unwrap().function("fraud_score", move |args| {
        seen.fetch_add(1, Ordering::SeqCst);
        fraud_score(args)
    });
    let risky = space.check("refund", &order("O-1")).unwrap();
    assert_eq!(risky.verdict, Verdict::Fail, "{}", risky.summary);
    let r = risky.results.iter().find(|r| r.id == "RF-010").unwrap();
    assert!(!r.passed && r.error.is_none(), "{:?}", r);
    let fine = space.check("refund", &order("O-2")).unwrap();
    assert_eq!(fine.verdict, Verdict::Pass, "{}", fine.summary);
    assert_eq!(calls.load(Ordering::SeqCst), 2, "one call per check");
    // a clone made after keeps it; `include_private` too
    assert_eq!(space.include_private().check("refund", &order("O-1")).unwrap().verdict, Verdict::Fail);
    // given, the name is known: no W170
    assert!(w170(&space).is_empty(), "{:?}", w170(&space));
    // the value comes back as the rule reads it: a list, text, a map
    let s = shop("values", r#"app("lines", order.order_id).size() == 2 && app("echo", {"k": order.order_id}).k == order.order_id"#);
    let space = Space::load(&s.0).unwrap().function("lines", |_| Ok(json!(["a", "b"]))).function("echo", |args| Ok(args[0].clone()));
    assert_eq!(space.check("refund", &order("O-2")).unwrap().verdict, Verdict::Pass);
}

#[test]
fn without_the_function_the_guardrail_is_unknown_names_it_and_validate_warns_once() {
    // called twice in one rule: one warning
    let s = shop("missing", r#"app("fraud_score", order.order_id) <= 80 && app("fraud_score", order.order_id) >= 0"#);
    let space = Space::load(&s.0).unwrap();
    let c = space.check("refund", &order("O-1")).unwrap();
    assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
    let r = c.results.iter().find(|r| r.id == "RF-010").unwrap();
    assert!(!r.passed && r.error.as_deref().unwrap_or("").contains("`fraud_score` is a function the app running Lorefile gives"), "{:?}", r);
    assert!(c.summary.contains("RF-010 could not be evaluated") && c.summary.contains("fraud_score"), "the summary names the function: {}", c.summary);
    let w = w170(&space);
    assert!(w.len() == 1 && w[0].contains("rule RF-010 calls app(\"fraud_score\", …)"), "{:?}", w);
    assert!(space.validate().errors().next().is_none(), "a warning, not an error");
    // another name given is not this one
    let other = space.function("credit_check", |_| Ok(json!(true)));
    assert_eq!(other.check("refund", &order("O-1")).unwrap().verdict, Verdict::Unknown);
    assert_eq!(w170(&other).len(), 1);
    // a name not in quotes: unknown, and W170 says how to write it
    let s = shop("no-name", "app(order.order_id) <= 80");
    let space = Space::load(&s.0).unwrap().function("fraud_score", fraud_score);
    assert_eq!(space.check("refund", &order("O-1")).unwrap().verdict, Verdict::Unknown);
    assert!(w170(&space).iter().any(|m| m.contains("without the function's name in quotes")), "{:?}", w170(&space));
    // `app` is a rule function this copy knows: no W104
    assert!(!space.validate().diagnostics().iter().any(|d| d.code == "W104"), "{:?}", space.validate().diagnostics());
}

#[test]
fn a_failing_panicking_or_slow_function_is_unknown_and_never_a_pass() {
    let s = shop("fails", RISKY);
    let base = Space::load(&s.0).unwrap();
    let unknown = |space: &Space, words: &str| {
        let c = space.check("refund", &order("O-2")).unwrap();
        assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
        let r = c.results.iter().find(|r| r.id == "RF-010").unwrap();
        assert!(!r.passed && r.error.as_deref().unwrap_or("").contains(words), "{:?}", r);
    };
    // it says it can't: the app's sentence
    unknown(&base.function("fraud_score", |_| Err("the model is down".into())), "the app's function `fraud_score` gave no value: the model is down");
    // it panics: contained on its own thread; this thread and the next check go on
    unknown(&base.function("fraud_score", |_| panic!("index out of range")), "the app's function `fraud_score` failed (index out of range)");
    assert_eq!(base.function("fraud_score", fraud_score).check("refund", &order("O-1")).unwrap().verdict, Verdict::Fail);
    // it is slow: given up after 2 seconds
    let started = std::time::Instant::now();
    unknown(
        &base.function("fraud_score", |_| {
            std::thread::sleep(std::time::Duration::from_secs(4));
            Ok(json!(10))
        }),
        "took longer than 2 s",
    );
    assert!(started.elapsed() < std::time::Duration::from_millis(3500), "{:?}", started.elapsed());
    // CEL's `||` would let the rest of the rule decide without the failed call: never a pass
    let s = shop("or", r#"app("fraud_score", order.order_id) <= 80 || order.order_id == "O-2""#);
    let space = Space::load(&s.0).unwrap();
    let c = space.check("refund", &order("O-2")).unwrap();
    assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
    let failing = space.function("fraud_score", |_| Err("the model is down".into()));
    assert_eq!(failing.check("refund", &order("O-2")).unwrap().verdict, Verdict::Unknown);
    // and with the function working, the rule reads as written
    assert_eq!(space.function("fraud_score", fraud_score).check("refund", &order("O-2")).unwrap().verdict, Verdict::Pass);
}

/// The program is given no app function: `lorefile check` answers unknown for the guardrail, and
/// `lorefile validate` warns.
#[cfg(feature = "cli")]
#[test]
fn the_program_answers_unknown_and_warns() {
    let s = shop("cli", RISKY);
    let run = |args: &[&str]| -> Json {
        let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).arg("--json").args(args).arg("--no-examples").arg("--dir").arg(&s.0).output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let c = run(&["check", "refund", "order=O-1"]);
    assert_eq!(c["verdict"], "unknown", "{}", c);
    let v = run(&["validate"]);
    let w: Vec<&Json> = v["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "W170").collect();
    assert_eq!(w.len(), 1, "{}", v);
}

// ---------------- the format guard allows the one line ----------------

/// `ALLOWED_5` as scripts/format-guard.sh sets it.
fn allowed_line() -> String {
    let script = fs::read_to_string(root().join("scripts/format-guard.sh")).unwrap();
    let l = script.lines().find(|l| l.starts_with("ALLOWED_5=")).expect("format-guard.sh sets ALLOWED_5");
    l.strip_prefix("ALLOWED_5='").and_then(|r| r.strip_suffix('\'')).unwrap_or_else(|| panic!("ALLOWED_5 is one quoted line: {}", l)).to_string()
}

fn has_git() -> bool {
    Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// The allowed line is the one `stability/format-5.txt` has for `app`, there once, and the list is
/// format 5's first frozen copy (f02fedc, the v0.4.0 commit) plus that line, when the history is here.
#[test]
fn the_allowed_line_is_the_one_the_list_adds_for_app() {
    let line = allowed_line();
    assert!(line.starts_with("rule fn app ") && line.contains("format 5, from 0.4.11"), "{}", line);
    let list = fs::read_to_string(root().join("stability/format-5.txt")).unwrap();
    assert_eq!(list.lines().filter(|l| *l == line).count(), 1, "stability/format-5.txt has the line once");
    assert!(!list.lines().any(|l| l.starts_with("rule fn app ") && l != line), "one app line");
    if !has_git() {
        return;
    }
    let first = Command::new("git").arg("-C").arg(root()).args(["show", "f02fedcec0fca6bee1d8c0f5156e4cdee598d018:stability/format-5.txt"]).output().unwrap();
    if !first.status.success() {
        // a clone without that history (CI's test jobs are shallow): the guard's own job checks it
        return;
    }
    let without: String = list.lines().filter(|l| *l != line).map(|l| format!("{}\n", l)).collect();
    assert_eq!(without, String::from_utf8_lossy(&first.stdout), "stability/format-5.txt is its first frozen copy plus the one line");
}

/// A scratch git repository for scripts/format-guard.sh (as tests/format_guard.rs's `GuardRepo`):
/// its own folder, `git -C`, and the guard told not to fetch.
struct GuardRepo(Scratch);

impl GuardRepo {
    fn new(name: &str) -> GuardRepo {
        let r = GuardRepo(Scratch::new(name));
        r.git(&["init", "-q"]);
        r.git(&["checkout", "-q", "-b", "main"]);
        r
    }

    fn git(&self, args: &[&str]) -> String {
        let o = Command::new("git").arg("-C").arg(&self.0 .0).args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "tag.gpgSign=false", "-c", "commit.gpgSign=false"]).args(args).output().unwrap();
        assert!(o.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn commit(&self, files: &[(&str, &str)], message: &str) -> String {
        for (rel, text) in files {
            let p = self.0 .0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// The guard on the working folder, with `frozen` as FROZEN and the tags and `main` already here.
    fn guard(&self, frozen: &str) -> (bool, String) {
        let o = Command::new("sh").arg(root().join("scripts/format-guard.sh")).current_dir(&self.0 .0).env("FORMAT_GUARD_NO_FETCH", "1").env("FORMAT_GUARD_FROZEN", frozen).env("FORMAT_GUARD_MAIN", "refs/heads/main").output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }

    /// Write files into the working folder, uncommitted, as a pull request's checkout has them.
    fn write(&self, rel: &str, text: &str) {
        fs::write(self.0 .0.join(rel), text).unwrap();
    }
}

#[test]
fn the_guard_allows_the_app_line_in_format_5_and_still_refuses_any_other_change() {
    if !has_git() {
        return;
    }
    let line = allowed_line();
    let four = "action.name  text\n";
    let five = "entity.name  text\nrule fn accepted  Lorefile's own (format 4)\nrule fn all  the rule language's (CEL)\n";
    let r = GuardRepo::new("guard");
    let first = r.commit(&[("stability/format-4.txt", four), ("stability/format-5.txt", five)], "the first frozen copies");
    let frozen = format!("4:{} 5:{}", first, first);
    r.git(&["tag", "-a", "v0.4.10", "-m", "0.4.10"]);
    r.commit(&[("README.md", "after the release\n")], "later");
    assert!(r.guard(&frozen).0, "{}", r.guard(&frozen).1);
    // the line, in its sorted place: compared with the first frozen copy and with v0.4.10, it passes
    let with = |extra: &[&str]| -> String {
        let mut lines: Vec<String> = five.lines().map(String::from).collect();
        lines.extend(extra.iter().map(|l| l.to_string()));
        lines.sort();
        lines.iter().map(|l| format!("{}\n", l)).collect()
    };
    r.write("stability/format-5.txt", &with(&[&line]));
    let (passed, said) = r.guard(&frozen);
    assert!(passed && said.contains("format-5.txt is as first frozen") && said.contains("plus the one line #114 allows") && said.contains("as released in v0.4.10"), "{}", said);
    // committed, the same
    r.git(&["commit", "-qam", "the app line"]);
    assert!(r.guard(&frozen).0, "{}", r.guard(&frozen).1);
    // anything else, beside it or in its place, fails
    let other = "rule fn score  a function the app running Lorefile gives, by name (format 5, from 0.4.11)";
    let near = line.replace("0.4.11", "0.4.12");
    for (what, text) in [
        ("the line and another", with(&[&line, other])),
        ("the line twice", with(&[&line, &line])),
        ("another line alone", with(&[other])),
        ("the line, changed", with(&[&near])),
        ("the line, and a line gone", with(&[&line]).replacen("rule fn all  the rule language's (CEL)\n", "", 1)),
        ("the line, and a line changed", with(&[&line]).replacen("entity.name  text", "entity.name  list of text", 1)),
        ("the line with a space after it", with(&[&format!("{} ", line)])),
    ] {
        r.write("stability/format-5.txt", &text);
        let (passed, said) = r.guard(&frozen);
        assert!(!passed && said.contains("differs from"), "{}: {}", what, said);
    }
    // the line in another list fails: only format-5.txt may have it
    r.write("stability/format-5.txt", &with(&[&line]));
    r.write("stability/format-4.txt", &format!("{}{}\n", four, line));
    let (passed, said) = r.guard(&frozen);
    assert!(!passed && said.contains("format-4.txt differs from"), "{}", said);
    r.write("stability/format-4.txt", four);
    assert!(r.guard(&frozen).0, "{}", r.guard(&frozen).1);
    // once a release has it, taking it out again fails against that release
    r.git(&["tag", "-a", "v0.4.11", "-m", "0.4.11"]);
    r.commit(&[("README.md", "after 0.4.11\n")], "later still");
    assert!(r.guard(&frozen).0, "{}", r.guard(&frozen).1);
    r.write("stability/format-5.txt", five);
    let (passed, said) = r.guard(&frozen);
    assert!(!passed && said.contains("differs from the one released in v0.4.11"), "{}", said);
}

// ---------------- a server an app starts: its MCP and its page ----------------

#[cfg(feature = "serve")]
mod server {
    use super::*;
    use lorefile::{ServeOptions, Server};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    const LOGIN: &str = "app-functions-login-token-0123456789abcdefghij";
    const AGENT: &str = "app-functions-agent-token-0123456789abcdefghij";

    /// One HTTP/1.1 request; the status and the body (a chunked body put back together).
    fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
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
        let mut rest = bytes[at..].to_vec();
        if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            let (mut out, mut left) = (Vec::new(), &rest[..]);
            while let Some(i) = left.windows(2).position(|w| w == b"\r\n") {
                let n = usize::from_str_radix(String::from_utf8_lossy(&left[..i]).trim(), 16).unwrap_or(0);
                let after = &left[i + 2..];
                if n == 0 || after.len() < n {
                    break;
                }
                out.extend_from_slice(&after[..n]);
                left = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
            }
            rest = out;
        }
        let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        (status, head, String::from_utf8_lossy(&rest).into_owned())
    }

    /// MCP `validate` over `/mcp` with the agent token: the check's answer.
    fn mcp_check(addr: SocketAddr, key: &str) -> Json {
        let msg = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "validate", "arguments": { "action": "refund", "inputs": { "order": key } } } });
        let (status, _, body) = http(addr, "POST", "/mcp", &[("Authorization", &format!("Bearer {}", AGENT)), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &msg.to_string());
        assert_eq!(status, 200, "{}", body);
        let reply: Json = serde_json::from_str(&body).unwrap_or_else(|_| panic!("{}", body));
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap_or("")).unwrap_or_else(|_| panic!("{}", reply))
    }

    /// The page's check, signed in with its cookie: the check's answer.
    fn page_check(server: &Server, key: &str) -> Json {
        let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
        let (status, head, _) = http(server.addr(), "GET", &path, &[], "");
        assert_eq!(status, 303, "{}", head);
        let cookie = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.trim().split(';').next().unwrap().to_string())).unwrap();
        let ask = json!({ "action": "refund", "inputs": { "order": key } });
        let (status, _, body) = http(server.addr(), "POST", "/api/check", &[("Cookie", &cookie), ("X-Lorefile", "page"), ("Content-Type", "application/json")], &ask.to_string());
        assert_eq!(status, 200, "{}", body);
        let answer: Json = serde_json::from_str(&body).unwrap_or_else(|_| panic!("{}", body));
        serde_json::from_str(answer["content"][0]["text"].as_str().unwrap_or("")).unwrap_or_else(|_| panic!("{}", answer))
    }

    #[test]
    fn a_server_given_the_function_passes_and_blocks_on_mcp_and_the_page() {
        let s = shop("server", RISKY);
        let server = Server::start(&s.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).function("fraud_score", fraud_score)).unwrap();
        assert_eq!(mcp_check(server.addr(), "O-1")["verdict"], "fail");
        assert_eq!(mcp_check(server.addr(), "O-2")["verdict"], "pass");
        assert_eq!(page_check(&server, "O-1")["verdict"], "fail");
        assert_eq!(page_check(&server, "O-2")["verdict"], "pass");
        // the function is the server's, never the thread's after the request: the library's own check has none
        assert_eq!(Space::load(&s.0).unwrap().check("refund", &order("O-2")).unwrap().verdict, Verdict::Unknown);
        server.stop().unwrap();
    }

    #[test]
    fn a_server_without_it_answers_unknown_and_names_the_function() {
        let s = shop("server-none", RISKY);
        let server = Server::start(&s.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).function("credit_check", |_| Ok(json!(true)))).unwrap();
        for c in [mcp_check(server.addr(), "O-2"), page_check(&server, "O-2")] {
            assert_eq!(c["verdict"], "unknown", "{}", c);
            assert!(c["summary"].as_str().unwrap_or("").contains("reads app(\"fraud_score\"), which this copy of Lorefile wasn't given. The app that runs Lorefile must give it"), "{}", c);
            assert!(c["results"][0]["error"].as_str().unwrap_or("").contains("`fraud_score` is a function the app running Lorefile gives"), "{}", c);
        }
        // a failing one: unknown with its sentence
        server.stop().unwrap();
        let server = Server::start(&s.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).function("fraud_score", |_| Err("the model is down".into()))).unwrap();
        let c = mcp_check(server.addr(), "O-2");
        assert!(c["verdict"] == "unknown" && c["summary"].as_str().unwrap_or("").contains("the model is down"), "{}", c);
        server.stop().unwrap();
    }
}

/// What an unknown answer says to do (ontology review): a function the app wasn't given is the app's to
/// give, not data to fetch, so the answer says so and no longer tells the agent to fetch rows.
#[test]
fn an_answer_unknown_for_a_missing_function_says_the_app_must_give_it() {
    let s = shop("words", RISKY);
    let c = Space::load(&s.0).unwrap().check("refund", &order("O-1")).unwrap();
    assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
    assert!(c.summary.contains("RF-010 could not be evaluated, as it reads app(\"fraud_score\"), which this copy of Lorefile wasn't given. The app that runs Lorefile must give it; fetching data won't help."), "{}", c.summary);
    assert!(!c.summary.contains("Fetch the missing rows"), "{}", c.summary);
    // a function that is given and fails: the app's to put right, still not the data's
    let c = Space::load(&s.0).unwrap().function("fraud_score", |_| Err("the model is down".into())).check("refund", &order("O-1")).unwrap();
    assert!(c.summary.contains("the model is down") && c.summary.contains("is the app's to put right, not the data's") && !c.summary.contains("Fetch the missing rows"), "{}", c.summary);
}

/// W170 for an approval's or a step's `when` that calls `app(…)` (ontology review): before, it validated
/// with no warning, and the check then said the approver could not be worked out, with "pass the fields".
#[test]
fn an_approval_or_a_step_calling_an_app_function_is_warned_about_and_said_plainly() {
    let s = shop("approval", "order.order_id != \"\"");
    fs::create_dir_all(s.0.join("functions")).unwrap();
    for (name, how) in [("refund_card", "back to the card"), ("refund_cash", "in cash")] {
        fs::write(s.0.join(format!("functions/{}.yaml", name)), format!("function: {}\ndescription: Pays the refund {}.\ninputs: {{ order: Order }}\nruns: {{ kind: manual }}\n", name, how)).unwrap();
    }
    fs::write(
        s.0.join("actions/refund.yaml"),
        "action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\napprovals:\n  - when: 'app(\"risk_band\", order.order_id) == \"low\"'\n    by: nobody\n  - by: Store manager\ndoes:\n  - { when: 'app(\"route\", order.order_id) == \"card\"', function: refund_card }\n  - { function: refund_cash }\n",
    )
    .unwrap();
    let space = Space::load(&s.0).unwrap();
    let w = w170(&space);
    assert!(w.iter().any(|m| m.contains("action refund's approval entry 1 of 2 has a `when` that calls app(\"risk_band\", …)") && m.contains("can't work out who approves it")), "{:?}", w);
    assert!(w.iter().any(|m| m.contains("action refund's step 1 (`refund_card`) has a `when` that calls app(\"route\", …)") && m.contains("can't work out which function it calls")), "{:?}", w);
    assert_eq!(w.len(), 2, "{:?}", w);
    // the check says what is missing, and not to pass fields
    let c = space.check("refund", &order("O-2")).unwrap();
    assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
    assert!(c.summary.contains("refund's approver could not be worked out: entry 1 of 2 (`app(\"risk_band\", order.order_id) == \"low\"`) reads app(\"risk_band\"), which this copy of Lorefile wasn't given. The app that runs Lorefile must give it; fetching data won't help."), "{}", c.summary);
    assert!(!c.summary.contains("Pass the fields it reads inline"), "{}", c.summary);
    // given both functions: no W170, and the low-risk order needs nobody's yes
    let given = space.function("risk_band", |_| Ok(json!("low"))).function("route", |_| Ok(json!("card")));
    assert!(w170(&given).is_empty(), "{:?}", w170(&given));
    let c = given.check("refund", &order("O-2")).unwrap();
    assert_eq!(c.verdict, Verdict::Pass, "{}", c.summary);
}

/// One failed call stops the check's other `app(…)` calls (engineer review): two guardrails reading a
/// function that hangs wait for it once, not once each, and both are unknown, never a pass.
#[test]
fn a_function_that_hangs_is_waited_for_once_a_check() {
    let s = shop("twice", RISKY);
    fs::write(s.0.join("constraints/more.yaml"), "constraints:\n  - id: RF-011\n    name: Not too risky either\n    applies_to: refund\n    rule: 'app(\"fraud_score\", order.order_id) <= 90'\n    severity: block\n    rationale: The fraud model again.\n").unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let n = calls.clone();
    let space = Space::load(&s.0).unwrap().function("fraud_score", move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_secs(4));
        Ok(json!(10))
    });
    let began = std::time::Instant::now();
    let c = space.check("refund", &order("O-2")).unwrap();
    assert_eq!(c.verdict, Verdict::Unknown, "{}", c.summary);
    assert!(began.elapsed() < std::time::Duration::from_millis(3500), "{:?}", began.elapsed());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(c.results.iter().any(|r| r.error.as_deref().unwrap_or("").contains("not called again in this check after `fraud_score` failed")), "{:?}", c.results);
}
