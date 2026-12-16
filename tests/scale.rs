//! The readiness budgets (specs/2026-11-28-readiness-build-spec.md, Part 2) as tests, on
//! synthetic spaces of 500, 2,000 and 5,000 entities in the shape of its Part 1, and one in the
//! airport example's planned shape (about 1,100 entities, specs/2026-11-28-airport-example.md).
//! Release builds only, and one at a time, so timings don't disturb each other:
//!
//!     cargo test --release --test scale -- --ignored --test-threads=1
//!
//! Each size is generated, served and measured once, by the first of its tests that runs; every
//! budget is then its own test, so a failure names the budget that was missed. The numbers are
//! printed (`--nocapture`) and written to `target/tmp/scale-<size>.json`.
//!
//! * `LOREFILE_BIN=<path>` measures another build of `lorefile` (an older release, say).
//! * `LOREFILE_BUDGET_FACTOR=2` doubles every time budget, for a machine about half as fast as
//!   the M2 Max the budgets were set on. Sizes in bytes are never scaled.
//!
//! A step that runs far past its budget is stopped (20 times the budget, at least a minute) and
//! counts as missed; what came after it on the same server is then not measured. Every number
//! is one run, except `validate`: the faster of two.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/synth.rs"]
mod synth;

use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Sizes and budgets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Size {
    A500,
    Ap1100,
    A2000,
    A5000,
}

impl Size {
    fn port(self) -> u16 {
        match self {
            Size::A500 => 7510,
            Size::Ap1100 => 7520,
            Size::A2000 => 7530,
            Size::A5000 => 7540,
        }
    }
    fn make(self) -> synth::Made {
        match self {
            Size::A500 => synth::readiness(500, 7),
            Size::A2000 => synth::readiness(2000, 7),
            Size::A5000 => synth::readiness(5000, 7),
            Size::Ap1100 => synth::airport(1.0, 11),
        }
    }
    /// Part 2 gives budgets at 2,000 and at 5,000; the smaller spaces meet the 2,000 ones.
    fn big(self) -> bool {
        self == Size::A5000
    }
}

/// The budgets of Part 2, in seconds (and bytes where it says so).
struct Budget {
    validate: f64,
    first_request: f64,
    page_first: f64,
    plane: f64,
    save: f64,
    overview: f64,
}

const PAGE_FIRST_BYTES: usize = 300 * 1024;
const MCP_CEILING: usize = 24 * 1024;
/// "A request while another is slow: does not wait": the spec's WP 3 check says under 100 ms.
const NOT_WAITING: f64 = 0.1;

fn budget(size: Size) -> Budget {
    if size.big() {
        Budget { validate: 5.0, first_request: 6.0, page_first: 0.4, plane: 1.5, save: 8.0, overview: 4.0 }
    } else {
        Budget { validate: 1.5, first_request: 2.0, page_first: 0.2, plane: 0.5, save: 3.0, overview: 2.0 }
    }
}

fn factor() -> f64 {
    std::env::var("LOREFILE_BUDGET_FACTOR").ok().and_then(|v| v.parse::<f64>().ok()).filter(|f| *f > 0.0).unwrap_or(1.0)
}

/// How long a step may run before it is stopped: far past its budget, so "missed" is clear.
fn limit(budget_secs: f64) -> Duration {
    Duration::from_secs_f64((budget_secs * factor() * 20.0).clamp(60.0, 600.0))
}

fn bin() -> PathBuf {
    std::env::var_os("LOREFILE_BIN").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_lorefile")))
}

// ---------------------------------------------------------------------------
// One measurement
// ---------------------------------------------------------------------------

/// How long a step took and how big its answer was. `secs: None` means it was stopped at its
/// limit, or never ran because an earlier step on the same server was stopped.
#[derive(Clone, Debug, Default)]
struct Took {
    secs: Option<f64>,
    bytes: usize,
    note: String,
}

impl Took {
    fn done(secs: f64, bytes: usize) -> Took {
        Took { secs: Some(secs), bytes, note: String::new() }
    }
    fn stopped(why: impl Into<String>) -> Took {
        Took { secs: None, bytes: 0, note: why.into() }
    }
    fn json(&self) -> Json {
        json!({ "s": self.secs.map(|s| (s * 1000.0).round() / 1000.0), "kb": (self.bytes as f64 / 102.4).round() / 10.0, "note": self.note })
    }
    fn words(&self) -> String {
        match self.secs {
            Some(s) => format!("{:.3} s, {:.1} KB", s, self.bytes as f64 / 1024.0),
            None => format!("not finished ({})", self.note),
        }
    }
}

#[derive(Debug, Default)]
struct Measured {
    space: String,
    validate: Took,
    validate_ok: bool,
    validate_tail: String,
    spaces_first: Took,
    summary_first: Took,
    summary_warm: Took,
    plane: Took,
    search_during_plane: Took,
    mcp_first: Took,
    mcp: BTreeMap<&'static str, Took>,
    save_term: Took,
    save_describe: Took,
    /// Each Build page (0.4.21): its list and one item, as the page asks for them.
    build_pages: BTreeMap<&'static str, Took>,
    /// The most rows one list answer held.
    build_rows: usize,
    /// A deep item's page found with `at=`, without reading the list: (kind, what went wrong).
    build_deep: Vec<String>,
}

impl Measured {
    fn json(&self) -> Json {
        let mcp: serde_json::Map<String, Json> = self.mcp.iter().map(|(k, v)| (k.to_string(), v.json())).collect();
        json!({
            "space": self.space, "binary": bin().display().to_string(), "budget_factor": factor(),
            "validate": self.validate.json(), "validate_ok": self.validate_ok, "validate_tail": self.validate_tail,
            "spaces_first": self.spaces_first.json(), "summary_first": self.summary_first.json(), "summary_warm": self.summary_warm.json(),
            "plane": self.plane.json(), "search_during_plane": self.search_during_plane.json(),
            "mcp_first": self.mcp_first.json(), "mcp": mcp,
            "save_term": self.save_term.json(), "save_describe": self.save_describe.json(),
            "build_pages": self.build_pages.iter().map(|(k, v)| (k.to_string(), v.json())).collect::<serde_json::Map<String, Json>>(), "build_rows": self.build_rows, "build_deep": self.build_deep,
        })
    }
}

static CACHE: OnceLock<Mutex<HashMap<Size, Arc<Measured>>>> = OnceLock::new();

/// The measurement of one size, made once per run. One size is measured at a time.
fn measured(size: Size) -> Arc<Measured> {
    let mut cache = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = cache.get(&size) {
        return m.clone();
    }
    let m = Arc::new(measure(size));
    cache.insert(size, m.clone());
    m
}

fn measure(size: Size) -> Measured {
    let made = size.make();
    eprintln!("{}", made.line());
    let b = budget(size);
    let mut m = Measured { space: made.line(), ..Default::default() };

    // the CLI. One run first, untimed, of `--version`: the first start of a freshly built binary
    // waits on the system's signature check, which is no part of validating. Then the faster of
    // two runs, so one slow moment of the machine does not decide the budget.
    let _ = Command::new(bin()).arg("--version").output();
    let (took, ok, tail) = run_validate(&made.dir, limit(b.validate));
    let (took, ok, tail) = match took.secs {
        Some(first) => {
            let (again, ok2, tail2) = run_validate(&made.dir, limit(b.validate));
            if again.secs.map(|s| s < first).unwrap_or(false) { (again, ok2, tail2) } else { (took, ok, tail) }
        }
        None => (took, ok, tail),
    };
    m.validate = took;
    m.validate_ok = ok;
    m.validate_tail = tail;

    // the server: the picker first, then the page's first answer, then the plane with a
    // small request sent while it works
    {
        let port = size.port();
        let srv = serve(&made.dir, port);
        let steps_ok = srv.is_some();
        let mut stop = if steps_ok { None } else { Some("the server did not start".to_string()) };
        let step = |path: &str, lim: Duration, stop: &mut Option<String>| -> Took {
            if let Some(why) = stop {
                return Took::stopped(format!("not run: {}", why));
            }
            let t = http_get(port, path, lim);
            if t.secs.is_none() {
                *stop = Some(format!("{} was stopped", path));
            }
            t
        };
        m.spaces_first = step("/api/spaces", limit(b.first_request), &mut stop);
        m.summary_first = step("/api/summary", limit(b.first_request), &mut stop);
        m.summary_warm = step("/api/summary", limit(b.page_first), &mut stop);
        if let Some(why) = &stop {
            m.plane = Took::stopped(format!("not run: {}", why));
            m.search_during_plane = Took::stopped(format!("not run: {}", why));
        } else {
            let lim = limit(b.plane);
            let plane = std::thread::spawn(move || http_get(port, "/api/plane", lim));
            std::thread::sleep(Duration::from_millis(50));
            m.search_during_plane = http_get(port, "/api/search?q=gate&limit=20", lim);
            m.plane = plane.join().unwrap_or_else(|_| Took::stopped("the request thread panicked"));
        }
        if stop.is_none() {
            build_pages(port, &mut m);
        }
        drop(srv);
    }

    // MCP over stdio: the first call of a session, then the answers Part 1 measured
    {
        let lim = limit(b.first_request);
        match Mcp::start(&made.dir, false) {
            None => m.mcp_first = Took::stopped("the MCP server did not start"),
            Some(mut mcp) => {
                m.mcp_first = mcp.tool("search", json!({ "query": "gate" }), lim).0;
                if m.mcp_first.secs.is_some() {
                    let calls: [(&'static str, &str, Json); 9] = [
                        ("summary", "summary", json!({})),
                        // 0.3.6: a word budget and a task; the review measured these growing with the square of the space
                        ("summary_task", "summary", json!({ "task": format!("change {} and every rule on it", made.hub), "max_words": 300 })),
                        ("summary_short", "summary", json!({ "max_words": 300 })),
                        ("search", "search", json!({ "query": "baggage transfer" })),
                        ("describe_hub", "describe", json!({ "name": made.hub })),
                        ("describe_typical", "describe", json!({ "name": made.typical })),
                        ("neighbors1_hub", "neighbors", json!({ "name": made.hub })),
                        ("neighbors2_hub", "neighbors", json!({ "name": made.hub, "depth": 2 })),
                        ("constraints_for_hub", "constraints_for", json!({ "name": made.hub })),
                    ];
                    for (key, tool, args) in calls {
                        let (t, _) = mcp.tool(tool, args, lim);
                        let stopped = t.secs.is_none();
                        m.mcp.insert(key, t);
                        if stopped {
                            break;
                        }
                    }
                }
            }
        }
    }

    // one small save, twice, through MCP with edits on (Part 1: add a word; describe an entity)
    {
        let lim = limit(b.save);
        match Mcp::start(&made.dir, true) {
            None => m.save_term = Took::stopped("the MCP server did not start"),
            Some(mut mcp) => {
                let first = mcp.tool("search", json!({ "query": "gate" }), limit(b.first_request)).0;
                if first.secs.is_none() {
                    m.save_term = Took::stopped("the first call (loading the space) was stopped");
                } else {
                    let (t, text) = mcp.tool("propose_patch", json!({ "op": "add_term", "term": "synthetic desk word", "means": made.typical, "description": "What the night shift calls it.", "reason": "scale test" }), lim);
                    m.save_term = written(t, &text);
                    if m.save_term.secs.is_some() {
                        let (t, text) = mcp.tool("propose_patch", json!({ "op": "set_type_description", "type": made.other, "text": "Described again by the scale test.", "reason": "scale test" }), lim);
                        m.save_describe = written(t, &text);
                    }
                }
            }
        }
    }

    let j = m.json();
    eprintln!("{} {}", made.label, serde_json::to_string(&j).unwrap_or_default());
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scale-{}.json", made.label));
    let _ = std::fs::write(&out, serde_json::to_string_pretty(&j).unwrap_or_default());
    m
}

/// A save that did not write is no save: say what came back instead.
fn written(t: Took, text: &str) -> Took {
    if t.secs.is_some() && !text.contains("written") {
        let short: String = text.chars().take(240).collect();
        return Took { note: format!("not written: {}", short), ..t };
    }
    t
}

// ---------------------------------------------------------------------------
// Processes, HTTP and MCP
// ---------------------------------------------------------------------------

fn run_validate(dir: &Path, lim: Duration) -> (Took, bool, String) {
    let t = Instant::now();
    let mut child = match Command::new(bin()).args(["validate", "--no-examples", "--dir"]).arg(dir).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return (Took::stopped(format!("could not start: {}", e)), false, String::new()),
    };
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let secs = t.elapsed().as_secs_f64();
            let text = reader.join().unwrap_or_default();
            let tail = text.trim().lines().last().unwrap_or("").to_string();
            return (Took::done(secs, text.len()), status.success(), tail);
        }
        if t.elapsed() > lim {
            let _ = child.kill();
            let _ = child.wait();
            return (Took::stopped(format!("stopped after {:.0} s", lim.as_secs_f64())), false, String::new());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(dir: &Path, port: u16) -> Option<Server> {
    let child = Command::new(bin())
        .args(["serve", "--no-examples", "--no-auth", "--host", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let srv = Server(child);
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(srv);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// Each Build page as the page opens it (0.4.21): its list, a page of at most 100 rows, then one item with
/// its detail (and `describe`, for the pages that ask it). The time is the sum of those calls; the most rows
/// one answer held is kept; and the last item of each list is found with `at=`, as a deep link finds it.
fn build_pages(port: u16, m: &mut Measured) {
    let lim = Duration::from_secs(60);
    let pages: [(&'static str, &str, &str, bool); 8] = [("sources", "source", "&sort=place", false), ("entities", "entity", "", true), ("links", "link", "", true), ("logic", "metric", "&choices=1", true), ("words", "word", "&sort=name&choices=1", false), ("guardrails", "guardrail", "", true), ("actions", "action", "", true), ("people", "", "", false)];
    let key = |k: &str, r: &Json| -> String {
        match k {
            "source" => r["connection"].as_str(),
            "link" => return format!("{}.{}", r["from"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or("")),
            "word" => r["term"].as_str(),
            "guardrail" => r["id"].as_str(),
            "action" => r["action"].as_str(),
            "metric" => r["metric"].as_str().or_else(|| r["name"].as_str()),
            _ => r["name"].as_str(),
        }
        .unwrap_or("")
        .to_string()
    };
    for (page, kind, extra, describe) in pages {
        if kind.is_empty() {
            let (t, _) = http_body(port, "/api/people", lim);
            m.build_pages.insert(page, t);
            continue;
        }
        let (list, body) = http_body(port, &format!("/api/list?kind={}{}&offset=0&limit=100", kind, extra), lim);
        let j: Json = serde_json::from_str(&body).unwrap_or(Json::Null);
        let rows = j["rows"].as_array().cloned().unwrap_or_default();
        m.build_rows = m.build_rows.max(rows.len());
        let mut secs = list.secs;
        let mut bytes = list.bytes;
        if let Some(first) = rows.first().map(|r| key(kind, r)).filter(|n| !n.is_empty()) {
            let (one, _) = http_body(port, &format!("/api/list?kind={}&name={}&detail=1", kind, enc(&first)), lim);
            secs = secs.zip(one.secs).map(|(a, b)| a + b);
            bytes += one.bytes;
            if describe {
                let (d, _) = http_body(port, &format!("/api/describe?name={}", enc(&first)), lim);
                secs = secs.zip(d.secs).map(|(a, b)| a + b);
                bytes += d.bytes;
            }
        }
        m.build_pages.insert(page, Took { secs, bytes, note: list.note });
        // the last item, found with `at=` as a deep link finds it
        let total = j["total"].as_u64().unwrap_or(0);
        if total > 100 {
            let (_, last) = http_body(port, &format!("/api/list?kind={}{}&offset={}&limit=1", kind, extra, total - 1), lim);
            let l: Json = serde_json::from_str(&last).unwrap_or(Json::Null);
            let name = l["rows"].get(0).map(|r| key(kind, r)).unwrap_or_default();
            let (_, at) = http_body(port, &format!("/api/list?kind={}{}&count=1&at={}", kind, extra, enc(&name)), lim);
            let a: Json = serde_json::from_str(&at).unwrap_or(Json::Null);
            if a["at"].as_u64() != Some(total - 1) {
                m.build_deep.push(format!("{}: `{}` is the last of {}, and at= said {}", kind, name, total, a["at"]));
            }
        }
    }
}

/// A value in a query string.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// `http_get`, and the answer's body.
fn http_body(port: u16, path: &str, lim: Duration) -> (Took, String) {
    let t = Instant::now();
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return (Took::stopped("could not connect"), String::new()) };
    let _ = s.set_read_timeout(Some(lim));
    if s.write_all(format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", path, port).as_bytes()).is_err() {
        return (Took::stopped("could not send"), String::new());
    }
    let mut raw = Vec::new();
    if s.read_to_end(&mut raw).is_err() {
        return (Took::stopped(format!("stopped after {:.0} s", lim.as_secs_f64())), String::new());
    }
    let secs = t.elapsed().as_secs_f64();
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_string() };
    let ok = head.split_whitespace().nth(1) == Some("200");
    (Took { secs: Some(secs), bytes: body.len(), note: if ok { String::new() } else { format!("HTTP {}", head.split_whitespace().nth(1).unwrap_or("?")) } }, body)
}

/// GET a path; the time until the whole answer is in, and its size. Stopped at `lim`.
fn http_get(port: u16, path: &str, lim: Duration) -> Took {
    let t = Instant::now();
    let mut s = match TcpStream::connect(("127.0.0.1", port)) {
        Ok(s) => s,
        Err(e) => return Took::stopped(format!("could not connect: {}", e)),
    };
    let _ = s.set_read_timeout(Some(lim));
    let req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", path, port);
    if s.write_all(req.as_bytes()).is_err() {
        return Took::stopped("could not send");
    }
    let mut raw = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        if t.elapsed() > lim {
            return Took::stopped(format!("stopped after {:.0} s", lim.as_secs_f64()));
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Took::stopped(format!("stopped after {:.0} s", lim.as_secs_f64())),
            Err(e) => return Took::stopped(format!("read failed: {}", e)),
        }
    }
    let secs = t.elapsed().as_secs_f64();
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split_whitespace().nth(1).unwrap_or("?").to_string();
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_string() };
    if status != "200" {
        return Took { secs: Some(secs), bytes: body.len(), note: format!("HTTP {}", status) };
    }
    Took::done(secs, body.len())
}

fn dechunk(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some((size, after)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// An MCP server over stdio, its answers read on a thread so a slow one can be given up on.
struct Mcp {
    child: Child,
    lines: Receiver<String>,
    id: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Mcp {
    fn start(dir: &Path, allow_edit: bool) -> Option<Mcp> {
        let mut cmd = Command::new(bin());
        cmd.args(["--no-examples", "--dir"]).arg(dir).arg("mcp");
        if allow_edit {
            // the budgets are for the save itself, as measured: no history started on the synthetic space
            cmd.args(["--allow-edit", "--no-history"]);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let out = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut mcp = Mcp { child, lines: rx, id: 0 };
        mcp.call("initialize", json!({ "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "scale", "version": "0" } }), Duration::from_secs(30))?;
        Some(mcp)
    }

    fn call(&mut self, method: &str, params: Json, lim: Duration) -> Option<Json> {
        self.id += 1;
        let msg = json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        let stdin = self.child.stdin.as_mut()?;
        writeln!(stdin, "{}", msg).ok()?;
        stdin.flush().ok()?;
        let deadline = Instant::now() + lim;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let line = self.lines.recv_timeout(left).ok()?;
            let Ok(v) = serde_json::from_str::<Json>(&line) else { continue };
            if v["id"] == json!(self.id) {
                return Some(v);
            }
        }
    }

    /// Call a tool; how long the answer took, the size of its text, and the text.
    fn tool(&mut self, name: &str, args: Json, lim: Duration) -> (Took, String) {
        let t = Instant::now();
        match self.call("tools/call", json!({ "name": name, "arguments": args }), lim) {
            None => (Took::stopped(format!("no answer within {:.0} s", lim.as_secs_f64())), String::new()),
            Some(v) => {
                let secs = t.elapsed().as_secs_f64();
                let text: String = v["result"]["content"].as_array().map(|c| c.iter().filter_map(|x| x["text"].as_str()).collect()).unwrap_or_else(|| v.to_string());
                (Took::done(secs, text.len()), text)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The budgets, one test each
// ---------------------------------------------------------------------------

fn within(what: &str, t: &Took, secs: f64) {
    let allowed = secs * factor();
    match t.secs {
        Some(s) => assert!(s <= allowed && t.note.is_empty(), "{}: {} (budget {:.2} s){}", what, t.words(), allowed, if t.note.is_empty() { String::new() } else { format!("; {}", t.note) }),
        None => panic!("{}: {} (budget {:.2} s)", what, t.words(), allowed),
    }
}

fn fits(what: &str, t: &Took, bytes: usize) {
    assert!(t.secs.is_some(), "{}: {}", what, t.words());
    assert!(t.bytes <= bytes, "{}: {:.1} KB (ceiling {} KB)", what, t.bytes as f64 / 1024.0, bytes / 1024);
}

/// `lorefile validate`, and the space compiles clean (else the other numbers mean little).
fn check_validate(size: Size) {
    let m = measured(size);
    assert!(m.validate.secs.is_none() || m.validate_ok, "the synthetic space should validate clean: {}", m.validate_tail);
    within("lorefile validate", &m.validate, budget(size).validate);
}

/// The first request after start (the picker) loads the space, and the page's next request
/// does not load it again ("2 s, once").
fn check_first_request(size: Size) {
    let m = measured(size);
    let b = budget(size);
    within("GET /api/spaces, the first request", &m.spaces_first, b.first_request);
    let warm = m.summary_warm.secs.unwrap_or(0.0);
    let again = m.summary_first.secs.map(|s| s - warm);
    assert!(again.map(|a| a <= 0.5 * factor()).unwrap_or(false), "the next request loaded the space again: first /api/summary {}, warm {}", m.summary_first.words(), m.summary_warm.words());
}

/// What the page loads first (today `/api/summary`): 0.2 s and 300 KB at 2,000.
fn check_page_first(size: Size) {
    let m = measured(size);
    within("GET /api/summary, warm", &m.summary_warm, budget(size).page_first);
    fits("GET /api/summary, warm", &m.summary_warm, PAGE_FIRST_BYTES);
}

fn check_plane(size: Size) {
    within("GET /api/plane", &measured(size).plane, budget(size).plane);
}

/// The server's share of "first open until the Overview is drawn": the picker, the first
/// answer and the plane, from a cold start. The drawing itself took 60 ms in Part 1.
fn check_overview(size: Size) {
    let m = measured(size);
    let parts = [&m.spaces_first, &m.summary_first, &m.plane];
    let total = if parts.iter().all(|t| t.secs.is_some()) { Took::done(parts.iter().map(|t| t.secs.unwrap()).sum(), 0) } else { Took::stopped("a step was stopped") };
    within("first open until the Overview's data is in (spaces + summary + plane)", &total, budget(size).overview);
}

/// A small request sent while the plane is being worked out does not wait for it. (Passes
/// without proving much when the plane answers in under 0.1 s.)
fn check_not_waiting(size: Size) {
    let m = measured(size);
    within(&format!("GET /api/search while /api/plane works ({})", m.plane.words()), &m.search_during_plane, NOT_WAITING);
}

fn check_mcp_first(size: Size) {
    within("MCP, the first call of a session", &measured(size).mcp_first, budget(size).first_request);
}

fn check_mcp_summary(size: Size) {
    let m = measured(size);
    fits("MCP summary", m.mcp.get("summary").unwrap_or(&Took::stopped("not run")), MCP_CEILING);
}

/// `summary` with a task and a word budget (0.3.6) answers within the overview's budget, under the ceiling.
fn check_mcp_summary_task(size: Size) {
    let m = measured(size);
    for key in ["summary_task", "summary_short"] {
        let t = m.mcp.get(key).cloned().unwrap_or_else(|| Took::stopped("not run"));
        within(&format!("MCP {}", key), &t, budget(size).overview);
        fits(&format!("MCP {}", key), &t, MCP_CEILING);
    }
}

/// Every other answer Part 1 measured stays under the ceiling too.
fn check_mcp_answers(size: Size) {
    let m = measured(size);
    assert!(m.mcp_first.secs.is_some(), "MCP: {}", m.mcp_first.words());
    let over: Vec<String> = ["search", "describe_hub", "describe_typical", "neighbors1_hub", "neighbors2_hub", "constraints_for_hub"]
        .iter()
        .filter_map(|k| {
            let t = m.mcp.get(k).cloned().unwrap_or_else(|| Took::stopped("not run"));
            (t.secs.is_none() || t.bytes > MCP_CEILING).then(|| format!("{}: {}", k, t.words()))
        })
        .collect();
    assert!(over.is_empty(), "over the {} KB ceiling: {}", MCP_CEILING / 1024, over.join("; "));
}

fn check_save(size: Size) {
    let m = measured(size);
    let b = budget(size);
    within("one small save (propose_patch add_term)", &m.save_term, b.save);
    within("one small save (propose_patch set_type_description)", &m.save_describe, b.save);
}

/// Every Build page (0.4.21) shows its list and one item within a second: never a whole list (a page of at most
/// 100 rows), and a deep item's page found with `at=`. On this Mac the page then holds under 2,000 elements: a list
/// row is 3 to 5 of them and the list column keeps at most 300 rows.
fn check_build_pages(size: Size) {
    let m = measured(size);
    assert_eq!(m.build_pages.len(), 8, "every Build page measured: {:?}", m.build_pages.keys().collect::<Vec<_>>());
    for (page, t) in &m.build_pages {
        within(&format!("the {} page's list and one item", page), t, 1.0);
    }
    assert!(m.build_rows <= 100, "a list answer held {} rows: the page asks for 100 at a time", m.build_rows);
    assert!(m.build_deep.is_empty(), "a deep item's page was not found with at=: {}", m.build_deep.join("; "));
}

macro_rules! budgets {
    ($($size:ident => $mod:ident),* $(,)?) => {$(
        mod $mod {
            use super::*;
            #[test] #[ignore] fn validate() { check_validate(Size::$size) }
            #[test] #[ignore] fn first_request_loads_once() { check_first_request(Size::$size) }
            #[test] #[ignore] fn page_first_answer() { check_page_first(Size::$size) }
            #[test] #[ignore] fn plane() { check_plane(Size::$size) }
            #[test] #[ignore] fn overview_server_side() { check_overview(Size::$size) }
            #[test] #[ignore] fn request_does_not_wait() { check_not_waiting(Size::$size) }
            #[test] #[ignore] fn mcp_first_call() { check_mcp_first(Size::$size) }
            #[test] #[ignore] fn mcp_summary_fits() { check_mcp_summary(Size::$size) }
            #[test] #[ignore] fn mcp_summary_task_in_time() { check_mcp_summary_task(Size::$size) }
            #[test] #[ignore] fn mcp_answers_fit() { check_mcp_answers(Size::$size) }
            #[test] #[ignore] fn one_small_save() { check_save(Size::$size) }
            #[test] #[ignore] fn build_pages_open_within_a_second() { check_build_pages(Size::$size) }
        }
    )*};
}

budgets!(A500 => a500, Ap1100 => ap1100, A2000 => a2000, A5000 => a5000);

/// The generator itself, in a normal `cargo test`: same seed, same files; the shape is right.
#[test]
fn the_generator_is_deterministic_and_has_the_shape_of_part_1() {
    let a = synth::readiness(120, 3);
    let b = synth::readiness(120, 3);
    let read = |m: &synth::Made| {
        let mut files: Vec<(String, String)> = Vec::new();
        let mut todo = vec![m.dir.clone()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    files.push((p.strip_prefix(&m.dir).unwrap().display().to_string(), std::fs::read_to_string(&p).unwrap()));
                }
            }
        }
        files.sort();
        files
    };
    assert_eq!(read(&a), read(&b), "same size and seed, same files");
    assert_eq!(a.entities, 120);
    assert!(a.links >= 120 * 2, "links: {}", a.links);
    assert!(a.kinds > 0 && a.guardrails > 60 && a.actions > 10 && a.words == 60, "{}", a.line());
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir"]).arg(&a.dir).output().unwrap();
    assert!(out.status.success(), "the space compiles clean: {}", String::from_utf8_lossy(&out.stderr));
    let ap = synth::airport(0.12, 11);
    assert!(ap.entities > 100 && ap.areas == 73, "{}", ap.line());
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["validate", "--no-examples", "--dir"]).arg(&ap.dir).output().unwrap();
    assert!(out.status.success(), "the airport-shaped space compiles clean: {}", String::from_utf8_lossy(&out.stderr));
}
