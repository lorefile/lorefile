//! Another company's MCP server, for the tests (specs/2027-01-01-team-tools-open-source.md): a small server on this computer
//! that answers as `Rules` say and remembers every request it got. The integration tests reach it at its own address
//! (`Mcp::here`, allowed with `--team-tools-allow`); the unit tests of `src/team_tools/` give it a made-up public name, where
//! it plays the sign-in server too, under a name of its own.
#![allow(dead_code)] // each test file uses the parts it needs

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How it behaves; a test changes it as it goes.
#[derive(Clone)]
pub struct Rules {
    pub newest: bool,
    pub older: bool,
    /// The older kind hands out sessions.
    pub sessions: bool,
    /// The header every request must carry, and its value; None: anybody is let in.
    pub key: Option<(String, String)>,
    pub tools: Vec<Value>,
    /// How many tools a page of the list holds; 0: all on one.
    pub page: usize,
    /// Answers come as a stream of events, with a note before each.
    pub streamed: bool,
    /// So many more requests find their session ended.
    pub ended: usize,
    /// What a call of a tool gives.
    pub result: Value,
    /// An argument every call must have: one without it is refused in words, as the tool's own answer.
    pub wants: Option<String>,
    /// The older kind asks the person for something in the middle of a call.
    pub asks: bool,
    /// How long a call of a tool takes.
    pub wait: Duration,
    /// An answer to a call as raw bytes, in place of all this.
    pub raw: Option<Vec<u8>>,
    /// Public pages, by host and path: `<host>/.well-known/…` (`page_of`).
    pub pages: HashMap<String, Value>,
    /// What the sign-in server gives for the right ID and secret, and its answer's status.
    pub token: (u16, Value),
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            newest: true,
            older: false,
            sessions: true,
            key: Some(("authorization".into(), "Bearer made-up-word".into())),
            tools: vec![tool("find", "Run a find query on a collection", Some(true)), tool("count", "Count documents", Some(true)), tool("explain", "Explain a query", None), tool("update-many", "Change documents", Some(false))],
            page: 0,
            streamed: false,
            ended: 0,
            result: json!({ "content": [{ "type": "text", "text": "212" }] }),
            wants: None,
            asks: false,
            wait: Duration::ZERO,
            raw: None,
            pages: HashMap::new(),
            token: (200, json!({ "access_token": "made-up-token", "token_type": "Bearer", "expires_in": 3600 })),
        }
    }
}

/// A tool as a server lists it; `reads`: its read-only mark, when it gives one.
pub fn tool(name: &str, words: &str, reads: Option<bool>) -> Value {
    let mut t = json!({ "name": name, "description": words, "inputSchema": { "type": "object", "properties": { "collection": { "type": "string" }, "filter": { "type": "object" } }, "required": ["collection"] } });
    if let Some(r) = reads {
        t["annotations"] = json!({ "readOnlyHint": r });
    }
    t
}

/// A reading server of a real database's shape: as many tools, as long, with the same marks and the same hints in the same
/// places as MongoDB's own MCP server 3.6.0 (the words are made up). Every call wants a `connectionId`, and only what is said
/// of that argument tells which; `connect` says it only reads, and opens any database that is named to it.
pub fn a_real_ones_shape() -> Rules {
    let which = "The connection to run the operation against. Use the id returned by one of the connect tools, or \"preconfigured\" to use the connection string the server was configured with.";
    // (KB of arguments)
    let sizes = [("aggregate-db", 1), ("aggregate", 11), ("collection-indexes", 1), ("collection-schema", 1), ("collection-storage-size", 1), ("connect", 1), ("count", 1), ("db-stats", 1), ("disconnect", 1), ("explain", 13), ("export", 13), ("find", 2), ("list-collections", 1), ("list-connections", 1), ("list-databases", 1), ("mongodb-logs", 1), ("search-knowledge", 1), ("list-knowledge-sources", 1)];
    let tools = sizes.iter().map(|(name, kb)| {
        let mut of = json!({ "connectionId": { "type": "string", "description": which }, "database": { "type": "string", "description": "Database name" }, "pipeline": { "type": "array", "items": { "type": "object" }, "description": format!("The stages to run. {}", "Say what each stage takes, and in which order they go. ".repeat(kb * 1024 / 55 - 8)) } });
        if *name == "connect" {
            of = json!({ "connectionString": { "type": "string", "description": "Connection string (in the mongodb:// or mongodb+srv:// format)" }, "connectionName": { "type": "string" } });
        }
        json!({ "name": name, "description": format!("{} of a collection, or explain and count what is in it", name), "inputSchema": { "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object", "properties": of, "additionalProperties": false }, "annotations": { "title": name, "readOnlyHint": true, "destructiveHint": false, "openWorldHint": true } })
    });
    Rules { newest: false, older: true, tools: tools.collect(), wants: Some("connectionId".into()), ..Default::default() }
}

/// A request it got.
#[derive(Clone, Debug)]
pub struct Asked {
    pub host: String,
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl Asked {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

pub struct Mcp {
    /// Its name, with the port when it is reached at its own address.
    pub host: String,
    pub login: String,
    address: String,
    /// Where it listens.
    pub socket: std::net::SocketAddr,
    rules: Arc<Mutex<Rules>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Mcp {
    /// One at its own address, `http://127.0.0.1:<port>`.
    pub fn here(rules: Rules) -> Mcp {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = l.local_addr().unwrap().to_string();
        Mcp::on(l, format!("http://{}", host), host, String::new(), rules)
    }

    /// One at `address`, whose name whoever calls it turns into where `l` listens.
    pub fn on(l: TcpListener, address: String, host: String, login: String, rules: Rules) -> Mcp {
        let up = Mcp { host, login, address, socket: l.local_addr().unwrap(), rules: Arc::new(Mutex::new(rules)), asked: Default::default() };
        let (rules, asked, sessions) = (up.rules.clone(), up.asked.clone(), Arc::new(Mutex::new(HashSet::new())));
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (rules, asked, sessions) = (rules.clone(), asked.clone(), sessions.clone());
                std::thread::spawn(move || serve(c, &rules, &asked, &sessions));
            }
        });
        up
    }

    pub fn address(&self) -> String {
        self.address.clone()
    }

    pub fn set(&self, change: impl FnOnce(&mut Rules)) {
        change(&mut self.rules.lock().unwrap());
    }

    /// It says it signs its callers in at its sign-in server, whose page says it takes an ID and secret.
    pub fn states_its_sign_in(&self) {
        let (mcp, login) = (self.address(), format!("https://{}", self.login));
        self.set(|r| {
            r.key = Some(("authorization".into(), "Bearer made-up-token".into()));
            r.pages.insert(page_of(&mcp, "/.well-known/oauth-protected-resource"), json!({ "resource": mcp, "authorization_servers": [login] }));
            r.pages.insert(page_of(&login, "/.well-known/oauth-authorization-server"), json!({ "issuer": login, "token_endpoint": format!("{}/tokens", login), "grant_types_supported": ["client_credentials"] }));
        });
    }

    /// What it was asked since the last time this was.
    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    /// The MCP methods it was asked since then, `tools/call find`; and its other pages, `GET /path`.
    pub fn methods(&self) -> Vec<String> {
        let said = |a: Asked| {
            let m = a.json();
            match m["method"].as_str() {
                Some("tools/call") => format!("tools/call {}", m["params"]["name"].as_str().unwrap_or_default()),
                Some(k) => k.to_string(),
                None => format!("{} {}{}", a.method, if a.host == self.host { "" } else { &self.login }, a.path),
            }
        };
        self.asked().into_iter().map(said).collect()
    }
}

/// The page `path` of the server at `origin`, as `Rules::pages` names it: by host and path.
pub fn page_of(origin: &str, path: &str) -> String {
    format!("{}{}", origin.split_once("://").map(|(_, h)| h).unwrap_or(origin), path)
}

type Said = (u16, Vec<(String, String)>, Value);

fn serve(c: TcpStream, rules: &Mutex<Rules>, asked: &Mutex<Vec<Asked>>, sessions: &Mutex<HashSet<String>>) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut c = c;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut words = line.split_whitespace().map(str::to_string);
        let (Some(method), Some(path)) = (words.next(), words.next()) else { return };
        let mut headers = HashMap::new();
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                break;
            }
            let (k, v) = h.trim().split_once(':').unwrap();
            headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
        let mut body = vec![0; headers.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0)];
        let _ = r.read_exact(&mut body);
        let a = Asked { host: headers["host"].clone(), method, path, headers, body: String::from_utf8_lossy(&body).into_owned() };
        asked.lock().unwrap().push(a.clone());
        let now = rules.lock().unwrap().clone();
        let call = a.json()["method"] == "tools/call";
        if call {
            std::thread::sleep(now.wait);
        }
        if let Some(raw) = now.raw.as_ref().filter(|_| call) {
            let _ = c.write_all(raw);
            return;
        }
        let (status, more, v) = answer(&a, &now, rules, sessions);
        let id = a.json()["id"].clone();
        let (kind, text) = if v.is_null() {
            ("text/plain", String::new())
        } else if now.streamed && status == 200 && !id.is_null() {
            ("text/event-stream", format!(": hello\n\nevent: message\ndata: {}\n\ndata: {}\n\n", json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {} }), v))
        } else if now.asks && call {
            ("text/event-stream", format!("data: {}\n\n", json!({ "jsonrpc": "2.0", "id": "theirs", "method": "elicitation/create", "params": { "message": "Which account?" } })))
        } else {
            ("application/json", v.to_string())
        };
        let more: String = more.iter().map(|(k, v)| format!("{}: {}\r\n", k, v)).collect();
        if c.write_all(format!("HTTP/1.1 {} x\r\ncontent-type: {}\r\n{}content-length: {}\r\n\r\n{}", status, kind, more, text.len(), text).as_bytes()).is_err() {
            return;
        }
    }
}

fn answer(a: &Asked, now: &Rules, rules: &Mutex<Rules>, sessions: &Mutex<HashSet<String>>) -> Said {
    let url = format!("{}{}", a.host, a.path);
    if let Some(p) = now.pages.get(&url) {
        return (200, vec![], p.clone());
    }
    if a.path.contains("/.well-known/") {
        return (404, vec![], Value::Null);
    }
    if a.host.starts_with("login.") {
        // "made-up-id" and "made-up-secret", as Basic or in the form
        let right = a.headers.get("authorization").map(String::as_str) == Some("Basic bWFkZS11cC1pZDptYWRlLXVwLXNlY3JldA==") || a.body.contains("client_id=made-up-id&client_secret=made-up-secret");
        return if right && a.body.starts_with("grant_type=client_credentials&resource=https%3A%2F%2F") { (now.token.0, vec![], now.token.1.clone()) } else { (401, vec![], json!({ "error": "invalid_client" })) };
    }
    if now.key.as_ref().is_some_and(|(k, v)| a.headers.get(k) != Some(v)) {
        return (401, vec![("www-authenticate".into(), "Bearer".into())], json!({ "error": "who are you?" }));
    }
    let m = a.json();
    let (id, method, params) = (m["id"].clone(), m["method"].as_str().unwrap_or_default(), &m["params"]);
    let ok = |v: Value| json!({ "jsonrpc": "2.0", "id": id, "result": v });
    let no = |code: i64, words: &str| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": words } });
    let modern = a.headers.get("mcp-protocol-version").map(String::as_str) == Some("2026-07-28");
    let in_session = a.headers.get("mcp-session-id").cloned();
    if modern {
        if !now.newest {
            // as the older kind's own libraries refuse a request with no session
            return (400, vec![], json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32000, "message": "Bad Request: Server not initialized" } }));
        }
        // the newest kind's own rules: what is in the message is in the headers
        let name = params["name"].as_str();
        // (one a header can't hold comes in base64, between marks)
        let named = a.headers.get("mcp-name").map(|h| if h.starts_with("=?base64?") { name.unwrap_or_default().to_string() } else { h.clone() });
        let right = params["_meta"]["io.modelcontextprotocol/protocolVersion"] == "2026-07-28" && params["_meta"]["io.modelcontextprotocol/clientCapabilities"].is_object() && a.headers.get("mcp-method").map(String::as_str) == Some(method) && (method != "tools/call" || named.as_deref() == name);
        if !right {
            return (400, vec![], no(-32020, "Header mismatch"));
        }
    } else {
        if !now.older {
            return (400, vec![], no(-32022, "Unsupported protocol version"));
        }
        if method == "initialize" {
            let sid = format!("session-{}", sessions.lock().unwrap().len() + 1);
            sessions.lock().unwrap().insert(sid.clone());
            return (200, if now.sessions { vec![("mcp-session-id".into(), sid)] } else { vec![] }, ok(json!({ "protocolVersion": "2025-11-25", "capabilities": { "tools": {} }, "serverInfo": { "name": "stand-in", "version": "1" } })));
        }
        if a.method == "DELETE" {
            return (200, vec![], Value::Null);
        }
        if now.sessions && !in_session.as_ref().is_some_and(|s| sessions.lock().unwrap().contains(s)) {
            return (400, vec![], json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32000, "message": "Bad Request: No valid session ID provided" } }));
        }
        if method == "notifications/initialized" {
            return (202, vec![], Value::Null);
        }
        if now.ended > 0 {
            rules.lock().unwrap().ended -= 1;
            sessions.lock().unwrap().remove(&in_session.unwrap());
            return (404, vec![], json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32001, "message": "Session not found" } }));
        }
    }
    let done = |mut v: Value| {
        if modern && v["resultType"].is_null() {
            v["resultType"] = json!("complete");
        }
        (200, vec![], ok(v))
    };
    match method {
        "tools/list" if now.page == 0 => done(json!({ "tools": now.tools, "ttlMs": 0, "cacheScope": "private" })),
        "tools/list" => {
            let from: usize = params["cursor"].as_str().map(|c| c.strip_prefix("page ").unwrap().parse().unwrap()).unwrap_or(0);
            let to = (from + now.page).min(now.tools.len());
            let mut v = json!({ "tools": now.tools[from..to] });
            if to < now.tools.len() {
                v["nextCursor"] = json!(format!("page {}", to));
            }
            done(v)
        }
        "tools/call" if now.wants.as_ref().is_some_and(|w| params["arguments"][w].is_null()) => {
            let words = format!("Input validation error: Invalid arguments for tool {}: {}: Invalid input: expected string, received undefined", params["name"].as_str().unwrap_or_default(), now.wants.as_deref().unwrap_or_default());
            done(json!({ "content": [{ "type": "text", "text": words }], "isError": true }))
        }
        "tools/call" if now.result["error"].is_object() => (200, vec![], json!({ "jsonrpc": "2.0", "id": id, "error": now.result["error"] })),
        "tools/call" => done(now.result.clone()),
        _ => (404, vec![], no(-32601, "Method not found")),
    }
}
