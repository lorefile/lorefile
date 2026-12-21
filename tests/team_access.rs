//! Access per space inside one workspace (specs/2026-12-18-access-per-space-in-workspace.md). The made-up
//! agency acme serves one folder of four spaces: `acme-base`, which the others build on, `acme-dev`, and two
//! client brands, `client-globex` and `client-northwind`. Dana owns the server; Sam opens `acme-dev` only;
//! Priya reads `acme-base` and suggests in `client-globex`; Lee owns both client spaces.
//!
//! The canary comes first: `client-northwind` holds a word found nowhere else (`zebracorn`), and Sam, by
//! every kind of caller Lorefile knows (his browser, his AI app's token, his OAuth connection, and an app's
//! own sign-in with the same access), calls every page route and every MCP tool. Neither the space's id nor
//! the word is in any byte of any answer, header or error; and a request that names the space by its id gets
//! what a request for a space that doesn't exist gets, word for word.
#![cfg(feature = "serve")]

use lorefile::{Access, Ask, Event, Host, HostCaller, Role, ServeOptions, Server, Team, TokenLevel, Verified, Workspace};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LOGIN: &str = "team-access-login-0123456789abcdefghijklmn";
const AGENT: &str = "team-access-agent-0123456789abcdefghijklmn";
/// The space Sam must never learn of, and the word only it holds.
const HIDDEN: &str = "client-northwind";
const WORD: &str = "zebracorn";
/// A space that isn't there at all: what the hidden one must answer like.
const NOSUCH: &str = "client-nosuch";
/// The public name a tunnel in front gives the server, for OAuth.
const OTTER: &str = "quiet-otter.example";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const LOOPBACK: &str = "http://127.0.0.1:33418/callback";

fn has_git() -> bool {
    std::process::Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A workspace folder of its own, removed when dropped.
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir_all(self.0.with_extension("old"));
    }
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const CAMPAIGN: &str = "entity: Campaign\ndescription: One paid push for a brand.\nproperties:\n  campaign_id: { type: string, key: true, description: Its id in the ads tool. }\n  spend: { type: number, description: What it cost. }\n";

/// acme's four spaces, each with a history of its own when `history`.
fn acme(tag: &str, history: bool) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let top = std::env::temp_dir().join(format!("lorefile-team-access-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&top);
    put(&top, "acme-base/ontology.yaml", "name: acme-base\nformat: 5\ndescription: What every acme client space shares.\nareas:\n  - name: Sales\n    description: Campaigns and their money.\n    entities: [Campaign]\n    reviewer: Priya\n");
    put(&top, "acme-base/types/campaign.yaml", &CAMPAIGN.replace("entity: Campaign\n", "entity: Campaign\narea: Sales\n"));
    put(&top, "acme-base/glossary.yaml", "terms:\n  - term: ROAS\n    means: Campaign\n    description: Return on ad spend.\n");
    put(&top, "acme-dev/ontology.yaml", "name: acme-dev\nformat: 5\ndescription: The developers' words.\nuses:\n  - { space: acme-base }\n");
    put(&top, "acme-dev/types/release.yaml", "entity: Release\ndescription: One version of the ads app.\nproperties:\n  release_id: { type: string, key: true, description: Its tag. }\n");
    put(&top, "acme-dev/glossary.yaml", "terms:\n  - term: deploy window\n    means: Release\n    description: When a release may go out.\n");
    put(&top, "client-globex/ontology.yaml", "name: client-globex\nformat: 5\ndescription: Globex's brand.\nuses:\n  - { space: acme-base }\n");
    put(&top, "client-globex/glossary.yaml", "terms:\n  - term: Globex week\n    means: Campaign\n    description: Monday to Sunday, in Globex's own time zone.\n");
    put(&top, &format!("{}/ontology.yaml", HIDDEN), &format!("name: {}\nformat: 5\ndescription: A brand that sells {} plush toys.\n", HIDDEN, WORD));
    put(&top, &format!("{}/types/herd.yaml", HIDDEN), &format!("entity: Herd\ndescription: A shelf of {} toys.\nproperties:\n  herd_id: {{ type: string, key: true, description: The {} shelf's id. }}\n", WORD, WORD));
    put(&top, &format!("{}/glossary.yaml", HIDDEN), &format!("terms:\n  - term: {}\n    means: Herd\n    description: The {} best seller.\n", WORD, WORD));
    // the word in a person's name and a caller's, which lists across spaces could carry
    put(&top, &format!("{}/types/shelf.yaml", HIDDEN), "entity: Shelf\ndescription: Where a herd stands.\nowner: Zed Zebracorn\nproperties:\n  shelf_id: { type: string, key: true, description: Its number. }\n");
    put(&top, &format!("{}/logic/count.yaml", HIDDEN), "functions:\n  - function: count_shelf\n    description: Counts what stands on a shelf.\n    inputs: { shelf_id: string }\n    outputs: { count: integer }\n    runs: { kind: mcp, server: shop, tool: count }\n    may_be_called_by: [zebracorn-bot]\n    owner: Zed Zebracorn\n");
    if history {
        for s in ["acme-base", "acme-dev", "client-globex", HIDDEN] {
            let d = top.join(s);
            git(&d, &["init", "-q", "-b", "main"]);
            fs::write(d.join(".gitignore"), ".lorefile/\n").unwrap();
            git(&d, &["add", "-A"]);
            git(&d, &["commit", "-q", "-m", "first"]);
        }
    }
    Folder(top)
}

struct Resp {
    status: u16,
    head: String,
    body: String,
}

impl Resp {
    fn json(&self) -> Json {
        serde_json::from_str(&self.body).unwrap_or(Json::String(self.body.clone()))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
    }
    /// Status and body, the hidden space's id read as the made-up one: what must equal a request for that one.
    fn as_if(&self, hidden: &str) -> (u16, String) {
        // how long a query took (`elapsed_ms`) is no part of what it says: it differs by a millisecond between two calls
        let timed = regex::Regex::new(r#"\\"elapsed_ms\\": \d+"#).unwrap();
        // nor how long ago something was (a summary's "last: first (3 seconds ago)"): two calls a moment apart may
        // fall either side of a second, which made this check fail about one run in twenty
        let ago = regex::Regex::new(r"\b\d+ (second|minute|hour|day)s? ago\b").unwrap();
        let body = timed.replace_all(&self.body.replace(hidden, NOSUCH), r#"\"elapsed_ms\": 0"#).into_owned();
        (self.status, ago.replace_all(&body, "some time ago").into_owned())
    }
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let host = format!("127.0.0.1:{}", addr.port());
    let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, body.len());
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Host")) {
        req.push_str(&format!("Host: {}\r\n", host));
    }
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    Resp { status: head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, body: String::from_utf8_lossy(&whole).into_owned() }
}

/// A browser: the headers that make it who it is (Lorefile's cookie, or the app's own session).
#[derive(Clone)]
struct Browser {
    addr: SocketAddr,
    headers: Vec<(String, String)>,
}

impl Browser {
    /// Open a person's sign-in link: the cookie it sets.
    fn open(addr: SocketAddr, token: &str) -> Browser {
        let r = http(addr, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(r.status, 303, "{}", r.head);
        let cookie = r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string();
        Browser { addr, headers: vec![("Cookie".into(), cookie)] }
    }

    /// The owner, signed in through the login link.
    fn owner(server: &Server) -> Browser {
        let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
        let r = http(server.addr(), "GET", &path, &[], "");
        assert_eq!(r.status, 303, "{}", r.head);
        let cookie = r.header("Set-Cookie").unwrap().split(';').next().unwrap().trim().to_string();
        Browser { addr: server.addr(), headers: vec![("Cookie".into(), cookie), ("X-Lorefile-Me".into(), "Dana".into())] }
    }

    /// Somebody the app's own sign-in vouches for (its header names them).
    fn app(addr: SocketAddr, who: &str) -> Browser {
        Browser { addr, headers: vec![("X-Acme-User".into(), who.into())] }
    }

    fn cookie(&self) -> String {
        self.headers.iter().find(|(k, _)| k == "Cookie").map(|(_, v)| v.clone()).unwrap_or_default()
    }

    fn send(&self, method: &str, path: &str, more: &[(&str, &str)], body: Option<&Json>) -> Resp {
        let mut h: Vec<(&str, &str)> = self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if body.is_some() {
            h.push(("Content-Type", "application/json"));
            h.push(("X-Lorefile", "page"));
        }
        h.extend_from_slice(more);
        http(self.addr, method, path, &h, &body.map(|b| b.to_string()).unwrap_or_default())
    }

    fn get(&self, path: &str) -> Json {
        let r = self.send("GET", path, &[], None);
        assert_eq!(r.status, 200, "GET {}: {}", path, r.body);
        r.json()
    }

    fn post(&self, path: &str, body: Json) -> (u16, Json) {
        let r = self.send("POST", path, &[], Some(&body));
        (r.status, r.json())
    }

    fn ok(&self, path: &str, body: Json) -> Json {
        let (s, j) = self.post(path, body);
        assert_eq!(s, 200, "POST {}: {}", path, j);
        j
    }

    fn word(&self, at: &str, term: &str, means: &str) -> (u16, Json) {
        self.post(&format!("{}/api/patch", at), json!({ "op": "add_term", "term": term, "means": means }))
    }
}

/// An AI app's way in to `/mcp`: the headers it sends.
#[derive(Clone)]
struct Ai {
    addr: SocketAddr,
    headers: Vec<(String, String)>,
}

impl Ai {
    fn bearer(addr: SocketAddr, token: &str) -> Ai {
        Ai { addr, headers: vec![("Authorization".into(), format!("Bearer {}", token))] }
    }

    /// Through the tunnel, as ChatGPT and Claude reach it, with an OAuth access token.
    fn connection(addr: SocketAddr, token: &str) -> Ai {
        Ai { addr, headers: vec![("Authorization".into(), format!("Bearer {}", token)), ("Host".into(), OTTER.into()), ("X-Forwarded-Proto".into(), "https".into())] }
    }

    fn app(addr: SocketAddr, who: &str) -> Ai {
        Ai { addr, headers: vec![("X-Acme-Agent".into(), who.into())] }
    }

    fn send(&self, path: &str, msg: &Json) -> Resp {
        let mut h: Vec<(&str, &str)> = self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        h.push(("Content-Type", "application/json"));
        h.push(("Accept", "application/json, text/event-stream"));
        http(self.addr, "POST", path, &h, &msg.to_string())
    }

    fn call(&self, path: &str, tool: &str, args: Json) -> Resp {
        self.send(path, &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }))
    }

    /// A tool's answer text, and whether it is an error.
    fn text(&self, path: &str, tool: &str, args: Json) -> (String, bool) {
        let r = self.call(path, tool, args);
        assert_eq!(r.status, 200, "{} {}: {}", path, tool, r.body);
        let j = r.json();
        (j["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", r.body)).to_string(), j["result"]["isError"].as_bool().unwrap_or(false))
    }

    fn tools(&self, path: &str) -> Vec<String> {
        let r = self.send(path, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
        r.json()["result"]["tools"].as_array().unwrap_or_else(|| panic!("{}", r.body)).iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    }
}

/// The app's own sign-in: its header names a person on the page, and another one an AI on `/mcp`. Each
/// person's access is the app's members list, passed on every request.
fn app_options(members: Arc<Mutex<Vec<(String, Access, TokenLevel)>>>) -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).oauth(true).identify(move |req| {
        let header = if req.path().ends_with("/mcp") { "X-Acme-Agent" } else { "X-Acme-User" };
        let who = req.header(header)?.to_string();
        let (name, access, level) = members.lock().unwrap().iter().find(|(n, _, _)| *n == who).cloned()?;
        let level = if req.path().ends_with("/mcp") { TokenLevel::Propose } else { level };
        Some(HostCaller::new(Verified::new(&name, "acme-sign-in").ok()?, level).access(access))
    })
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// Through the tunnel: the public name and the HTTPS mark.
fn tunnel<'a>(more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut h = vec![("Host", OTTER), ("X-Forwarded-Proto", "https")];
    h.extend_from_slice(more);
    h
}

/// The Allow page a person's browser sees for a client that asks for `resource`, and its request id.
fn allow_page(addr: SocketAddr, browser: &Browser, resource: &str) -> (Resp, String, String) {
    let body = json!({ "client_name": "Test client", "redirect_uris": [LOOPBACK], "grant_types": ["authorization_code", "refresh_token"], "token_endpoint_auth_method": "none" }).to_string();
    let r = http(addr, "POST", "/oauth/register", &tunnel(&[("Content-Type", "application/json")]), &body);
    assert_eq!(r.status, 201, "{}", r.body);
    let client = r.json()["client_id"].as_str().unwrap().to_string();
    let q = format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state=st&scope={}&resource={}", client, enc(LOOPBACK), CHALLENGE, enc("lorefile:read lorefile:propose"), enc(resource));
    let cookie = browser.cookie();
    let page = http(addr, "GET", &q, &tunnel(&[("Cookie", &cookie)]), "");
    let id = page.body.split("name=\"request\" value=\"").nth(1).map(|s| s.split('"').next().unwrap().to_string()).unwrap_or_default();
    (page, id, client)
}

/// A person's OAuth connection, allowed in their own browser: the access token.
fn connect(addr: SocketAddr, browser: &Browser, resource: &str, form: &str) -> String {
    let (page, id, client) = allow_page(addr, browser, resource);
    assert_eq!(page.status, 200, "{}", page.body);
    let origin = format!("https://{}", OTTER);
    let cookie = browser.cookie();
    let r = http(addr, "POST", "/oauth/authorize", &tunnel(&[("Content-Type", "application/x-www-form-urlencoded"), ("Origin", &origin), ("Cookie", &cookie)]), &format!("request={}&decision=allow&{}", id, form));
    assert_eq!(r.status, 302, "{}", r.body);
    let loc = r.header("Location").unwrap();
    let code = loc.split_once('?').unwrap().1.split('&').find_map(|p| p.strip_prefix("code=")).unwrap().to_string();
    let t = http(addr, "POST", "/oauth/token", &tunnel(&[("Content-Type", "application/x-www-form-urlencoded")]), &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}&resource={}", code, enc(LOOPBACK), client, VERIFIER, enc(resource)));
    assert_eq!(t.status, 200, "{}", t.body);
    t.json()["access_token"].as_str().unwrap().to_string()
}

/// Neither the hidden space's id nor its word, anywhere in the answer (any capitals).
fn clean(what: &str, r: &Resp) {
    let all = format!("{}{}", r.head, r.body).to_lowercase();
    assert!(!all.contains(HIDDEN) && !all.contains(WORD), "{} leaks the hidden space: {} {}", what, r.head, r.body);
}

/// The page routes a person may ask, each read with and without a space named.
const PAGE_GETS: [&str; 39] = [
    "/api/spaces", "/api/auth", "/api/team", "/api/tokens", "/api/oauth/connections", "/api/oauth/callers", "/api/storage", "/api/examples",
    "/api/summary", "/api/people", "/api/people/plan", "/api/needs?for=me", "/api/proposals", "/api/flags", "/api/usage", "/api/releases",
    "/api/search?q=zebra", "/api/graph", "/api/plane", "/api/areas", "/api/list?kind=entities", "/api/rules", "/api/layers", "/api/activity",
    "/api/export?format=yaml", "/api/git/log", "/api/draft", "/api/access", "/api/templates", "/api/tools", "/api/where?type=Herd",
    "/api/describe?name=Herd", "/api/instances?type=Herd", "/api/yaml?file=glossary.yaml", "/api/trust", "/api/previews", "/api/tables",
    "/api/neighbors?name=Herd", "/api/settle",
];

/// Every page route, by a person's browser: clean when no space is named, and a named hidden space answers as a
/// space that isn't there.
fn page_canary(who: &str, b: &Browser) {
    let page = b.send("GET", "/", &[], None);
    assert_eq!(page.status, 200, "{}", who);
    clean(who, &page);
    for path in PAGE_GETS {
        for prefix in ["", "/s/acme-dev", "/s/acme-base"] {
            let r = b.send("GET", &format!("{}{}", prefix, path), &[], None);
            clean(&format!("{} GET {}{}", who, prefix, path), &r);
        }
        let sep = if path.contains('?') { '&' } else { '?' };
        for (hid, nosuch) in [(format!("/s/{}{}", HIDDEN, path), format!("/s/{}{}", NOSUCH, path)), (format!("{}{}space={}", path, sep, HIDDEN), format!("{}{}space={}", path, sep, NOSUCH))] {
            let (a, z) = (b.send("GET", &hid, &[], None), b.send("GET", &nosuch, &[], None));
            assert!(!format!("{}{}", a.head, a.body).to_lowercase().contains(WORD), "{} GET {}: {}", who, hid, a.body);
            // a route that names no space reads the default and ignores `?space=`: the same either way, and clean
            if !path.starts_with("/api/spaces") && !path.starts_with("/api/auth") {
                assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} GET {} answers otherwise than a space that isn't there", who, hid);
            }
        }
    }
    // a write aimed at the hidden space answers as one aimed at nowhere, and writes nothing
    for (method, path, body) in [("POST", "/api/patch", json!({ "op": "add_term", "term": "x", "means": "Herd" })), ("POST", "/api/promote", json!({ "kind": "term", "name": "deploy window", "to": HIDDEN })), ("POST", "/api/access", json!({ "name": "Priya", "role": "reader" }))] {
        let other: Json = serde_json::from_str(&body.to_string().replace(HIDDEN, NOSUCH)).unwrap();
        let (a, z) = (b.send(method, &format!("/s/{}{}", HIDDEN, path), &[], Some(&body)), b.send(method, &format!("/s/{}{}", NOSUCH, path), &[], Some(&other)));
        assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} {} {}", who, method, path);
        assert!(!a.body.to_lowercase().contains(WORD));
    }
    // every structure route (changing spaces on a branch): a hidden space named answers as one that isn't there,
    // and nothing of it shows
    clean(&format!("{} GET /api/structure", who), &b.send("GET", "/api/structure", &[], None));
    clean(&format!("{} GET /api/spaces/pending", who), &b.send("GET", "/api/spaces/pending", &[], None));
    for path in ["preview", "move", "split", "merge", "choose", "people", "undo", "discard", "update", "settle", "ask", "publish", "accept", "finish", "cancel", "not_now", "take_out", "space", "suggested/accept", "suggested/not_now", "suggested/look"] {
        let body = json!({ "space": HIDDEN, "to": HIDDEN, "into": HIDDEN, "names": [{ "kind": "entity", "name": "Herd" }], "name": "x", "kind": "entity", "choice": "keep", "draft": "priya", "merge": HIDDEN, "new_space": HIDDEN, "id": "ai-x", "save": "s-x" });
        let other: Json = serde_json::from_str(&body.to_string().replace(HIDDEN, NOSUCH)).unwrap();
        for prefix in ["", "/s/acme-dev"] {
            let (a, z) = (b.send("POST", &format!("{}/api/structure/{}", prefix, path), &[], Some(&body)), b.send("POST", &format!("{}/api/structure/{}", prefix, path), &[], Some(&other)));
            assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} POST {}/api/structure/{}", who, prefix, path);
            clean(&format!("{} POST {}/api/structure/{}", who, prefix, path), &z);
            assert!(!a.body.to_lowercase().contains(WORD));
        }
    }
    // a promote from acme-dev up into the hidden space: no space named, as for one that isn't there
    let (a, z) = (b.send("POST", "/s/acme-dev/api/promote", &[], Some(&json!({ "kind": "term", "name": "deploy window", "to": HIDDEN }))), b.send("POST", "/s/acme-dev/api/promote", &[], Some(&json!({ "kind": "term", "name": "deploy window", "to": NOSUCH }))));
    assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} promote", who);
    // making a space as a copy of the hidden one: nothing to copy, as for one that isn't there
    let (a, z) = (b.send("POST", "/api/spaces", &[], Some(&json!({ "name": "sams-copy", "from": HIDDEN }))), b.send("POST", "/api/spaces", &[], Some(&json!({ "name": "sams-copy", "from": NOSUCH }))));
    assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} copy", who);
    clean(who, &z);
}

/// Every MCP message and tool, by an AI app: over `/mcp` and `/s/acme-dev/mcp`, with no space named and with
/// one; a hidden space named answers as one that isn't there.
fn mcp_canary(who: &str, ai: &Ai, paths: &[&str]) {
    for path in paths.iter().copied() {
        let init = ai.send(path, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Probe", "version": "1" } } }));
        assert_eq!(init.status, 200, "{} {}: {}", who, path, init.body);
        clean(&format!("{} initialize {}", who, path), &init);
        for method in ["tools/list", "resources/list", "resources/templates/list", "prompts/list"] {
            clean(&format!("{} {} {}", who, method, path), &ai.send(path, &json!({ "jsonrpc": "2.0", "id": 3, "method": method })));
        }
        for uri in ["ontology://summary", "ontology://acme-dev/summary", "ontology://types/Herd"] {
            clean(&format!("{} read {}", who, uri), &ai.send(path, &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": uri } })));
        }
        let (a, z) = (ai.send(path, &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": format!("ontology://{}/summary", HIDDEN) } })), ai.send(path, &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": format!("ontology://{}/summary", NOSUCH) } })));
        assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} read the hidden summary over {}", who, path);
        let tools = ai.tools(path);
        assert!(tools.len() > 5, "{} {:?}", who, tools);
        for t in &tools {
            let plain = json!({ "name": "Herd", "type": "Herd", "query": "zebra", "q": "zebra", "action": "x", "op": "add_term", "term": "x", "means": "Herd", "reason": "probe", "file": "glossary.yaml", "sql": "select 1" });
            clean(&format!("{} {} {}", who, t, path), &ai.call(path, t, plain.clone()));
            let mut a = plain.clone();
            a["space"] = json!(HIDDEN);
            let mut z = plain.clone();
            z["space"] = json!(NOSUCH);
            let (a, z) = (ai.call(path, t, a), ai.call(path, t, z));
            assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} {} with the hidden space over {}", who, t, path);
            assert!(!a.body.to_lowercase().contains(WORD), "{} {}: {}", who, t, a.body);
        }
    }
    // the hidden space's own address: what a space that isn't there answers
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (a, z) = (ai.send(&format!("/s/{}/mcp", HIDDEN), &msg), ai.send(&format!("/s/{}/mcp", NOSUCH), &msg));
    assert_eq!(a.as_if(HIDDEN), z.as_if(HIDDEN), "{} /s/<hidden>/mcp", who);
    // (a connection approved for /mcp without a list of its own opens no /s/<id>/mcp: 401 for every id)
    assert!(a.status == 404 || a.status == 401, "{}", a.body);
}

#[test]
fn the_canary_sam_never_learns_of_the_hidden_space_by_any_way_in() {
    let f = acme("canary", true);
    let team = Team::open(&f.0).unwrap();
    let sams = Access::only([("acme-dev", Role::Editor)]);
    let link = team.add_with("Sam", &sams).unwrap();
    team.add_with("Priya", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)])).unwrap();
    team.add_with("Lee", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Owner), (HIDDEN, Role::Owner)])).unwrap();
    let members = Arc::new(Mutex::new(vec![("Sam Kay".to_string(), sams.clone(), TokenLevel::Direct)]));
    let server = Server::start(&f.0, &app_options(Arc::clone(&members))).unwrap();
    let addr = server.addr();
    // the owner sees it: the probes below would find it if it leaked
    let dana = Browser::owner(&server);
    assert!(dana.get("/api/spaces").to_string().contains(HIDDEN));
    assert!(dana.get(&format!("/s/{}/api/summary", HIDDEN)).to_string().contains(WORD));
    assert!(dana.get("/api/oauth/callers").to_string().contains(WORD), "the owner's Acts as names the hidden space's caller");
    assert!(dana.get("/s/acme-dev/api/people").to_string().to_lowercase().contains(WORD), "the owner's People names the hidden space's owner");
    // Sam, in his browser
    let sam = Browser::open(addr, &link);
    let spaces = sam.get("/api/spaces");
    let ids: Vec<&str> = spaces["spaces"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
    assert_eq!(ids, ["acme-dev"], "{}", spaces);
    assert_eq!((spaces["spaces"][0]["role"].as_str(), spaces["default"].as_str(), spaces["can_create"].as_bool()), (Some("editor"), Some("acme-dev"), Some(false)));
    page_canary("Sam's browser", &sam);
    // Sam's AI app, by its token from Connect my AI
    let made = sam.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }));
    let token = made["made"]["token"].as_str().unwrap().to_string();
    mcp_canary("Sam's token", &Ai::bearer(addr, &token), &["/mcp", "/s/acme-dev/mcp"]);
    // his ChatGPT, by OAuth: the Allow page names his one space and no other
    let (page, _, _) = allow_page(addr, &sam, &format!("https://{}/mcp", OTTER));
    assert!(page.status == 200 && page.body.contains("acme-dev") && !page.body.contains("client-globex"), "{}", page.body);
    clean("the Allow page", &page);
    let (page, _, _) = allow_page(addr, &sam, &format!("https://{}/s/{}/mcp", OTTER, HIDDEN));
    assert_eq!(page.status, 404, "{}", page.body);
    let conn = connect(addr, &sam, &format!("https://{}/mcp", OTTER), "propose=on");
    mcp_canary("Sam's connection", &Ai::connection(addr, &conn), &["/mcp"]);
    // an app's own sign-in with the same access: its person on the page, and its AI on /mcp
    page_canary("the app's Sam", &Browser::app(addr, "Sam Kay"));
    mcp_canary("the app's Sam's AI", &Ai::app(addr, "Sam Kay"), &["/mcp", "/s/acme-dev/mcp"]);
    server.stop().unwrap();
}

#[test]
fn each_role_in_a_space_does_what_part_2_says_and_a_refusal_changes_nothing() {
    if !has_git() {
        return;
    }
    let f = acme("roles", true);
    let team = Team::open(&f.0).unwrap();
    let priya = team.add_with("Priya", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)])).unwrap();
    let sam = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor), ("client-globex", Role::Reader)])).unwrap();
    let lee = team.add_with("Lee", &Access::only([("client-globex", Role::Owner)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let (priya, sam, lee) = (Browser::open(addr, &priya), Browser::open(addr, &sam), Browser::open(addr, &lee));
    // the picker says what each may do where
    let roles = |b: &Browser| b.get("/api/spaces")["spaces"].as_array().unwrap().iter().map(|s| (s["id"].as_str().unwrap().to_string(), s["role"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    assert_eq!(roles(&priya), [("acme-base".to_string(), "reader".to_string()), ("client-globex".into(), "suggester".into())]);
    // a Reader: every kind of write is refused with a sentence, and nothing changes
    let base = f.0.join("acme-base");
    let start = (git(&base, &["rev-parse", "HEAD"]), git(&base, &["status", "--porcelain"]), git(&base, &["branch", "--list"]));
    assert_eq!(priya.get("/s/acme-base/api/summary")["role"].as_str(), Some("reader"));
    assert_eq!(priya.get("/s/acme-base/api/summary")["editable"].as_bool(), Some(false));
    for (method, path, body) in [
        ("POST", "/api/patch", json!({ "op": "add_term", "term": "rota", "means": "Campaign" })),
        ("POST", "/api/edit", json!({ "file": "glossary.yaml", "content": "terms: []\n" })),
        ("POST", "/api/create", json!({ "kind": "entity", "name": "Tip", "content": "entity: Tip\n" })),
        ("DELETE", "/api/file?file=glossary.yaml", json!({})),
        ("POST", "/api/draft/publish", json!({})),
        ("POST", "/api/draft/ask", json!({})),
        ("POST", "/api/proposals/accept", json!({ "id": "p-1" })),
        ("POST", "/api/trust", json!({ "op": "accept", "kind": "word", "name": "ROAS" })),
        ("POST", "/api/seen", json!({})),
        ("POST", "/api/people", json!({ "op": "add", "name": "Lee" })),
        ("POST", "/api/tool", json!({ "name": "propose_patch", "arguments": { "op": "add_term", "term": "x", "means": "Campaign", "reason": "x" } })),
        ("POST", "/api/git/undo", json!({ "hash": "HEAD" })),
        ("POST", "/api/promote", json!({ "kind": "term", "name": "ROAS", "to": "client-globex" })),
        ("POST", "/api/access", json!({ "name": "Sam", "role": "reader" })),
    ] {
        let r = priya.send(method, &format!("/s/acme-base{}", path), &[], Some(&body));
        assert!(r.status == 403, "{} {}: {}", method, path, r.body);
        assert!(r.json()["error"].as_str().is_some_and(|e| e.ends_with('.') && e.len() > 40), "a sentence: {} {}: {}", method, path, r.body);
    }
    assert_eq!((git(&base, &["rev-parse", "HEAD"]), git(&base, &["status", "--porcelain"]), git(&base, &["branch", "--list"])), start);
    let (s, r) = priya.post("/s/acme-base/api/patch", json!({ "op": "add_term", "term": "rota", "means": "Campaign" }));
    assert_eq!((s, r["error"].as_str()), (403, Some("You can read acme-base. The workspace's owner or an Owner of acme-base can let you suggest or edit.")));
    // a flag, and Connect my AI, are hers whatever her role
    let (s, r) = priya.post("/s/acme-base/api/flags", json!({ "about": ["entity:Campaign"], "note": "It counts returns, and the answer said it doesn't." }));
    assert_eq!(s, 200, "{}", r);
    assert_eq!(priya.post("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" })).0, 200);
    // a Suggester: edits on her branch and asks for review; never publishes, never accepts
    let globex = f.0.join("client-globex");
    let (s, r) = priya.word("/s/client-globex", "ROAS counts returns", "Campaign");
    assert!(s == 200 && r["draft"]["branch"].as_str() == Some("drafts/priya"), "{}", r);
    let (s, r) = priya.post("/s/client-globex/api/draft/publish", json!({}));
    assert_eq!(s, 403, "{}", r);
    assert!(r["error"].as_str().unwrap().contains("Ask for review"), "{}", r);
    let asked = priya.ok("/s/client-globex/api/draft/ask", json!({ "says": "ROAS for Globex counts returns." }));
    let id = asked["id"].as_str().unwrap().to_string();
    assert_eq!(priya.get("/s/client-globex/api/summary")["role"].as_str(), Some("suggester"));
    // a Reader in the same space (Sam) is asked nothing; the Owner (Lee) is, and accepts
    let sams = sam.get("/s/client-globex/api/needs?for=me");
    assert!(!sams.to_string().contains(&id), "{}", sams);
    let lees = lee.get("/s/client-globex/api/needs?for=me");
    assert!(lees.to_string().contains(&id), "{}", lees);
    let seen = sam.get(&format!("/s/client-globex/api/proposals/{}/review", id))["fingerprint"].clone();
    let (s, _) = sam.post("/s/client-globex/api/proposals/accept", json!({ "id": id, "seen": seen }));
    assert_eq!(s, 403);
    let seen = lee.get(&format!("/s/client-globex/api/proposals/{}/review", id))["fingerprint"].clone();
    let (s, r) = lee.post("/s/client-globex/api/proposals/accept", json!({ "id": id, "seen": seen }));
    assert_eq!(s, 200, "{}", r);
    assert!(fs::read_to_string(globex.join("glossary.yaml")).unwrap().contains("ROAS counts returns"));
    // one person, two roles: Sam is Editor in acme-dev and Reader in client-globex, each in its own
    let (s, _) = sam.word("/s/acme-dev", "hotfix", "Release");
    assert_eq!(s, 200);
    assert_eq!(sam.ok("/s/acme-dev/api/draft/publish", json!({}))["ok"].as_bool(), Some(true));
    assert_eq!(sam.word("/s/client-globex", "hotfix", "Campaign").0, 403);
    // nobody limited makes a space
    let (s, r) = priya.post("/api/spaces", json!({ "name": "priyas-own" }));
    assert!(s == 403 && r["error"].as_str().unwrap().contains("some spaces only"), "{}", r);
    server.stop().unwrap();
}

#[test]
fn a_persons_ai_follows_them_on_every_call_and_a_list_only_narrows() {
    let f = acme("ai", true);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Priya", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Suggester)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let priya = Browser::open(addr, &link);
    let token = priya.ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let ai = Ai::bearer(addr, &token);
    // initialize says what it may do where; `spaces` gives each role
    let init = ai.send("/mcp", &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "ChatGPT", "version": "1" } } }));
    let words = init.json()["result"]["instructions"].as_str().unwrap().to_string();
    assert!(words.contains("Priya, whose AI you are, may read acme-base and suggest in client-globex."), "{}", words);
    let (text, _) = ai.text("/mcp", "spaces", json!({}));
    let listed: Json = serde_json::from_str(&text).unwrap();
    let got: Vec<(String, String)> = listed["spaces"].as_array().unwrap().iter().map(|s| (s["id"].as_str().unwrap().to_string(), s["role"].as_str().unwrap().to_string())).collect();
    assert_eq!(got, [("acme-base".to_string(), "reader".to_string()), ("client-globex".into(), "suggester".into())]);
    // a save in client-globex goes on her branch; aimed at acme-base it is refused with the sentence
    let (text, err) = ai.text("/mcp", "propose_patch", json!({ "space": "client-globex", "op": "add_term", "term": "Globex ROAS", "means": "Campaign", "reason": "Priya said so." }));
    assert!(!err, "{}", text);
    let (text, err) = ai.text("/mcp", "propose_patch", json!({ "space": "acme-base", "op": "add_term", "term": "Globex ROAS", "means": "Campaign", "reason": "Priya said so." }));
    assert!(err && text == "Priya can only read acme-base, so you can't suggest changes there. You can in: client-globex. (nothing was written)", "{}", text);
    assert!(!fs::read_to_string(f.0.join("acme-base/glossary.yaml")).unwrap().contains("Globex ROAS"));
    // her ChatGPT set to read reads in both
    let reader = priya.ok("/api/tokens", json!({ "app": "Claude", "level": "read" }))["made"]["token"].as_str().unwrap().to_string();
    let reader = Ai::bearer(addr, &reader);
    assert!(!reader.tools("/mcp").iter().any(|t| t == "propose_patch"));
    // an open session loses a space taken away, at its next call
    let sid = ai.send("/mcp", &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "ChatGPT", "version": "1" } } })).header("Mcp-Session-Id").unwrap();
    let in_session = Ai { addr, headers: [ai.headers.clone(), vec![("Mcp-Session-Id".into(), sid)]].concat() };
    assert!(!in_session.text("/mcp", "summary", json!({ "space": "client-globex" })).1);
    team.set_access("Priya", &Access::only([("acme-base", Role::Reader)])).unwrap();
    let (text, err) = in_session.text("/mcp", "summary", json!({ "space": "client-globex" }));
    assert!(err && text == "no space named 'client-globex'", "{}", text);
    assert_eq!(in_session.call("/s/client-globex/mcp", "summary", json!({})).status, 404);
    // a new space reaches a connection with no list of its own at once, for a person who opens every space
    team.set_access("Priya", &Access::every(Role::Reader)).unwrap();
    put(&f.0, "client-initech/ontology.yaml", "name: client-initech\nformat: 5\ndescription: Initech's brand.\n");
    assert!(!ai.text("/mcp", "summary", json!({ "space": "client-initech" })).1);
    // a token's own list only narrows: Priya's every-space access, a token of hers for acme-base only
    server.stop().unwrap();
}

#[test]
fn a_connection_never_opens_a_space_its_person_cant_and_its_list_only_narrows() {
    let f = acme("conn", false);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Lee", &Access::only([("client-globex", Role::Owner), (HIDDEN, Role::Owner)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).oauth(true)).unwrap();
    let addr = server.addr();
    let lee = Browser::open(addr, &link);
    // the Allow page offers his two spaces only
    let (page, _, _) = allow_page(addr, &lee, &format!("https://{}/mcp", OTTER));
    assert!(page.body.contains("client-globex") && page.body.contains(HIDDEN) && !page.body.contains("acme-dev") && !page.body.contains("acme-base"), "{}", page.body);
    // he ticks client-globex only: that list narrows what his person opens
    let (page, _, _) = allow_page(addr, &lee, &format!("https://{}/mcp", OTTER));
    let globex_box = page.body.split("name=\"space_").find(|b| b.contains("client-globex")).map(|b| b.split('"').next().unwrap().to_string()).unwrap();
    let shown: Vec<String> = page.body.split("name=\"shown_").skip(1).map(|b| { let i = b.split('"').next().unwrap(); let v = b.split("value=\"").nth(1).unwrap().split('"').next().unwrap(); format!("shown_{}={}", i, enc(v)) }).collect();
    let token = connect(addr, &lee, &format!("https://{}/mcp", OTTER), &format!("propose=on&space_{}=client-globex&{}", globex_box, shown.join("&")));
    let ai = Ai::connection(addr, &token);
    let (text, _) = ai.text("/mcp", "spaces", json!({}));
    assert!(text.contains("client-globex") && !text.contains(HIDDEN), "{}", text);
    // and taking client-globex from Lee cuts the connection off there, though its list names it
    team.set_access("Lee", &Access::only([(HIDDEN, Role::Owner)])).unwrap();
    let (text, err) = ai.text("/mcp", "summary", json!({ "space": "client-globex" }));
    assert!(err && text.contains("no space named") || text.contains("no space this server holds"), "{}", text);
    server.stop().unwrap();
}

#[test]
fn team_json_is_version_2_once_somebody_is_limited_and_fails_closed_on_what_it_doesnt_know() {
    let f = acme("file", false);
    let team = Team::open(&f.0).unwrap();
    let file = f.0.join(".lorefile/team.json");
    team.add("Kit").unwrap();
    let v = |p: &Path| serde_json::from_str::<Json>(&fs::read_to_string(p).unwrap()).unwrap()["version"].as_u64();
    assert_eq!(v(&file), Some(1), "nobody limited: version 1, as 0.4.26 reads it");
    team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    assert_eq!(v(&file), Some(2));
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains(r#""access": {"#) && text.contains(r#""acme-dev": {"#) && text.contains(r#""role": "editor""#), "{}", text);
    team.set_access("Sam", &Access::every(Role::Editor)).unwrap();
    assert_eq!(v(&file), Some(1), "every space as an Editor is what everybody had: nobody limited, version 1 again");
    team.set_access("Sam", &Access::every(Role::Reader)).unwrap();
    assert_eq!(v(&file), Some(2), "every space as a Reader is less");
    // a space id the folder doesn't hold is refused; one that goes later is marked gone
    assert!(matches!(team.add_with("Priya", &Access::only([("client-nosuch", Role::Reader)])), Err(lorefile::Error::Refused { .. })));
    assert!(matches!(team.add_with("Priya", &Access::only([("@supply-chain", Role::Reader)])), Err(lorefile::Error::Refused { .. })));
    team.add_with("Priya", &Access::only([("client-globex", Role::Suggester), ("acme-base", Role::Reader)])).unwrap();
    fs::rename(f.0.join("client-globex"), f.0.join(".client-globex-gone")).unwrap();
    let rows = team.list().unwrap();
    let p = rows.iter().find(|r| r.name == "Priya").unwrap();
    assert_eq!((p.gone.clone(), p.access.role_in("acme-base")), (vec!["client-globex".to_string()], Some(Role::Reader)));
    fs::rename(f.0.join(".client-globex-gone"), f.0.join("client-globex")).unwrap();
    // what this Lorefile doesn't know makes the file unreadable: nobody but the owner signs in
    let good = fs::read_to_string(&file).unwrap();
    let changed = |f: &dyn Fn(&mut Json)| {
        let mut j: Json = serde_json::from_str(&good).unwrap();
        f(&mut j);
        serde_json::to_string_pretty(&j).unwrap()
    };
    let priyas = |j: &mut Json| -> Json { j["people"].as_array().unwrap().iter().find(|p| p["name"] == "Priya").unwrap()["access"].clone() };
    let set_priyas = |j: &mut Json, a: Json| {
        for p in j["people"].as_array_mut().unwrap() {
            if p["name"] == "Priya" {
                p["access"] = a.clone();
            }
        }
    };
    for bad in [
        changed(&|j| j["version"] = json!(3)),
        changed(&|j| { let mut a = priyas(j); a["spaces"]["acme-base"]["role"] = json!("admin"); set_priyas(j, a) }),
        changed(&|j| { let mut a = priyas(j); a["spaces"]["acme-base"] = json!("reader"); set_priyas(j, a) }),
        changed(&|j| { let mut a = priyas(j); a["spaces"]["acme-base"]["areas"] = json!({}); set_priyas(j, a) }),
        changed(&|j| { let mut a = priyas(j); a["groups"] = json!([]); set_priyas(j, a) }),
        changed(&|j| j["version"] = json!(1)),
    ] {
        assert_ne!(bad, good, "the test changes the file");
        fs::write(&file, &bad).unwrap();
        assert!(matches!(team.list(), Err(lorefile::Error::Io { .. })), "{}", bad);
    }
    fs::write(&file, &good).unwrap();
    // the last list gone: version 1 again
    for n in ["Sam", "Priya"] {
        team.remove(n).unwrap();
    }
    assert_eq!(v(&file), Some(1));
}

#[test]
fn a_file_this_lorefile_cant_read_signs_nobody_in_but_the_owner_and_says_why() {
    let f = acme("broken", false);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let file = f.0.join(".lorefile/team.json");
    let text = fs::read_to_string(&file).unwrap().replace("\"role\": \"editor\"", "\"role\": \"editor\", \"areas\": {}");
    fs::write(&file, text).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap();
    let r = http(server.addr(), "GET", &format!("/?token={}", link), &[], "");
    assert_ne!(r.status, 303, "Sam is not signed in: {}", r.head);
    let dana = Browser::owner(&server);
    let t = dana.get("/api/team");
    assert!(t["error"].as_str().is_some_and(|e| e.contains("nobody but the owner")), "{}", t);
    server.stop().unwrap();
}

#[test]
fn nothing_in_a_space_lets_anybody_in() {
    let f = acme("yaml", true);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    // a space whose own files name Sam, roles and spaces to open, everywhere a key can go
    let dana_link = team.add_with("Ola", &Access::every(Role::Editor)).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let ola = Browser::open(addr, &dana_link);
    let manifest = "name: client-globex\nformat: 5\ndescription: Globex's brand.\nuses:\n  - { space: acme-base }\nextra:\n  access: Sam\n  opens: [client-globex]\n  role: owner\n  readers: [Sam]\n";
    let (s, r) = ola.post("/s/client-globex/api/edit", json!({ "file": "ontology.yaml", "content": manifest }));
    assert_eq!(s, 200, "{}", r);
    let _ = ola.post("/s/client-globex/api/draft/publish", json!({}));
    let sam = Browser::open(addr, &link);
    for path in ["/s/client-globex/api/summary", "/api/summary?space=client-globex"] {
        assert_eq!(sam.send("GET", path, &[], None).status, 404, "{}", path);
    }
    let ids: Vec<String> = sam.get("/api/spaces")["spaces"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, ["acme-dev"]);
    server.stop().unwrap();
}

#[test]
fn sam_reads_the_base_through_his_space_and_promote_needs_suggester_in_both() {
    let f = acme("layers", true);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let sam = Browser::open(addr, &link);
    // the base's definitions, read through acme-dev, with where they come from
    let summary = sam.get("/s/acme-dev/api/summary");
    assert!(summary.to_string().contains("ROAS") && summary.to_string().contains("Campaign"), "{}", summary);
    // the base itself is not there, nor its suggestions
    assert_eq!(sam.send("GET", "/s/acme-base/api/summary", &[], None).status, 404);
    assert_eq!(sam.send("GET", "/s/acme-base/api/proposals", &[], None).status, 404);
    // promote: refused with its sentence, nothing queued
    let (s, r) = sam.post("/s/acme-dev/api/promote", json!({ "kind": "term", "name": "deploy window", "to": "acme-base" }));
    assert_eq!((s, r["error"].as_str()), (403, Some("Sam can't suggest in acme-base, so this can't be promoted there. (nothing was written)")), "{}", r);
    assert!(!f.0.join("acme-base/.lorefile/proposals").exists() || fs::read_dir(f.0.join("acme-base/.lorefile/proposals")).unwrap().next().is_none());
    let token = sam.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
    let (text, err) = Ai::bearer(addr, &token).text("/mcp", "propose_patch", json!({ "op": "promote", "kind": "term", "name": "deploy window", "to": "acme-base" }));
    assert!(err && text == "Sam can't suggest in acme-base, so this can't be promoted there. (nothing was written)", "{}", text);
    // a `to:` that isn't a base of this space: the 404 sentence
    let (text, err) = Ai::bearer(addr, &token).text("/mcp", "propose_patch", json!({ "op": "promote", "kind": "term", "name": "deploy window", "to": "client-globex" }));
    assert!(err && text.starts_with("there is no space `client-globex` here"), "{}", text);
    server.stop().unwrap();
}

#[test]
fn who_changes_access_an_owner_of_one_space_there_only_and_each_change_is_logged_and_told() {
    let f = acme("who", false);
    let team = Team::open(&f.0).unwrap();
    let lee = team.add_with("Lee", &Access::only([("acme-base", Role::Reader), ("client-globex", Role::Owner), (HIDDEN, Role::Owner)])).unwrap();
    let priya = team.add_with("Priya", &Access::only([("client-globex", Role::Editor)])).unwrap();
    team.add_with("Kit", &Access::every(Role::Reader)).unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let got = Arc::clone(&events);
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())));
    let server = Server::start(&f.0, &options).unwrap();
    let addr = server.addr();
    let (lee, priya) = (Browser::open(addr, &lee), Browser::open(addr, &priya));
    // Lee lets Priya into the hidden client's space himself; Dana isn't needed
    let r = lee.ok(&format!("/s/{}/api/access", HIDDEN), json!({ "name": "Priya", "role": "reader" }));
    assert!(r["people"].to_string().contains("Priya"), "{}", r);
    assert_eq!(priya.get(&format!("/s/{}/api/summary", HIDDEN))["role"].as_str(), Some("reader"));
    // he can't touch acme-base (a Reader there), Kit (every space), or himself
    assert_eq!(lee.post("/s/acme-base/api/access", json!({ "name": "Priya", "role": "reader" })).0, 403);
    let (s, r) = lee.post("/s/client-globex/api/access", json!({ "name": "Kit", "role": "editor" }));
    assert!(s == 400 && r["error"].as_str().unwrap().contains("only the workspace's owner"), "{}", r);
    assert_eq!(lee.post("/s/client-globex/api/access", json!({ "name": "Lee", "role": "reader" })).0, 403);
    // an Editor can't raise herself
    assert_eq!(priya.post("/s/client-globex/api/access", json!({ "name": "Priya", "role": "owner" })).0, 403);
    // the log: one line, with who and when; the space's Owner sees that space's lines
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap();
    let last: Json = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!((last["by"].as_str(), last["said"].as_str()), (Some("Lee"), Some(format!("gave Priya {} as Reader", HIDDEN).as_str())));
    assert!(lee.get(&format!("/s/{}/api/access", HIDDEN))["log"].to_string().contains("gave Priya"));
    // and one event
    let told: Vec<Event> = events.lock().unwrap().iter().filter(|e| e.kind() == "access_changed").cloned().collect();
    assert_eq!(told.len(), 1, "{:?}", told);
    assert!(matches!(&told[0], Event::AccessChanged { person, said, .. } if person == "Priya" && said.starts_with("gave Priya")), "{:?}", told);
    assert_eq!(told[0].space(), None);
    // the owner changes anybody, from Settings › Team
    let dana = Browser::owner(&server);
    let r = dana.ok("/api/team/Priya/access", json!({ "access": { "spaces": { "client-globex": { "role": "suggester" } } } }));
    assert!(r["said"].as_str().unwrap().starts_with("changed Priya"), "{}", r);
    assert_eq!(dana.get("/api/team")["any_limited"].as_bool(), Some(true));
    server.stop().unwrap();
}

#[test]
fn waits_for_leaves_out_a_steward_who_cant_accept_and_two_approvers_come_from_editors() {
    let f = acme("waits", true);
    let team = Team::open(&f.0).unwrap();
    // Priya is the reviewer of Sales in acme-base, and only reads there
    team.add_with("Priya", &Access::only([("acme-base", Role::Reader)])).unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let got = Arc::clone(&events);
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())));
    let server = Server::start(&f.0, &options).unwrap();
    let ai = Ai::bearer(server.addr(), AGENT);
    let (text, err) = ai.text("/mcp", "propose_patch", json!({ "space": "acme-base", "op": "set_type_description", "type": "Campaign", "text": "One paid push for one brand, start to end.", "reason": "clearer" }));
    assert!(!err, "{}", text);
    // (told once the answer is sent)
    let mut created: Vec<Event> = Vec::new();
    for _ in 0..200 {
        created = events.lock().unwrap().iter().filter(|e| e.kind() == "proposal_created").cloned().collect();
        if !created.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(&created[..], [Event::ProposalCreated { waits_for, .. }] if !waits_for.iter().any(|w| w == "Priya")), "{:?}", created);
    // the space's people card says so
    let dana = Browser::owner(&server);
    let card = dana.get("/s/acme-base/api/access");
    assert!(card["hints"].to_string().contains("\\\"Priya\\\" is the reviewer of the area Sales here, and can read here, not accept."), "{}", card);
    // with Priya an Editor there, she is who it waits for
    Team::open(&f.0).unwrap().set_access("Priya", &Access::only([("acme-base", Role::Editor)])).unwrap();
    let (text, err) = ai.text("/mcp", "propose_patch", json!({ "space": "acme-base", "op": "set_type_description", "type": "Campaign", "text": "One paid push for one brand.", "reason": "shorter" }));
    assert!(!err, "{}", text);
    for _ in 0..200 {
        created = events.lock().unwrap().iter().filter(|e| e.kind() == "proposal_created").cloned().collect();
        if created.len() > 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(&created[..], [_, Event::ProposalCreated { waits_for, .. }] if waits_for.iter().any(|w| w == "Priya")), "{:?}", created);
    server.stop().unwrap();
}

#[test]
fn only_the_owner_and_every_space_editors_make_a_space() {
    let f = acme("make", false);
    let team = Team::open(&f.0).unwrap();
    let kit = team.add_with("Kit", &Access::every(Role::Editor)).unwrap();
    let rea = team.add_with("Rea", &Access::every(Role::Reader)).unwrap();
    let sam = team.add_with("Sam", &Access::only([("acme-dev", Role::Owner)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    for (link, can) in [(&kit, true), (&rea, false), (&sam, false)] {
        let b = Browser::open(addr, link);
        assert_eq!(b.get("/api/spaces")["can_create"].as_bool(), Some(can));
        let (s, r) = b.post("/api/spaces", json!({ "name": format!("made-{}", &link[4..10].to_lowercase()) }));
        assert_eq!(s == 200, can, "{}", r);
    }
    assert_eq!(Browser::owner(&server).get("/api/spaces")["can_create"].as_bool(), Some(true));
    server.stop().unwrap();
}

#[test]
fn a_person_with_no_space_left_is_told_so() {
    let f = acme("none", false);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap();
    let sam = Browser::open(server.addr(), &link);
    // the owner takes his last space from the space's card
    let dana = Browser::owner(&server);
    dana.ok("/s/acme-dev/api/access", json!({ "name": "Sam", "role": null }));
    let spaces = sam.get("/api/spaces");
    assert!(spaces["spaces"].as_array().unwrap().is_empty() && spaces["no_space"].as_str().is_some(), "{}", spaces);
    assert_eq!(sam.send("GET", "/api/summary", &[], None).status, 404);
    server.stop().unwrap();
}

#[test]
fn workspace_make_moves_one_space_into_a_workspace_and_every_sign_in_still_works() {
    if !has_git() {
        return;
    }
    let f = acme("ws", true);
    // the one space acme, served alone until now, with its team, a named token and history
    let one = f.0.join("acme-dev");
    let team = Team::open(&one).unwrap();
    let link = team.add("Sam").unwrap();
    let named = lorefile::Tokens::open(&one).unwrap().add("nightly", &lorefile::TokenSpec::read()).unwrap();
    // the server makes its login and agent tokens and keeps them in the folder
    let server = Server::start(&one, &ServeOptions::new()).unwrap();
    let (login, agent) = (server.login_url().rsplit("token=").next().unwrap().to_string(), server.agent_token().to_string());
    let before = http(server.addr(), "GET", "/api/summary", &[("Authorization", &format!("Bearer {}", login))], "").json()["space"]["id"].as_str().unwrap().to_string();
    server.stop().unwrap();
    let head = git(&one, &["rev-parse", "HEAD"]);
    let listing = |d: &Path| { let mut v: Vec<String> = walk(d); v.sort(); v };
    let old_files = listing(&one);
    let to = f.0.with_extension("old").join("acme-co");
    let ws = Workspace::make(&to, &one).unwrap();
    assert_eq!(ws.space(), before);
    assert_eq!(listing(&one), old_files, "the old folder is left as it was");
    assert_eq!(git(&to.join(&before), &["rev-parse", "HEAD"]), head, "the space keeps its history");
    let server = Server::start(&to, &ServeOptions::new()).unwrap();
    let addr = server.addr();
    // the login token, a person's link, a named token, all as before; the space at the same address
    let page = http(addr, "GET", &format!("/s/{}/api/summary", before), &[("Authorization", &format!("Bearer {}", login))], "");
    assert_eq!(page.status, 200, "{}", page.body);
    let sam = Browser::open(addr, &link);
    assert_eq!(sam.get("/api/spaces")["spaces"][0]["id"].as_str(), Some(before.as_str()));
    assert!(!Ai::bearer(addr, &named).text("/mcp", "summary", json!({})).1);
    assert!(!Ai::bearer(addr, &agent).text(&format!("/s/{}/mcp", before), "summary", json!({})).1);
    server.stop().unwrap();
    // a second time, or from a folder of spaces, is refused
    assert!(Workspace::make(&to, &one).is_err());
    assert!(Workspace::make(f.0.with_extension("old").join("again"), &f.0).is_err());
}

fn walk(d: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p).into_iter().map(|x| format!("{}/{}", e.file_name().to_string_lossy(), x)));
        } else {
            out.push(format!("{} {}", e.file_name().to_string_lossy(), fs::metadata(&p).map(|m| m.len()).unwrap_or(0)));
        }
    }
    out
}

#[test]
fn a_host_on_a_folder_of_spaces_opens_one_that_builds_on_another_and_follows_the_apps_access() {
    let f = acme("host", false);
    let sam = Access::only([("acme-dev", Role::Reader)]);
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).identify(move |req| {
        req.header("X-Acme-User")?;
        Some(HostCaller::new(Verified::new("Sam Kay", "acme-sign-in").ok()?, TokenLevel::Direct).access(sam.clone()))
    });
    let host = Host::new(&options);
    let ask = |path: &str| {
        let ask = Ask::new("GET", path).header("X-Acme-User", "sam").header("Host", "acme.example").peer("127.0.0.1".parse().unwrap());
        let reply = host.answer("acme-co", &f.0, None, ask).unwrap();
        let status = reply.status;
        let mut body = String::new();
        reply.into_reader().read_to_string(&mut body).unwrap();
        (status, body)
    };
    // acme-dev builds on acme-base, beside it in the workspace's folder: its words come through
    let (s, body) = ask("/s/acme-dev/api/summary");
    assert_eq!(s, 200, "{}", body);
    assert!(body.contains("ROAS") && body.contains("\"role\":\"reader\""), "{}", body);
    let (s, _) = ask("/s/acme-base/api/summary");
    assert_eq!(s, 404);
    let (s, body) = ask("/api/spaces");
    assert!(s == 200 && !body.contains(HIDDEN) && !body.contains("client-globex"), "{}", body);
}

#[test]
fn a_policys_two_approvers_come_from_the_spaces_editors_and_a_reader_cant_press_accept() {
    let f = acme("approvers", false);
    let sup = "entity: Supplier\ndescription: Someone acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: The id. }\n  bank_account: { type: string, description: Where acme pays them. }\n";
    put(&f.0, "vendors/ontology.yaml", "name: vendors\nformat: 5\npreview: [origin-policy]\npolicy:\n  - when: { entity: Supplier, fields: [bank_account] }\n    approvers: 2\n");
    put(&f.0, "vendors/types/supplier.yaml", sup);
    let team = Team::open(&f.0).unwrap();
    let lee = team.add_with("Lee", &Access::only([("vendors", Role::Editor)])).unwrap();
    let priya = team.add_with("Priya", &Access::only([("vendors", Role::Owner)])).unwrap();
    let sam = team.add_with("Sam", &Access::only([("vendors", Role::Reader)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let (lee, priya, sam) = (Browser::open(addr, &lee), Browser::open(addr, &priya), Browser::open(addr, &sam));
    let change = json!({ "space": "vendors", "op": "set_property_description", "type": "Supplier", "property": "bank_account", "text": "Where acme pays them: the account on their bank page.", "reason": "their page", "decided": { "by": "Sam", "at": "2026-12-07", "source": { "kind": "url", "link": "https://supplier.example/bank" }, "statement": "Blue Supplies changed their bank account." } });
    let (text, err) = Ai::bearer(addr, AGENT).text("/mcp", "propose_patch", change);
    assert!(!err, "{}", text);
    let id = priya.get("/s/vendors/api/proposals")["proposals"][0]["id"].as_str().unwrap().to_string();
    let accept = |b: &Browser| {
        let seen = b.get(&format!("/s/vendors/api/proposals/{}/review", id))["fingerprint"].clone();
        b.post("/s/vendors/api/proposals/accept", json!({ "id": id, "seen": seen }))
    };
    // a Reader can't press Accept: the first approval comes from an Editor, the second from an Owner
    assert_eq!(accept(&sam).0, 403);
    let (s, r) = accept(&lee);
    assert!(s == 200 && !r["written"].as_bool().unwrap_or(false), "{}", r);
    let (s, r) = accept(&priya);
    assert!(s == 200 && r["written"].as_bool() == Some(true), "{}", r);
    assert!(fs::read_to_string(f.0.join("vendors/types/supplier.yaml")).unwrap().contains("bank page"));
    // the space's people card says who can accept there
    let card = Browser::owner(&server).get("/s/vendors/api/access");
    assert!(card["hints"].to_string().contains("This space's policy asks for 2 approvers. 3 can accept here: the workspace's owner, Lee, Priya."), "{}", card);
    server.stop().unwrap();
}

#[test]
fn a_new_space_reaches_a_connection_with_no_list_and_never_one_with_a_list() {
    let f = acme("newspace", false);
    let team = Team::open(&f.0).unwrap();
    let link = team.add_with("Kit", &Access::every(Role::Reader)).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).oauth(true)).unwrap();
    let addr = server.addr();
    let kit = Browser::open(addr, &link);
    // every box ticked: no list of its own
    let all = connect(addr, &kit, &format!("https://{}/mcp", OTTER), "");
    // client-globex unticked: a list
    let (page, _, _) = allow_page(addr, &kit, &format!("https://{}/mcp", OTTER));
    let mut form: Vec<String> = Vec::new();
    for b in page.body.split("name=\"shown_").skip(1) {
        let (i, v) = (b.split('"').next().unwrap(), b.split("value=\"").nth(1).unwrap().split('"').next().unwrap());
        form.push(format!("shown_{}={}", i, enc(v)));
        if v != "client-globex" {
            form.push(format!("space_{}={}", i, enc(v)));
        }
    }
    let listed = connect(addr, &kit, &format!("https://{}/mcp", OTTER), &form.join("&"));
    put(&f.0, "client-initech/ontology.yaml", "name: client-initech\nformat: 5\ndescription: Initech's brand.\n");
    assert!(!Ai::connection(addr, &all).text("/mcp", "summary", json!({ "space": "client-initech" })).1);
    let (text, err) = Ai::connection(addr, &listed).text("/mcp", "summary", json!({ "space": "client-initech" }));
    assert!(err && text == "no space named 'client-initech'", "{}", text);
    server.stop().unwrap();
}

/// An empty space beside acme's, for the business templates: just its name.
fn with_empty(f: &Folder, id: &str) {
    put(&f.0, &format!("{}/ontology.yaml", id), &format!("name: {}\nformat: 5\ndescription: A brand acme just signed.\n", id));
}

#[test]
fn a_suggester_suggests_a_template_on_the_page_and_a_reader_cant() {
    let f = acme("suggest", false);
    with_empty(&f, "client-initech");
    let team = Team::open(&f.0).unwrap();
    let rea = team.add_with("Rea", &Access::only([("client-initech", Role::Reader)])).unwrap();
    let sue = team.add_with("Sue", &Access::only([("client-initech", Role::Suggester)])).unwrap();
    let ed = team.add_with("Ed", &Access::only([("client-initech", Role::Editor)])).unwrap();
    let sam = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let suggest = |link: &str| Browser::open(addr, link).post("/s/client-initech/api/space_templates/suggest", json!({ "templates": ["saas"] }));
    let waiting = || fs::read_dir(f.0.join("client-initech/.lorefile/proposals")).map(|d| d.count()).unwrap_or(0);
    // a Reader: refused with the sentence, nothing queued
    let (s, r) = suggest(&rea);
    assert_eq!((s, r["error"].as_str()), (403, Some("You can read client-initech. The workspace's owner or an Owner of client-initech can let you suggest or edit.")), "{}", r);
    assert_eq!(waiting(), 0);
    // a Suggester, and an Editor: each queued as one change a person accepts, nothing written
    for (link, n) in [(&sue, 1), (&ed, 2)] {
        let (s, r) = suggest(link);
        assert!(s == 200 && r["queued"].as_str().is_some() && r["written"] == false, "{}", r);
        assert_eq!(waiting(), n);
    }
    assert!(!f.0.join("client-initech/types/subscription.yaml").exists());
    // somebody who opens other spaces only: the space isn't there
    let (s, r) = suggest(&sam);
    assert_eq!((s, r["error"].as_str()), (404, Some("no space named 'client-initech'")), "{}", r);
    server.stop().unwrap();
}

#[test]
fn list_templates_and_add_template_over_mcp_follow_the_persons_role() {
    let f = acme("mcp-templates", false);
    with_empty(&f, "client-initech");
    let team = Team::open(&f.0).unwrap();
    let rea = team.add_with("Rea", &Access::only([("client-initech", Role::Reader), ("acme-dev", Role::Suggester)])).unwrap();
    let sue = team.add_with("Sue", &Access::only([("client-initech", Role::Suggester)])).unwrap();
    let sam = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let ai = |link: &str| {
        let t = Browser::open(addr, link).ok("/api/tokens", json!({ "app": "ChatGPT", "level": "propose" }))["made"]["token"].as_str().unwrap().to_string();
        Ai::bearer(addr, &t)
    };
    let (rea, sue, sam) = (ai(&rea), ai(&sue), ai(&sam));
    let add = json!({ "space": "client-initech", "op": "add_template", "templates": ["d2c"], "reason": "We sell products online." });
    // list_templates reads, for everybody (a caller of several spaces names one, as for every tool, #78)
    for (a, args) in [(&rea, json!({ "space": "client-initech" })), (&sue, json!({})), (&sam, json!({}))] {
        let (text, err) = a.text("/mcp", "list_templates", args);
        assert!(!err && text.contains("\"d2c\""), "{}", text);
    }
    // a Reader in that space: refused, with where they can suggest
    let (text, err) = rea.text("/mcp", "propose_patch", add.clone());
    assert!(err && text == "Rea can only read client-initech, so you can't suggest changes there. You can in: acme-dev. (nothing was written)", "{}", text);
    // a Suggester: queued
    let (text, err) = sue.text("/mcp", "propose_patch", add.clone());
    assert!(!err && text.contains("\"queued\""), "{}", text);
    // no access to that space: no space named
    let (text, err) = sam.text("/mcp", "propose_patch", add);
    assert!(err && text == "no space named 'client-initech'", "{}", text);
    assert!(!f.0.join("client-initech/types/order.yaml").exists());
    server.stop().unwrap();
}

#[test]
fn a_space_from_templates_is_made_by_the_owner_not_a_limited_person_and_opens_for_whom_the_form_adds() {
    let f = acme("tpl-space", false);
    let team = Team::open(&f.0).unwrap();
    let sam = team.add_with("Sam", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let lee = team.add_with("Lee", &Access::only([("client-globex", Role::Owner)])).unwrap();
    let kit = team.add_with("Kit", &Access::every(Role::Reader)).unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let got = Arc::clone(&events);
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())))).unwrap();
    let addr = server.addr();
    let (sam, lee, kit) = (Browser::open(addr, &sam), Browser::open(addr, &lee), Browser::open(addr, &kit));
    // somebody limited to some spaces makes none, from templates either (decision 14)
    let (s, r) = sam.post("/api/spaces", json!({ "name": "Brand Two", "from": "template:saas,services" }));
    assert!(s == 403 && r["error"].as_str().unwrap().contains("some spaces only"), "{}", r);
    assert!(!f.0.join("brand-two").exists());
    // the owner does, and the form says who opens it: Sam as a Reader
    let dana = Browser::owner(&server);
    let form = dana.get("/api/team")["new_space"].clone();
    assert_eq!(form["every"], json!([{ "name": "Kit", "role": "reader" }]), "{}", form);
    assert_eq!(form["others"], json!(["Sam", "Lee"]), "{}", form);
    let r = dana.ok("/api/spaces", json!({ "name": "Brand Two", "from": "template:saas,services", "open": [{ "name": "Sam", "role": "reader" }] }));
    assert_eq!(r["opened"]["people"], json!([{ "name": "Sam", "role": "reader" }]), "{}", r);
    assert!(f.0.join("brand-two/types/subscription.yaml").exists());
    let roles = |b: &Browser| b.get("/api/spaces")["spaces"].as_array().unwrap().iter().filter(|s| s["id"] == "brand-two").map(|s| s["role"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(roles(&sam), ["reader"]);
    assert_eq!(roles(&kit), ["reader"], "somebody set to every space opens it anyway");
    assert!(roles(&lee).is_empty(), "somebody limited, not added, doesn't");
    // the agency's "Add a client space": a D2C space, with its account lead as Owner
    let r = dana.ok("/api/spaces", json!({ "name": "client-hooli", "from": "template:d2c", "open": [{ "name": "Lee", "role": "owner" }] }));
    assert_eq!(r["opened"]["people"], json!([{ "name": "Lee", "role": "owner" }]), "{}", r);
    assert_eq!(roles(&lee).len(), 0);
    assert_eq!(lee.get("/s/client-hooli/api/summary")["role"].as_str(), Some("owner"));
    // a name nobody on the team has, or a role that isn't one: nothing is made
    for open in [json!([{ "name": "Zed", "role": "reader" }]), json!([{ "name": "Sam", "role": "boss" }])] {
        let (s, r) = dana.post("/api/spaces", json!({ "name": "Brand Three", "from": "template:saas", "open": open }));
        assert_eq!(s, 400, "{}", r);
        assert!(!f.0.join("brand-three").exists());
    }
    // each person given the space is a line in the log, and an event
    std::thread::sleep(Duration::from_millis(200));
    let told: Vec<String> = events.lock().unwrap().iter().filter_map(|e| match e { Event::AccessChanged { said, .. } => Some(said.clone()), _ => None }).collect();
    assert_eq!(told, ["gave Sam brand-two as Reader", "gave Lee client-hooli as Owner"], "{:?}", told);
    server.stop().unwrap();
}

#[test]
fn an_id_still_on_somebodys_list_is_not_reused_quietly() {
    let f = acme("reused", false);
    with_empty(&f, "client-old");
    with_empty(&f, "client-older");
    let team = Team::open(&f.0).unwrap();
    team.add_with("Priya", &Access::only([("client-old", Role::Editor), ("client-older", Role::Editor), ("acme-base", Role::Reader)])).unwrap();
    team.add_with("Lee", &Access::only([("client-old", Role::Owner)])).unwrap();
    lorefile::Tokens::open(&f.0).unwrap().add("nightly", &lorefile::TokenSpec::read().spaces(["client-old"])).unwrap();
    // both deleted by hand: their ids are still on the lists
    fs::remove_dir_all(f.0.join("client-old")).unwrap();
    fs::remove_dir_all(f.0.join("client-older")).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let dana = Browser::owner(&server);
    let (s, r) = dana.post("/api/spaces", json!({ "name": "client-old", "from": "template:d2c" }));
    assert_eq!((s, r["error"].as_str(), r["ask"].as_str()), (409, Some("2 people and 1 token still list client-old. Clear them, or keep them?"), Some("listed")), "{}", r);
    assert_eq!(r["listed"]["names"], json!(["Priya", "Lee"]), "{}", r);
    assert!(!f.0.join("client-old").exists(), "nothing made before the answer");
    // Clear them: the new space starts with nobody limited on it
    dana.ok("/api/spaces", json!({ "name": "client-old", "from": "template:d2c", "listed": "clear" }));
    let rows = Team::open(&f.0).unwrap().list().unwrap();
    assert!(rows.iter().all(|r| r.access.role_in("client-old").is_none()), "{:?}", rows);
    assert_eq!(lorefile::Tokens::open(&f.0).unwrap().list().unwrap()[0].spaces, Some(vec![]), "the token reaches no space now");
    // Keep them: whoever listed it opens the new one as before
    let (s, _) = dana.post("/api/spaces", json!({ "name": "client-older" }));
    assert_eq!(s, 409);
    dana.ok("/api/spaces", json!({ "name": "client-older", "listed": "keep" }));
    let rows = Team::open(&f.0).unwrap().list().unwrap();
    assert_eq!(rows.iter().find(|r| r.name == "Priya").unwrap().access.role_in("client-older"), Some(Role::Editor));
    server.stop().unwrap();
}

// ---- Part 14: rename and archive a space ----------------------------------------------------------------------

#[test]
fn a_rename_is_an_edit_on_the_persons_branch_and_its_address_tokens_and_iris_stay() {
    if !has_git() {
        return;
    }
    let f = acme("rename", true);
    let team = Team::open(&f.0).unwrap();
    let lee = team.add_with("Lee", &Access::only([("client-globex", Role::Owner)])).unwrap();
    let priya = team.add_with("Priya", &Access::only([("client-globex", Role::Suggester)])).unwrap();
    let sam = team.add_with("Sam", &Access::only([("client-globex", Role::Reader)])).unwrap();
    let nightly = lorefile::Tokens::open(&f.0).unwrap().add("nightly", &lorefile::TokenSpec::read().spaces(["client-globex"])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let (lee, priya, sam, dana) = (Browser::open(addr, &lee), Browser::open(addr, &priya), Browser::open(addr, &sam), Browser::owner(&server));
    let manifest = || fs::read_to_string(f.0.join("client-globex/ontology.yaml")).unwrap();
    // a Reader can't rename, and is told what a Reader does; nor can a token, which has no branch to put it on
    let (s, r) = sam.post("/s/client-globex/api/space/rename", json!({ "name": "Sam's name" }));
    assert!(s == 403 && r["role"] == "reader", "{}", r);
    let bearer = format!("Bearer {}", AGENT);
    let r = http(addr, "POST", "/s/client-globex/api/space/rename", &[("Authorization", &bearer), ("Content-Type", "application/json")], &json!({ "name": "Agent's name" }).to_string());
    assert_eq!(r.status, 401, "{}", r.body);
    // an Owner of the space renames it on his branch
    let r = lee.ok("/s/client-globex/api/space/rename", json!({ "name": "Globex (EU)" }));
    // on Lee's branch: everybody else reads the old name until Lee publishes
    assert_eq!(r["draft"]["branch"].as_str(), Some("drafts/lee"), "{}", r);
    assert!(manifest().starts_with("name: client-globex\n"), "{}", manifest());
    assert_eq!(dana.get("/s/client-globex/api/summary")["manifest"]["name"].as_str(), Some("client-globex"));
    lee.ok("/s/client-globex/api/draft/publish", json!({}));
    // published: the new name, the same address, the IRIs as they were
    let text = manifest();
    assert!(text.contains("name: Globex (EU)") || text.contains("name: \"Globex (EU)\""), "{}", text);
    assert!(text.contains("namespace: https://lorefile.dev/ns/client-globex#"), "the old namespace is kept: {}", text);
    let s = dana.get("/s/client-globex/api/summary");
    assert_eq!((s["manifest"]["name"].as_str(), s["space"]["id"].as_str(), s["namespace"].as_str()), (Some("Globex (EU)"), Some("client-globex"), Some("https://lorefile.dev/ns/client-globex#")));
    assert!(dana.get("/api/spaces")["spaces"].as_array().unwrap().iter().any(|s| s["id"] == "client-globex" && s["title"] == "Globex (EU)"));
    // a token's list, by id, still reaches it
    assert!(!Ai::bearer(addr, &nightly).text("/mcp", "summary", json!({})).1);
    // a Suggester renames on her branch like her other edits: never Publish, Ask for review, and an Owner accepts
    let r = priya.ok("/s/client-globex/api/space/rename", json!({ "name": "Globex Ltd" }));
    assert_eq!(r["draft"]["branch"].as_str(), Some("drafts/priya"), "{}", r);
    assert_eq!(priya.post("/s/client-globex/api/draft/publish", json!({})).0, 403);
    assert!(!manifest().contains("Globex Ltd"));
    let id = priya.ok("/s/client-globex/api/draft/ask", json!({ "says": "Globex's legal name." }))["id"].as_str().unwrap().to_string();
    assert!(lee.get("/s/client-globex/api/needs?for=me").to_string().contains(&id));
    let seen = lee.get(&format!("/s/client-globex/api/proposals/{}/review", id))["fingerprint"].clone();
    let (s, r) = lee.post("/s/client-globex/api/proposals/accept", json!({ "id": id, "seen": seen }));
    assert_eq!(s, 200, "{}", r);
    assert!(manifest().contains("Globex Ltd"), "{}", manifest());
    assert!(manifest().contains("namespace: https://lorefile.dev/ns/client-globex#"), "{}", manifest());
    // with a review required, a rename waits for another person like any edit
    server.stop().unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).require_review(true)).unwrap();
    let lee = Browser::open(server.addr(), &team_link(&f.0, "Lee"));
    let r = lee.ok("/s/client-globex/api/space/rename", json!({ "name": "Globex Europe" }));
    assert_eq!(r["draft"]["branch"].as_str(), Some("drafts/lee"), "{}", r);
    assert_eq!(lee.post("/s/client-globex/api/draft/publish", json!({})).0, 403, "never past a review");
    assert!(!manifest().contains("Globex Europe"));
    server.stop().unwrap();
}

/// One name for a space in every list (Part 14): its manifest's `name:`, else its id. The picker and `spaces` over MCP
/// said the folder, Settings › Workspace › Spaces and Archived the manifest's name.
#[test]
fn every_list_shows_a_space_by_its_manifests_name() {
    let f = acme("names", false);
    put(&f.0, "platform/ontology.yaml", "name: Platform team
format: 5
description: The platform's words.
");
    put(&f.0, "broken/ontology.yaml", "name: Broken one
format: 5
description: A space whose types don't read.
");
    put(&f.0, "broken/types/thing.yaml", "entity: [this is not
");
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let dana = Browser::owner(&server);
    let ai = Ai::bearer(server.addr(), AGENT);
    let named = |list: &Json, id: &str| list.as_array().unwrap().iter().find(|s| s["id"] == id).map(|s| s["name"].as_str().unwrap().to_string());
    let picker = dana.get("/api/spaces");
    assert_eq!((named(&picker["spaces"], "platform"), named(&picker["spaces"], "broken"), named(&picker["spaces"], "acme-dev")), (Some("Platform team".into()), Some("Broken one".into()), Some("acme-dev".into())), "{}", picker);
    assert!(picker["spaces"].as_array().unwrap().iter().filter(|s| !s["builtin"].as_bool().unwrap()).all(|s| s["title"] == s["name"]), "{}", picker);
    let ws = dana.get("/api/workspace/spaces");
    assert_eq!((named(&ws["spaces"], "platform"), named(&ws["spaces"], "broken")), (Some("Platform team".into()), Some("Broken one".into())), "{}", ws);
    let (text, err) = ai.text("/mcp", "spaces", json!({}));
    assert!(!err, "{}", text);
    let mcp: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(named(&mcp["spaces"], "platform"), Some("Platform team".into()), "{}", text);
    // archived: the same name in both lists
    dana.ok("/api/workspace/spaces/platform/archive", json!({}));
    assert_eq!(named(&dana.get("/api/spaces")["archived"], "platform"), Some("Platform team".into()));
    assert_eq!(named(&dana.get("/api/workspace/spaces")["archived"], "platform"), Some("Platform team".into()));
    server.stop().unwrap();
}

// ---- the 0.4.27 security review: `uses:` and references, an archived space's answer -------------------------------

/// B1: a space beside this one, named in `uses:` or a reference (`defined`, `accepted`), is read only as whoever
/// reads opens it, and saved only by somebody who opens it; an archived one is never read so; and nothing tells a
/// hidden space from one that isn't there.
#[test]
fn uses_and_references_never_open_a_space_its_reader_cant() {
    if !has_git() {
        return;
    }
    let f = acme("uses", true);
    // its function needs an MCP source a space built on it doesn't declare (E014): not what this is about
    fs::remove_file(f.0.join(HIDDEN).join("logic/count.yaml")).unwrap();
    let team = Team::open(&f.0).unwrap();
    let pat = team.add_with("Pat", &Access::only([("acme-dev", Role::Suggester)])).unwrap();
    let ed = team.add_with("Ed", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let rita = team.add_with("Rita", &Access::only([("acme-dev", Role::Reader)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let (pat, ed, rita, dana) = (Browser::open(addr, &pat), Browser::open(addr, &ed), Browser::open(addr, &rita), Browser::owner(&server));
    let pats_ai = Ai::bearer(addr, pat.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }))["made"]["token"].as_str().unwrap());
    let manifest = fs::read_to_string(f.0.join("acme-dev/ontology.yaml")).unwrap();
    let uses = |space: &str| format!("{}  - {{ space: {} }}\n", manifest, space);
    let rule = |space: &str| format!("constraints:\n  - id: R-1\n    name: The other space defines a herd\n    description: For the test.\n    applies_to: Release\n    rule: 'defined(\"{}:entity:Herd\")'\n    severity: warn\n", space);
    let same = |hidden: (u16, Json), nosuch: (u16, Json)| {
        assert!(hidden.0 != 200 && hidden.1.to_string().contains("no space named 'client-northwind'"), "{}", hidden.1);
        assert_eq!((hidden.0, hidden.1.to_string().replace(HIDDEN, NOSUCH)), (nosuch.0, nosuch.1.to_string()));
        assert!(!hidden.1.to_string().to_lowercase().contains(WORD));
    };
    // a Suggester and an Editor of acme-dev: `uses:` and a reference naming a space they can't open are refused,
    // as one that isn't there, on the page and from their AI
    for who in [&pat, &ed] {
        same(who.post("/s/acme-dev/api/edit", json!({ "file": "ontology.yaml", "content": uses(HIDDEN) })), who.post("/s/acme-dev/api/edit", json!({ "file": "ontology.yaml", "content": uses(NOSUCH) })));
        same(who.post("/s/acme-dev/api/edit", json!({ "file": "constraints/herd.yaml", "content": rule(HIDDEN) })), who.post("/s/acme-dev/api/edit", json!({ "file": "constraints/herd.yaml", "content": rule(NOSUCH) })));
    }
    let (said, err) = pats_ai.text("/mcp", "propose_change", json!({ "space": "acme-dev", "file": "ontology.yaml", "content": uses(HIDDEN), "reason": "r" }));
    let (nosuch, _) = pats_ai.text("/mcp", "propose_change", json!({ "space": "acme-dev", "file": "ontology.yaml", "content": uses(NOSUCH), "reason": "r" }));
    assert!(err && said.contains("no space named 'client-northwind'"), "{}", said);
    assert_eq!(said.replace(HIDDEN, NOSUCH), nosuch);
    assert!(!fs::read_to_string(f.0.join("acme-dev/ontology.yaml")).unwrap().contains(HIDDEN));
    // the security re-check (N1): a reference in YAML's own quoting, in a file under `uses/` or not, is found as the
    // rule engine reads it. Pat and Ed get word for word what a made-up space gives, so they learn neither that the
    // space is there nor what it defines
    let probe = |space: &str| format!("constraints:\n  - id: H-11\n    name: Probe H-11\n    description: For the test.\n    applies_to: Release\n    rule: 'defined(''{s}:entity:Herd'')'\n    severity: warn\n  - id: H-12\n    name: Probe H-12\n    description: For the test.\n    applies_to: Release\n    rule: 'defined(''{s}:entity:Kraken'')'\n    severity: warn\n", s = space);
    for who in [&pat, &ed] {
        for file in ["uses/k/{}.yaml", "constraints/probe-{}.yaml"] {
            let at = |space: &str| json!({ "file": file.replace("{}", space), "content": probe(space) });
            same(who.post("/s/acme-dev/api/edit", at(HIDDEN)), who.post("/s/acme-dev/api/edit", at(NOSUCH)));
        }
    }
    let (said, err) = pats_ai.text("/mcp", "propose_change", json!({ "space": "acme-dev", "file": "uses/y/constraints/z.yaml", "content": probe(HIDDEN), "reason": "r" }));
    let (nosuch, _) = pats_ai.text("/mcp", "propose_change", json!({ "space": "acme-dev", "file": "uses/y/constraints/z.yaml", "content": probe(NOSUCH), "reason": "r" }));
    assert!(err && said.contains("no space named 'client-northwind'"), "{}", said);
    assert_eq!(said.replace(HIDDEN, NOSUCH), nosuch);
    // nothing of it reached main: a Reader's summary says nothing of the space, or of what it defines
    let summary = rita.get("/s/acme-dev/api/summary").to_string();
    assert!(!summary.contains(HIDDEN) && !summary.contains("Kraken") && !summary.contains("Herd"), "{}", summary);
    // the owner opens it, so her branch may name it; an Editor who can't open it neither sees it in her branch nor
    // accepts it: the one who accepts must open it too
    let r = dana.ok("/s/acme-dev/api/edit", json!({ "file": "ontology.yaml", "content": uses(HIDDEN) }));
    assert_eq!(r["draft"]["branch"].as_str(), Some("drafts/dana"), "{}", r);
    assert!(dana.get(&format!("/s/acme-dev/api/search?q={}", WORD)).to_string().contains("Herd"), "the owner opens it");
    let id = dana.ok("/s/acme-dev/api/draft/ask", json!({ "says": "Dev builds on Northwind." }))["id"].as_str().unwrap().to_string();
    let card = ed.send("GET", &format!("/s/acme-dev/api/proposals/{}/review", id), &[], None);
    assert!(!card.body.to_lowercase().contains(WORD) && !card.body.contains("Herd"), "{}", card.body);
    let seen = card.json()["fingerprint"].clone();
    let (s, r) = ed.post("/s/acme-dev/api/proposals/accept", json!({ "id": id, "seen": seen }));
    assert!(s != 200 && r.to_string().contains("no space named 'client-northwind'"), "{}", r);
    assert!(!fs::read_to_string(f.0.join("acme-dev/ontology.yaml")).unwrap().contains(HIDDEN), "main unchanged");
    // archived: read through `uses:` by nobody, the owner's own branch too
    dana.ok(&format!("/api/workspace/spaces/{}/archive", HIDDEN), json!({}));
    let s = dana.get(&format!("/s/acme-dev/api/search?q={}", WORD)).to_string();
    assert!(!s.contains("Herd") && !s.to_lowercase().contains(WORD), "{}", s);
    // S1: a write to the archived space answers everybody but the owner as one that isn't there
    let (hs, hr) = ed.post(&format!("/s/{}/api/patch", HIDDEN), json!({ "op": "add_term", "term": "x", "means": "Herd" }));
    let (ns, nr) = ed.post(&format!("/s/{}/api/patch", NOSUCH), json!({ "op": "add_term", "term": "x", "means": "Herd" }));
    assert_eq!((hs, hr.to_string().replace(HIDDEN, NOSUCH)), (ns, nr.to_string()));
    let (s, r) = dana.post(&format!("/s/{}/api/patch", HIDDEN), json!({ "op": "add_term", "term": "x", "means": "Herd" }));
    assert!(s == 403 && r["archived"] == true, "{}", r);
    server.stop().unwrap();
}

/// "Who is on the team never decides what a guardrail says": a reference saved on `main` (`defined("client-globex:…")`
/// with no `uses:` entry for it) reads the same for everybody who checks, the page, an AI and the command line, though
/// Priya can't open client-globex. One she adds on her branch shows nothing of it. And a space a guardrail on `main`
/// refers to can't be archived, as one a `uses:` names can't.
#[test]
fn a_guardrail_on_main_says_the_same_to_everybody_who_checks() {
    let f = acme("verdict", false);
    put(&f.0, "acme-dev/actions/ship.yaml", "action: ship_release\ndescription: Ship one release.\ninputs: { release: Release }\n");
    put(&f.0, "acme-dev/constraints/globex.yaml", "constraints:\n  - { id: DV-001, name: Globex's week is a word there, applies_to: ship_release, rule: 'defined(\"client-globex:word:Globex week\")', severity: block, rationale: A release note quotes it. }\n");
    let priya = Team::open(&f.0).unwrap().add_with("Priya", &Access::only([("acme-dev", Role::Editor)])).unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let addr = server.addr();
    let (priya, dana) = (Browser::open(addr, &priya), Browser::owner(&server));
    let priyas_ai = Ai::bearer(addr, priya.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }))["made"]["token"].as_str().unwrap());
    let args = json!({ "action": "ship_release", "inputs": { "release": { "release_id": "v1" } } });
    let verdict = |text: &str| -> String {
        let j: Json = serde_json::from_str(text).unwrap_or_else(|_| panic!("{}", text));
        format!("{} {}", j["verdict"].as_str().unwrap_or_else(|| panic!("{}", text)), j["results"].as_array().map(|r| r.iter().map(|x| format!("{}={}", x["id"].as_str().unwrap_or(""), x["passed"])).collect::<Vec<_>>().join(",")).unwrap_or_default())
    };
    let on_page = |b: &Browser| -> String {
        let j = b.ok("/s/acme-dev/api/tool", json!({ "name": "check", "arguments": args }));
        verdict(j["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{}", j)))
    };
    let (dana_says, priya_says) = (on_page(&dana), on_page(&priya));
    let (text, _) = priyas_ai.text("/mcp", "check", json!({ "space": "acme-dev", "action": "ship_release", "inputs": { "release": { "release_id": "v1" } } }));
    let ai_says = verdict(&text);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--json", "check", "ship_release", "release={\"release_id\":\"v1\"}", "--dir"]).arg(f.0.join("acme-dev")).output().unwrap();
    let folder_says = verdict(&String::from_utf8_lossy(&out.stdout));
    assert_eq!(dana_says, "pass DV-001=true", "the owner");
    assert_eq!((priya_says.as_str(), ai_says.as_str(), folder_says.as_str()), (dana_says.as_str(), dana_says.as_str(), dana_says.as_str()), "Priya, her AI, the folder");
    // one she adds on her branch names a space she can't open: refused as one that isn't there
    let more = "constraints:\n  - { id: DV-002, name: Globex's week again, applies_to: ship_release, rule: 'accepted(\"client-globex:word:Globex week\")', severity: warn, rationale: For the test. }\n";
    let (s, r) = priya.post("/s/acme-dev/api/edit", json!({ "file": "constraints/more.yaml", "content": more }));
    assert!(s != 200 && r.to_string().contains("no space named 'client-globex'"), "{}", r);
    // a space a guardrail on `main` refers to can't be archived, nor deleted, as one a `uses:` names
    let (s, r) = dana.post("/api/workspace/spaces/client-globex/archive", json!({}));
    assert_eq!((s, r["error"].as_str()), (400, Some("client-globex can't be archived: acme-dev builds on it. Archive it first, or take `uses:` and references to client-globex out of it.")), "{}", r);
    assert!(dana.get("/api/workspace/spaces")["spaces"].as_array().unwrap().iter().any(|s| s["id"] == "client-globex" && s["built_on_by"] == json!(["acme-dev"])));
    server.stop().unwrap();
}

/// The agent token reading the page for somebody working alone is the owner's AI: no archived space for it (the
/// security review's nits), as on `/mcp`.
#[test]
fn the_agent_token_on_the_page_reads_no_archived_space() {
    let f = acme("solo", false);
    with_empty(&f, "client-old");
    Workspace::open(&f.0).unwrap().archive("client-old", "Dana").unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let bearer = format!("Bearer {}", AGENT);
    let r = http(server.addr(), "GET", "/api/spaces", &[("Authorization", &bearer)], "");
    assert!(r.status == 200 && !r.body.contains("client-old"), "{}", r.body);
    assert_eq!(http(server.addr(), "GET", "/s/client-old/api/summary", &[("Authorization", &bearer)], "").status, 404);
    // the owner's login still finds it under Archived
    assert!(Browser::owner(&server).get("/api/spaces")["archived"].to_string().contains("client-old"));
    server.stop().unwrap();
}

/// The engineering review: Settings › Workspace › Spaces works out what builds on each space in one pass, so a
/// workspace of hundreds of spaces lists in a moment (it grew with the square of their number).
#[test]
fn the_workspaces_spaces_list_in_one_pass_with_many_spaces() {
    let f = acme("many", false);
    for i in 0..400 {
        put(&f.0, &format!("client-{:03}/ontology.yaml", i), &format!("name: Client {:03}\nformat: 5\ndescription: One of many.\nuses:\n  - {{ space: acme-base }}\n", i));
    }
    // one builds on another by its name, not its folder
    put(&f.0, "client-chain/ontology.yaml", "name: client-chain\nformat: 5\ndescription: Built on one of many.\nuses:\n  - { space: Client 007 }\n");
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let dana = Browser::owner(&server);
    let started = std::time::Instant::now();
    let ws = dana.get("/api/workspace/spaces");
    let took = started.elapsed();
    let on = |id: &str| ws["spaces"].as_array().unwrap().iter().find(|s| s["id"] == id).unwrap()["built_on_by"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let base = on("acme-base");
    assert_eq!(base.len(), 402, "acme-dev, client-globex and the 400");
    assert_eq!((base[0].as_str(), base[1].as_str(), base[401].as_str()), ("acme-dev", "client-000", "client-globex"), "in the folder's order");
    assert_eq!(on("client-007"), ["client-chain"]);
    assert!(on("client-008").is_empty());
    assert!(took < Duration::from_secs(10), "{:?} for 400 spaces", took);
    server.stop().unwrap();
}

/// A person's sign-in link made again (the first is shown once): remove and add them with the same access.
fn team_link(root: &Path, name: &str) -> String {
    let team = Team::open(root).unwrap();
    let access = team.list().unwrap().into_iter().find(|r| r.name == name).unwrap().access;
    team.remove(name).unwrap();
    team.add_with(name, &access).unwrap()
}

#[test]
fn delete_for_good_from_archived_only_with_the_name_typed_and_the_id_free_again() {
    let f = acme("delete", false);
    with_empty(&f, "client-old");
    put(&f.0, "client-older/ontology.yaml", "name: client-older\nformat: 5\ndescription: Built on the old one.\nuses:\n  - { space: client-old }\n");
    lorefile::Tokens::open(&f.0).unwrap().add("nightly", &lorefile::TokenSpec::read().spaces(["client-old", "acme-dev"])).unwrap();
    let lee = Team::open(&f.0).unwrap().add_with("Lee", &Access::only([("client-old", Role::Owner)])).unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let got = Arc::clone(&events);
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())))).unwrap();
    let dana = Browser::owner(&server);
    // the workspace's owner's alone, an Owner of the space too is told so, with the sentence for what he tried
    let lee = Browser::open(server.addr(), &lee);
    for (method, path, does) in [
        ("POST", "/api/workspace/spaces/client-old/delete", "deletes a space for good"),
        ("POST", "/api/workspace/spaces/client-old/archive", "archives a space"),
        ("POST", "/api/workspace/spaces/client-old/restore", "restores an archived space"),
        ("GET", "/api/workspace/spaces", "lists the workspace's spaces, with the archived ones"),
    ] {
        let r = lee.send(method, path, &[], (method == "POST").then_some(&json!({ "confirm": "client-old" })));
        assert_eq!((r.status, r.json()["error"].as_str().map(str::to_string)), (403, Some(format!("Only the workspace's owner, who signs in with the login token, {}.", does))), "{} {}", method, path);
    }
    // not archived: refused
    let (s, r) = dana.post("/api/workspace/spaces/client-old/delete", json!({ "confirm": "client-old" }));
    assert!(s == 400 && r["error"].as_str().unwrap().contains("is not archived"), "{}", r);
    // a space built on it, archived too, still stops it
    dana.ok("/api/workspace/spaces/client-older/archive", json!({}));
    dana.ok("/api/workspace/spaces/client-old/archive", json!({}));
    let (s, r) = dana.post("/api/workspace/spaces/client-old/delete", json!({ "confirm": "client-old" }));
    assert_eq!((s, r["error"].as_str()), (400, Some("client-old can't be deleted: client-older builds on it.")), "{}", r);
    dana.ok("/api/workspace/spaces/client-older/delete", json!({ "confirm": "client-older" }));
    // the name typed wrong: nothing
    let (s, _) = dana.post("/api/workspace/spaces/client-old/delete", json!({ "confirm": "client-ol" }));
    assert_eq!(s, 400);
    assert!(f.0.join("client-old").exists());
    let r = dana.ok("/api/workspace/spaces/client-old/delete", json!({ "confirm": "client-old" }));
    assert_eq!(r["said"].as_str(), Some("deleted client-old for good"));
    assert!(!f.0.join("client-old").exists() && !r["archived"].to_string().contains("client-old"));
    assert_eq!(dana.send("GET", "/s/client-old/api/summary", &[], None).status, 404);
    // a token's list that named it shows it gone, and keeps the others
    let t = lorefile::Tokens::open(&f.0).unwrap().list().unwrap();
    assert_eq!(t[0].spaces, Some(vec!["client-old".to_string(), "acme-dev".to_string()]));
    // the log, the events
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap();
    assert!(log.contains("\"said\":\"deleted client-old for good\""), "{}", log);
    std::thread::sleep(Duration::from_millis(200));
    let deleted: Vec<Option<String>> = events.lock().unwrap().iter().filter(|e| e.kind() == "space_deleted").map(|e| e.space().map(str::to_string)).collect();
    assert_eq!(deleted, [Some("client-older".to_string()), Some("client-old".to_string())]);
    // its id may be used again: the token that still lists it asks first, as for any id still listed
    let (s, r) = dana.post("/api/spaces", json!({ "name": "client-old" }));
    assert_eq!((s, r["ask"].as_str()), (409, Some("listed")), "{}", r);
    dana.ok("/api/spaces", json!({ "name": "client-old", "listed": "clear" }));
    assert!(f.0.join("client-old/ontology.yaml").exists());
    // a log of its own: nothing of the deleted space's shows to the new one's Owners
    let log = dana.get("/s/client-old/api/access")["log"].to_string();
    assert!(!log.contains("deleted client-old for good") && !log.contains("archived client-old"), "{}", log);
    server.stop().unwrap();
}

#[test]
fn an_archived_space_is_hidden_from_everybody_but_the_owner_read_only_and_restore_brings_it_back() {
    let f = acme("archive", false);
    with_empty(&f, "client-old");
    let team = Team::open(&f.0).unwrap();
    let kit = team.add("Kit").unwrap();
    let lee = team.add_with("Lee", &Access::only([("client-old", Role::Owner), ("client-globex", Role::Owner)])).unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let got = Arc::clone(&events);
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true).on_event(Arc::new(move |e: &Event| got.lock().unwrap().push(e.clone())))).unwrap();
    let addr = server.addr();
    let (kit, lee, dana) = (Browser::open(addr, &kit), Browser::open(addr, &lee), Browser::owner(&server));
    let kits_ai = Ai::bearer(addr, kit.ok("/api/tokens", json!({ "app": "Claude", "level": "propose" }))["made"]["token"].as_str().unwrap());
    let file = f.0.join(".lorefile/team.json");
    let version = || serde_json::from_str::<Json>(&fs::read_to_string(&file).unwrap()).unwrap()["version"].as_u64();
    let v_before = version();
    // only the workspace's owner archives, not an Owner of the space
    assert_eq!(lee.post("/api/workspace/spaces/client-old/archive", json!({})).0, 403);
    // a space another builds on can't be archived: the refusal names them
    let (s, r) = dana.post("/api/workspace/spaces/acme-base/archive", json!({}));
    assert_eq!((s, r["error"].as_str()), (400, Some("acme-base can't be archived: acme-dev and client-globex build on it. Archive them first, or take `uses:` and references to acme-base out of them.")), "{}", r);
    let r = dana.ok("/api/workspace/spaces/client-old/archive", json!({}));
    assert!(r["archived"].as_array().unwrap().iter().any(|a| a["id"] == "client-old" && a["by"] == "Dana"), "{}", r);
    assert_eq!(version(), Some(2), "while a space is archived, a Lorefile before this release signs nobody in but the owner");
    // everybody else: as a space that isn't there, on the page and in /mcp, the owner's agent token too
    for b in [&kit, &lee] {
        assert!(!b.get("/api/spaces").to_string().contains("client-old"));
        let (a, z) = (b.send("GET", "/s/client-old/api/summary", &[], None), b.send("GET", "/s/client-nosuch/api/summary", &[], None));
        assert_eq!(a.as_if("client-old"), z.as_if("client-old"));
    }
    for ai in [&kits_ai, &Ai::bearer(addr, AGENT)] {
        let (text, err) = ai.text("/mcp", "summary", json!({ "space": "client-old" }));
        assert!(err && text == "no space named 'client-old'", "{}", text);
        assert!(!ai.text("/mcp", "spaces", json!({})).0.contains("client-old"));
    }
    // the owner: under Archived, opened read-only, never written to
    let spaces = dana.get("/api/spaces");
    assert!(!spaces["spaces"].to_string().contains("client-old") && spaces["archived"].to_string().contains("client-old"), "{}", spaces);
    let s = dana.get("/s/client-old/api/summary");
    assert_eq!((s["archived"].as_bool(), s["editable"].as_bool()), (Some(true), Some(false)));
    let (st, r) = dana.post("/s/client-old/api/patch", json!({ "op": "add_term", "term": "x", "means": "Nothing" }));
    assert!(st == 403 && r["archived"] == true, "{}", r);
    assert_eq!(dana.post("/s/client-old/api/space/rename", json!({ "name": "Old" })).0, 403);
    // a new space with its id asks first
    let (st, r) = dana.post("/api/spaces", json!({ "name": "client-old" }));
    assert_eq!((st, r["ask"].as_str()), (409, Some("archived")), "{}", r);
    // Restore: as before
    dana.ok("/api/workspace/spaces/client-old/restore", json!({}));
    assert!(kit.get("/api/spaces").to_string().contains("client-old"));
    assert!(!kits_ai.text("/mcp", "summary", json!({ "space": "client-old" })).1);
    assert_eq!(version(), v_before, "back to what it was");
    // the log, and the events
    let log = fs::read_to_string(f.0.join(".lorefile/team-log.jsonl")).unwrap();
    assert!(log.contains("\"said\":\"archived client-old\"") && log.contains("\"said\":\"restored client-old\""), "{}", log);
    std::thread::sleep(Duration::from_millis(200));
    let kinds: Vec<(String, Option<String>)> = events.lock().unwrap().iter().filter(|e| e.kind().starts_with("space_")).map(|e| (e.kind().to_string(), e.space().map(str::to_string))).collect();
    assert_eq!(kinds, [("space_archived".to_string(), Some("client-old".to_string())), ("space_restored".into(), Some("client-old".into()))]);
    server.stop().unwrap();
}

#[test]
fn a_workspace_from_the_library_renames_archives_and_restores_and_a_name_in_uses_is_kept() {
    let f = acme("ws-lib", false);
    // client-globex names acme-base by its `name:`, which differs from its folder here
    put(&f.0, "acme-base/ontology.yaml", "name: acme-shared\nformat: 5\ndescription: What every acme client space shares.\n");
    put(&f.0, "client-globex/ontology.yaml", "name: client-globex\nformat: 5\ndescription: Globex's brand.\nuses:\n  - { space: acme-shared }\n");
    let ws = Workspace::open(&f.0).unwrap();
    match ws.rename("acme-base", "Acme shared words", "Dana") {
        Err(lorefile::Error::Refused { message }) => assert!(message.contains("client-globex") && message.contains("by its name"), "{}", message),
        other => panic!("{:?}", other),
    }
    // from an app, a rename is a suggestion a person accepts: nothing is written yet
    let q = ws.rename("acme-dev", "Acme developers", "Dana").unwrap().expect("queued");
    assert!(q.starts_with("p-"), "{}", q);
    assert!(fs::read_to_string(f.0.join("acme-dev/ontology.yaml")).unwrap().starts_with("name: acme-dev"));
    assert!(f.0.join("acme-dev/.lorefile/proposals").join(format!("{}.json", q)).exists());
    assert_eq!(ws.rename("acme-dev", "acme-dev", "Dana").unwrap(), None, "called that already");
    ws.archive(HIDDEN, "Dana").unwrap();
    assert_eq!(ws.archived().unwrap(), [HIDDEN]);
    assert!(ws.archive(HIDDEN, "Dana").is_err(), "archived already");
    ws.restore(HIDDEN, "Dana").unwrap();
    assert!(ws.archived().unwrap().is_empty());
    assert!(ws.restore(HIDDEN, "Dana").is_err(), "not archived");
    // a list this Lorefile can't read is said to whoever asks, the owner too: no space is shown, none is hidden silently
    fs::write(f.0.join(".lorefile/spaces.json"), "{\"version\": 1, \"archived\": [], \"deleted\": []}").unwrap();
    assert!(matches!(ws.archived(), Err(lorefile::Error::Io { .. })));
    let link = Team::open(&f.0).unwrap().add("Kit").unwrap();
    let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap();
    for b in [Browser::open(server.addr(), &link), Browser::owner(&server)] {
        let r = b.send("GET", "/api/spaces", &[], None);
        assert!(r.status == 503 && r.json()["error"].as_str().is_some_and(|e| e.contains("list of spaces can't be read")), "{}", r.body);
    }
    server.stop().unwrap();
}
