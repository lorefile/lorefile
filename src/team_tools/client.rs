//! Speaking MCP to a team's other tools (specs/2027-01-01-team-tools-open-source.md): their list of tools, one
//! call, and the sign-in that trades a client ID and secret for a token. All of it over `outside::Line`.
//!
//! Two kinds of server. The newest MCP (2026-07-28) has no start-up call and no sessions: every request says its
//! version. The ones before it (2025-11-25, and the two before that, which speak the same over HTTP) start with
//! `initialize` and may hand out a session. Lorefile tries the newest first and, as the MCP rules say, goes back to
//! the older kind when the refusal isn't one the newest kind gives; what worked is remembered (`era`). The old kind
//! of 2024, with two addresses, isn't spoken.
//!
//! Each call has a session of its own, ended after it: nothing one person's call leaves behind on the other server
//! meets another's. A request is sent again only when the server said it never took it (a session that had ended, a
//! version it doesn't speak), never after a failure.

use super::bytes::{b64, b64_decode, b64url, hex, pct_encode};
use super::keeper::Secret;
use super::address::taken;
use super::outside::{json_of, origin_of, path_of, weight, Answer, Line, Wrong, READ_MAX, WEIGHT_MAX};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Duration;

const NEWEST: &str = "2026-07-28";
/// The versions of the older kind, newest first: the same start-up call, sessions and answers.
const OLDER: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
/// The most tools of one MCP, and the most pages its list may come in.
pub const MOST_TOOLS: usize = 200;
const MOST_PAGES: usize = 20;
/// The most of a tool's words, and of its arguments, that can be kept. Of a longer one no more than its start is held.
pub const WORDS_MAX: usize = 4 * 1024;
pub const SCHEMA_MAX: usize = 16 * 1024;
const TOOL_MAX: usize = 20 * 1024;
/// The shortest text that can be told from ordinary words, to take it out of an answer.
pub const KEY_MIN: usize = 8;
/// The longest a server's own words about an error are passed on.
const SAID_MAX: usize = 2000;
/// What stands where a key was.
const TAKEN_OUT: &str = "(key removed)";

/// How requests to a server are signed, and what must never come back from it.
#[derive(Clone, Default)]
pub struct Signed {
    header: Option<(String, Secret)>,
    hide: Vec<Secret>,
}

impl Signed {
    /// A key, as `Authorization: Bearer <key>`, or in the header the owner named.
    pub fn with_key(header: &str, key: Secret) -> Signed {
        let held = if header.is_empty() { ("authorization".to_string(), Secret::new(format!("Bearer {}", key.open()))) } else { (header.to_ascii_lowercase(), key.clone()) };
        Signed { header: Some(held), hide: vec![key] }
    }

    /// A traded token; the secret it was traded for is kept out of answers too.
    pub fn with_token(token: Secret, secret: Secret) -> Signed {
        Signed { header: Some(("authorization".into(), Secret::new(format!("Bearer {}", token.open())))), hide: vec![token, secret] }
    }
}

/// A key as it was typed, and what of it is a key by itself: the word after `Token` or `Basic`, and the login inside the
/// latter.
fn parts(key: &str) -> Vec<String> {
    let mut all = vec![key.to_string()];
    all.extend(key.split(' ').filter(|w| w.len() >= KEY_MIN).map(str::to_string));
    if let Some(login) = key.split_once(' ').filter(|(w, _)| w.eq_ignore_ascii_case("basic")).and_then(|(_, l)| b64_decode(l.trim())).and_then(|l| String::from_utf8(l).ok()) {
        all.extend(login.split_once(':').map(|(_, word)| word.to_string()).filter(|w| w.len() >= KEY_MIN));
        all.push(login);
    }
    all
}

/// Every form a key may come back in when a server plainly repeats it: as it is, inside JSON, in an address, in base64.
fn forms(hide: &[Secret]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for key in hide.iter().flat_map(|k| parts(k.open())).filter(|k| !k.is_empty()) {
        let quoted = Value::from(key.as_str()).to_string();
        let quoted = &quoted[1..quoted.len() - 1];
        let escaped = pct_encode(&key);
        // %2F as %2f: the two after each %, and nothing else
        let mut after = 3;
        let lower: String = escaped.chars().map(|c| { after = if c == '%' { 0 } else { after + 1 }; if after < 3 { c.to_ascii_lowercase() } else { c } }).collect();
        let bare = |t: &str| b64(t.as_bytes()).trim_end_matches('=').to_string();
        all.extend([quoted.to_string(), quoted.replace('/', "\\/"), escaped, lower, bare(&key), b64url(key.as_bytes()), bare(&format!("Bearer {}", key)), key]);
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.len()));
    all.dedup();
    all
}

fn take_out_of(text: &str, forms: &[String]) -> String {
    forms.iter().fold(text.to_string(), |t, f| if t.contains(f.as_str()) { t.replace(f.as_str(), TAKEN_OUT) } else { t })
}

/// Take the key out of everything a server said, names of fields too.
fn take_out(v: &mut Value, forms: &[String]) {
    match v {
        Value::String(s) => *s = take_out_of(s, forms),
        // a key of digits alone
        Value::Number(n) if forms.contains(&n.to_string()) => *v = TAKEN_OUT.into(),
        Value::Array(a) => a.iter_mut().for_each(|x| take_out(x, forms)),
        Value::Object(o) => {
            o.values_mut().for_each(|x| take_out(x, forms));
            if o.keys().any(|k| forms.iter().any(|f| k.contains(f.as_str()))) {
                *o = std::mem::take(o).into_iter().map(|(k, x)| (take_out_of(&k, forms), x)).collect();
            }
        }
        _ => {}
    }
}

/// What a server says of one of its tools: whether it only reads. Only a claim, which is why the owner switches each
/// one on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Says {
    Reads,
    #[default]
    Nothing,
    Changes,
}

impl Says {
    pub fn word(self) -> &'static str {
        match self {
            Says::Reads => "reads",
            Says::Nothing => "",
            Says::Changes => "changes",
        }
    }

    pub fn parse(s: &str) -> Says {
        [Says::Reads, Says::Changes].into_iter().find(|x| x.word() == s).unwrap_or_default()
    }
}

/// A tool as the server lists it now.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Seen {
    pub name: String,
    pub words: String,
    /// Its arguments: a JSON Schema.
    pub args: Value,
    pub says: Says,
    /// The fingerprint of all four.
    pub print: String,
    /// An argument of it takes an address.
    pub address: bool,
    /// It is longer than can be kept: then `words` is its start, and `args` may be nothing.
    pub long: bool,
}

impl Seen {
    /// None for one Lorefile can't use: no name, a name with control characters, arguments that aren't an object's, or
    /// marks for headers (`x-mcp-header`) that break their own rules, which MCP says to leave out.
    fn of(t: &Value) -> Option<Seen> {
        let name = t["name"].as_str().filter(|n| (1..=128).contains(&n.chars().count()) && !n.chars().any(char::is_control) && n.trim() == *n)?;
        let args = if t["inputSchema"].is_null() { json!({ "type": "object" }) } else { t["inputSchema"].clone() };
        if !args.is_object() {
            return None;
        }
        header_marks(&args)?;
        let hint = |k: &str| t["annotations"][k].as_bool();
        let says = match (hint("readOnlyHint"), hint("destructiveHint")) {
            (Some(false), _) | (_, Some(true)) => Says::Changes,
            (Some(true), _) => Says::Reads,
            _ => Says::Nothing,
        };
        let words = t["description"].as_str().unwrap_or_default().to_string();
        let whole = json!([name, words, args, hint("readOnlyHint"), hint("destructiveHint")]);
        let print = hex(&Sha256::digest(in_order(&whole).as_bytes()));
        let (start, cut_short) = cut(&words, WORDS_MAX);
        let wide = args.to_string().len() > SCHEMA_MAX;
        // (the two together have to fit in one answer of find_tool)
        let both = json!([start, args]).to_string().len() > TOOL_MAX;
        let address = taken(&args).is_some();
        Some(Seen { name: name.to_string(), words: start.to_string(), args: if wide { Value::Null } else { args }, says, print, address, long: cut_short || wide || both })
    }
}

/// JSON with every object's fields in order, so the same tool has the same fingerprint however it is sent.
fn in_order(v: &Value) -> String {
    match v {
        Value::Object(o) => {
            let mut fields: Vec<(&String, &Value)> = o.iter().collect();
            fields.sort_by_key(|(k, _)| *k);
            format!("{{{}}}", fields.iter().map(|(k, x)| format!("{}:{}", Value::from(k.as_str()), in_order(x))).collect::<Vec<_>>().join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(in_order).collect::<Vec<_>>().join(",")),
        _ => v.to_string(),
    }
}

/// A server's tools, and whether it has more than Lorefile keeps.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Listed {
    pub tools: Vec<Seen>,
    pub more: bool,
}

/// What a tool answered, as text.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Outcome {
    pub text: String,
    /// The tool says it failed.
    pub failed: bool,
    /// What was left out of it, as Lorefile says it: "2 pictures".
    pub left_out: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Newest,
    Older,
}

/// One MCP, for one call.
pub struct Client<'a> {
    line: &'a Line,
    address: &'a str,
    signed: Signed,
    forms: Vec<String>,
    /// The version that worked: empty before any did.
    era: String,
    session: Option<String>,
    started: bool,
    asked: u64,
    /// What was read for this call so far, over all its answers: bytes, and weight.
    read: (usize, usize),
}

/// What came back from one request.
struct Heard {
    status: u16,
    session: Option<String>,
    /// The message that answers it, or whatever JSON came with a refusal.
    message: Value,
}

impl<'a> Client<'a> {
    /// `era`: the version that worked last time, or empty.
    pub fn new(line: &'a Line, address: &'a str, signed: Signed, era: &str) -> Client<'a> {
        let forms = forms(&signed.hide);
        Client { line, address, signed, forms, era: era.to_string(), session: None, started: false, asked: 0, read: (0, 0) }
    }

    /// The version that worked, to remember.
    pub fn era(&self) -> &str {
        &self.era
    }

    /// The server's tools, its pages one after another.
    pub fn list(&mut self) -> Result<Listed, Wrong> {
        let (mut all, mut cursor) = (Listed::default(), None::<String>);
        let (mut names, mut cursors) = (BTreeSet::new(), BTreeSet::new());
        for _ in 0..MOST_PAGES {
            let params = cursor.as_ref().map(|c| json!({ "cursor": c })).unwrap_or(json!({}));
            let result = self.ask("tools/list", params, None, Vec::new())?;
            let Some(tools) = result["tools"].as_array() else { return Err(Wrong::Broken("it gave no list of tools".into())) };
            for t in tools.iter().filter_map(Seen::of) {
                if all.tools.len() == MOST_TOOLS {
                    all.more = true;
                    return Ok(all);
                }
                // of two with one name neither could be told from the other: the first counts
                if names.insert(t.name.clone()) {
                    all.tools.push(t);
                }
            }
            match result["nextCursor"].as_str() {
                Some(next) if cursors.insert(next.to_string()) => cursor = Some(next.to_string()),
                _ => return Ok(all),
            }
        }
        all.more = true;
        Ok(all)
    }

    /// Call one tool. `schema`: its arguments as the owner approved them, which say what goes in headers too.
    pub fn call(&mut self, tool: &str, args: &Value, schema: &Value) -> Result<Outcome, Wrong> {
        let result = self.ask("tools/call", json!({ "name": tool, "arguments": args }), Some(tool), headers_for(schema, args))?;
        Ok(outcome(&result))
    }

    fn ask(&mut self, method: &str, params: Value, named: Option<&str>, more: Vec<(String, String)>) -> Result<Value, Wrong> {
        let order = if OLDER.contains(&self.era.as_str()) { [Kind::Older, Kind::Newest] } else { [Kind::Newest, Kind::Older] };
        for kind in order {
            let got = match kind {
                Kind::Newest => self.ask_newest(method, &params, named, &more)?,
                Kind::Older => self.ask_older(method, &params)?,
            };
            if let Some(v) = got {
                return Ok(v);
            }
        }
        Err(Wrong::Broken("no MCP answers at this address. Check its path: many end in /mcp. The old kind from 2024, with two addresses, isn't supported".into()))
    }

    /// The newest kind. None: the server doesn't speak it.
    fn ask_newest(&mut self, method: &str, params: &Value, named: Option<&str>, more: &[(String, String)]) -> Result<Option<Value>, Wrong> {
        let known = self.era == NEWEST;
        let mut params = params.clone();
        params["_meta"] = json!({ "io.modelcontextprotocol/protocolVersion": NEWEST, "io.modelcontextprotocol/clientInfo": who_we_are(), "io.modelcontextprotocol/clientCapabilities": {} });
        let mut headers = vec![("mcp-protocol-version".to_string(), NEWEST.to_string()), ("mcp-method".into(), method.to_string())];
        headers.extend(named.map(|n| ("mcp-name".to_string(), header_value(n))));
        headers.extend(more.iter().cloned());
        let heard = self.post(method, params, headers)?;
        let ours = heard.message["id"] == json!(self.asked);
        let code = heard.message["error"]["code"].as_i64();
        // it reads the message and says it doesn't speak this version: which does it?
        if code == Some(-32022) {
            let speaks = heard.message["error"]["data"]["supported"].as_array().cloned().unwrap_or_default();
            return if speaks.iter().any(|v| v.as_str().is_some_and(|v| OLDER.contains(&v))) { Ok(None) } else { Err(Wrong::Broken("it speaks no MCP version Lorefile does".into())) };
        }
        let newest = matches!(code, Some(-32021 | -32020)) || (heard.status == 404 && code == Some(-32601));
        // a refusal the newest kind doesn't give: an older server, which never took the request
        if matches!(heard.status, 400 | 404 | 405 | 406 | 415) && !newest && !(known && ours) {
            return Ok(None);
        }
        // and one that took it for a request of its own kind, before anything is known of it
        if !known && code.is_some() && !newest && method == "tools/list" {
            return Ok(None);
        }
        let result = self.result_of(heard)?;
        self.era = NEWEST.into();
        Ok(Some(result))
    }

    /// The older kind: its start-up call first. None: the server doesn't speak it.
    fn ask_older(&mut self, method: &str, params: &Value) -> Result<Option<Value>, Wrong> {
        for again in [false, true] {
            if !self.started && !self.start()? {
                return Ok(None);
            }
            let heard = self.post(method, params.clone(), self.older_headers())?;
            // the session ended, and the request with it: a new one, once
            if heard.status == 404 && self.session.is_some() && !again {
                (self.started, self.session) = (false, None);
                continue;
            }
            return self.result_of(heard).map(Some);
        }
        Err(Wrong::Broken("it ends every session at once".into()))
    }

    fn start(&mut self) -> Result<bool, Wrong> {
        let heard = self.post("initialize", json!({ "protocolVersion": OLDER[0], "capabilities": {}, "clientInfo": who_we_are() }), Vec::new())?;
        if (400..500).contains(&heard.status) {
            return Ok(false);
        }
        let session = heard.session.clone();
        let result = self.result_of(heard)?;
        let version = result["protocolVersion"].as_str().unwrap_or_default();
        if !OLDER.contains(&version) {
            return Err(Wrong::Broken("it speaks an MCP version from 2024, which isn't supported".into()));
        }
        (self.era, self.session, self.started) = (version.to_string(), session, true);
        let done = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        self.send(&done, self.older_headers())?;
        Ok(true)
    }

    fn older_headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![("mcp-protocol-version".to_string(), self.era.clone())];
        headers.extend(self.session.iter().map(|s| ("mcp-session-id".to_string(), s.clone())));
        headers
    }

    fn send(&self, message: &Value, mut headers: Vec<(String, String)>) -> Result<Answer, Wrong> {
        headers.extend([("content-type".to_string(), "application/json".to_string()), ("accept".into(), "application/json, text/event-stream".into())]);
        headers.extend(self.signed.header.iter().map(|(k, v)| (k.clone(), v.open().to_string())));
        self.line.send("POST", self.address, &headers, Some(message.to_string().into_bytes()))
    }

    /// Count what was read, if this call hasn't read too much with it: a list comes in pages, each of them short enough.
    fn count(&mut self, bytes: usize, weight: usize) -> Result<(), Wrong> {
        self.read = (self.read.0 + bytes, self.read.1 + weight);
        if self.read.0 > READ_MAX || self.read.1 > WEIGHT_MAX { Err(Wrong::Long) } else { Ok(()) }
    }

    fn json(&mut self, text: &[u8]) -> Result<Value, Wrong> {
        self.count(0, weight(text))?;
        json_of(text)
    }

    /// One request and what answers it, the key taken out.
    fn post(&mut self, method: &str, params: Value, headers: Vec<(String, String)>) -> Result<Heard, Wrong> {
        self.asked += 1;
        let id = json!(self.asked);
        let mut answer = self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), headers)?;
        let status = answer.status;
        match status {
            401 | 403 => return Err(Wrong::KeyRefused(status)),
            429 => return Err(Wrong::Busy),
            500.. => return Err(Wrong::Broken(format!("it answered {}", status))),
            _ => {}
        }
        let session = Some(answer.header("mcp-session-id").to_string()).filter(|s| !s.is_empty() && s.len() <= 1024 && s.bytes().all(|b| b.is_ascii_graphic()));
        let mut message = if answer.is_stream() {
            let found = answer.events(|data| match self.json(data.as_bytes()) {
                Ok(m) => one_of(m, &id).or_else(|m| if asks_the_person(&m) { Ok(Value::Null) } else { Err(()) }).ok().map(Ok),
                Err(w) => Some(Err(w)),
            })?;
            match found {
                Some(Ok(Value::Null)) => return Err(Wrong::NeedsPerson),
                Some(m) => m?,
                None => return Err(Wrong::Broken("its answer stopped part-way".into())),
            }
        } else {
            let read = self.json(&answer.whole()?)?;
            one_of(read, &id).unwrap_or_else(|other| other)
        };
        self.count(answer.read(), 0)?;
        take_out(&mut message, &self.forms);
        Ok(Heard { status, session, message })
    }

    /// The result in an answer, or the server's own error.
    fn result_of(&self, heard: Heard) -> Result<Value, Wrong> {
        let Heard { status, mut message, .. } = heard;
        if let Some(e) = message.get("error").filter(|e| e.is_object()) {
            // it needs something Lorefile doesn't offer, or sends the person to an address (-32042, 2025-11-25)
            if matches!(e["code"].as_i64(), Some(-32021 | -32042)) {
                return Err(Wrong::NeedsPerson);
            }
            return Err(Wrong::Said(cut(e["message"].as_str().unwrap_or("it gave an error"), SAID_MAX).0.to_string()));
        }
        if !(200..300).contains(&status) {
            return Err(Wrong::Broken(format!("it answered {}", status)));
        }
        let result = message["result"].take();
        if !result.is_object() || message["id"] != json!(self.asked) {
            return Err(Wrong::Broken("its answer isn't MCP's".into()));
        }
        match result["resultType"].as_str() {
            None | Some("complete") => Ok(result),
            Some("input_required") => Err(Wrong::NeedsPerson),
            Some(_) => Err(Wrong::Broken("its answer is of a kind Lorefile doesn't know".into())),
        }
    }
}

/// A session is ended once the call is over, beside everything else: nobody waits for it, so a server that
/// stops right after its answer may leave one for the other to end by itself.
impl Drop for Client<'_> {
    fn drop(&mut self) {
        if self.session.is_none() {
            return;
        }
        let (line, address, mut headers) = (self.line.aside(Duration::from_secs(3)), self.address.to_string(), self.older_headers());
        headers.extend(self.signed.header.iter().map(|(k, v)| (k.clone(), v.open().to_string())));
        let _ = std::thread::Builder::new().name("mcp-session-end".into()).spawn(move || {
            let _ = line.send("DELETE", &address, &headers, None);
        });
    }
}

fn who_we_are() -> Value {
    json!({ "name": "lorefile", "version": env!("CARGO_PKG_VERSION") })
}

/// The message that answers `id`, alone or in a batch (2025-03-26 had those); Err: what came instead.
fn one_of(m: Value, id: &Value) -> Result<Value, Value> {
    match m {
        Value::Array(all) => all.into_iter().find(|m| m["id"] == *id && m.get("method").is_none()).ok_or(Value::Null),
        m if m["id"] == *id && m.get("method").is_none() => Ok(m),
        m => Err(m),
    }
}

/// Whether a message on a stream is the server asking the person, or their AI, for something (the older kind).
fn asks_the_person(m: &Value) -> bool {
    !m["id"].is_null() && m["method"].as_str().is_some_and(|k| k.starts_with("elicitation/") || k.starts_with("sampling/") || k.starts_with("roots/"))
}

/// The first `most` bytes of a text, cut between letters, and whether anything was cut.
pub fn cut(s: &str, most: usize) -> (&str, bool) {
    if s.len() <= most {
        return (s, false);
    }
    let end = (0..=most).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
    (&s[..end], true)
}

/// In an answer with more long fields than this, none is looked for in its text.
const FIELDS_LOOKED_FOR: usize = 64;

/// A tool's result as text and JSON; anything else is left out, and counted.
fn outcome(result: &Value) -> Outcome {
    let (mut texts, mut left): (Vec<String>, BTreeMap<&str, usize>) = Default::default();
    for block in result["content"].as_array().into_iter().flatten() {
        let what = match block["type"].as_str().unwrap_or_default() {
            "text" => {
                texts.push(block["text"].as_str().unwrap_or_default().to_string());
                continue;
            }
            "image" => "picture",
            "audio" => "sound",
            "resource_link" => "link",
            "resource" => "file",
            _ => "unknown part",
        };
        *left.entry(what).or_default() += 1;
    }
    // what it gives as JSON, unless one of the texts is the same
    if let Some(data) = result.get("structuredContent").filter(|d| !d.is_null()) {
        if !texts.iter().any(|t| json_of(t.as_bytes()).is_ok_and(|v| v == *data)) {
            // some give the rows in a text with words around them, and here again: once is enough. Each field is looked for
            // in all of the text, so an answer with many long ones is taken as it is (12,000 of them took a minute)
            let long = data.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.as_str(), v.to_string())).filter(|(_, v)| v.len() >= 40)).collect::<Vec<_>>()).unwrap_or_default();
            let twice: HashSet<&str> = if long.len() > FIELDS_LOOKED_FOR { HashSet::new() } else { long.iter().filter(|(_, v)| texts.iter().any(|t| t.contains(v.as_str()))).map(|(k, _)| *k).collect() };
            let rest = match data {
                Value::Object(o) => Value::Object(o.iter().filter(|(k, _)| !twice.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()),
                _ => data.clone(),
            };
            if rest != json!({}) || *data == json!({}) {
                texts.push(rest.to_string());
            }
        }
    }
    let left_out = left.iter().map(|(what, n)| format!("{} {}{}", n, what, if *n == 1 { "" } else { "s" }));
    Outcome { text: texts.join("\n"), failed: result["isError"].as_bool() == Some(true), left_out: left_out.collect() }
}

/// An argument a server wants in a header as well (`x-mcp-header`): where it is, and the header's name.
type Mark = (Vec<String>, String);

/// The marks in a tool's arguments; None when one breaks MCP's rules for them, and the tool with it.
fn header_marks(schema: &Value) -> Option<Vec<Mark>> {
    fn look(v: &Value, at: &mut Vec<String>, reached: bool, marks: &mut Vec<Mark>) -> bool {
        match v {
            Value::Array(a) => a.iter().all(|x| look(x, at, false, marks)),
            Value::Object(o) => {
                if let Some(mark) = o.get("x-mcp-header") {
                    let name = mark.as_str().unwrap_or_default();
                    let token = (1..=100).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
                    let simple = matches!(o.get("type").and_then(Value::as_str), Some("string" | "integer" | "boolean"));
                    if !(reached && !at.is_empty() && token && simple) || marks.iter().any(|(_, n)| n.eq_ignore_ascii_case(name)) {
                        return false;
                    }
                    marks.push((at.clone(), name.to_string()));
                }
                o.iter().all(|(k, x)| match x.as_object() {
                    Some(fields) if k == "properties" && reached => fields.iter().all(|(name, field)| {
                        at.push(name.clone());
                        let fine = look(field, at, true, marks);
                        at.pop();
                        fine
                    }),
                    _ => look(x, at, false, marks),
                })
            }
            _ => true,
        }
    }
    let mut marks = Vec::new();
    look(schema, &mut Vec::new(), true, &mut marks).then_some(marks)
}

/// The headers a call's arguments go in as well; one that isn't given has none.
fn headers_for(schema: &Value, args: &Value) -> Vec<(String, String)> {
    let value = |v: &Value| match v {
        Value::String(s) => Some(header_value(s)),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0).map(|f| f as i64)).map(|i| i.to_string()),
        _ => None,
    };
    header_marks(schema).unwrap_or_default().into_iter().filter_map(|(at, name)| Some((format!("mcp-param-{}", name.to_ascii_lowercase()), value(at.iter().try_fold(args, |v, k| v.get(k))?)?))).collect()
}

/// A value as MCP puts it in a header: as it is when a header can hold it, else in base64 between marks.
fn header_value(s: &str) -> String {
    let plain = s.bytes().all(|b| (0x20..0x7f).contains(&b)) && s.trim() == s && !(s.starts_with("=?base64?") && s.ends_with("?="));
    if plain {
        s.to_string()
    } else {
        format!("=?base64?{}?=", b64(s.as_bytes()))
    }
}

// Signing in with a client ID and secret (OAuth client credentials)

/// Where a server signs its callers in, as it says publicly or as the owner typed.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SignIn {
    /// Where the ID and secret go.
    pub at: String,
    /// What the token is asked for: the MCP's address, as the server itself writes it.
    pub resource: String,
    /// The ID and secret go in the form, as the sign-in server takes nothing else (else as Basic).
    pub in_form: bool,
}

/// A public page of JSON; None when there is none.
fn page(line: &Line, url: &str) -> Result<Option<Value>, Wrong> {
    let mut a = match line.send("GET", url, &[("accept".into(), "application/json".into())], None) {
        // one that sends on elsewhere, or leads where Lorefile never calls, is no page
        Err(Wrong::Address(_)) => return Ok(None),
        a => a?,
    };
    match a.status {
        200 => Ok(Some(json_of(&a.whole()?)?).filter(Value::is_object)),
        500.. => Err(Wrong::Broken(format!("its sign-in page answered {}", a.status))),
        _ => Ok(None),
    }
}

/// Where the MCP at `mcp` signs its callers in, from what it states publicly; None when it doesn't say.
pub fn find_sign_in(line: &Line, mcp: &str) -> Result<Option<SignIn>, Wrong> {
    let (origin, path) = (origin_of(mcp), path_of(mcp));
    let known = format!("{}/.well-known/oauth-protected-resource", origin);
    let mut stated = None;
    for url in [format!("{}{}", known, path), known].iter().skip(path.is_empty() as usize) {
        stated = page(line, url)?;
        if stated.is_some() {
            break;
        }
    }
    if stated.is_none() {
        // the other way a server may say it: with its refusal of a call that isn't signed
        let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }).to_string().into_bytes();
        let headers = [("content-type", "application/json"), ("accept", "application/json, text/event-stream")].map(|(k, v)| (k.to_string(), v.to_string()));
        let refused = line.send("POST", mcp, &headers, Some(ask))?;
        let said = refused.header("www-authenticate");
        let at = said.split("resource_metadata=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_default();
        // on the MCP's own host alone: a public page is no reason to call anywhere else
        if let Some(at) = line.entry(at).ok().filter(|a| refused.status == 401 && origin_of(a) == origin) {
            stated = page(line, &at)?;
        }
    }
    let Some(stated) = stated else { return Ok(None) };
    let servers: Vec<&str> = stated["authorization_servers"].as_array().into_iter().flatten().filter_map(Value::as_str).take(3).collect();
    if servers.is_empty() {
        return Ok(None);
    }
    let resource = stated["resource"].as_str().unwrap_or_default();
    let covers = line.entry(resource).is_ok_and(|r| r.trim_end_matches('/') == mcp.trim_end_matches('/') || (origin_of(&r) == origin && mcp.strip_prefix(r.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/'))));
    if !covers {
        return Err(Wrong::Broken("what it says of its sign-in is for another address".into()));
    }
    let mut why = Wrong::Broken("its sign-in server says nothing of itself".into());
    for issuer in servers {
        match sign_in_server(line, issuer, resource) {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => {}
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// A sign-in server from its own page, which must name itself as it was asked for and take client credentials; None
/// when it has no such page.
fn sign_in_server(line: &Line, issuer: &str, resource: &str) -> Result<Option<SignIn>, Wrong> {
    // a public one alone, also when this server names an address allowed where Lorefile starts
    let at = line.public(issuer)?;
    let (host, path) = (origin_of(&at), path_of(&at).trim_end_matches('/'));
    let mut pages = vec![format!("{}/.well-known/oauth-authorization-server{}", host, path), format!("{}/.well-known/openid-configuration{}", host, path)];
    if !path.is_empty() {
        pages.push(format!("{}{}/.well-known/openid-configuration", host, path));
    }
    let mut own = None;
    for url in &pages {
        own = page(line, url)?;
        if own.is_some() {
            break;
        }
    }
    let Some(own) = own else { return Ok(None) };
    let lists = |k: &str, v: &str| own[k].as_array().is_some_and(|a| a.iter().any(|x| x == v));
    if own["issuer"].as_str().map(|i| i.trim_end_matches('/')) != Some(issuer.trim_end_matches('/')) {
        return Err(Wrong::Broken("its sign-in server gives another name for itself".into()));
    }
    if !lists("grant_types_supported", "client_credentials") {
        return Err(Wrong::Broken("its sign-in server doesn't take a client ID and secret".into()));
    }
    let ways = "token_endpoint_auth_methods_supported";
    let (basic, form) = (own[ways].is_null() || lists(ways, "client_secret_basic"), lists(ways, "client_secret_post"));
    if !basic && !form {
        return Err(Wrong::Broken("its sign-in server doesn't take a client ID and secret".into()));
    }
    let token = line.public(own["token_endpoint"].as_str().unwrap_or_default()).map_err(|_| Wrong::Broken("its sign-in server names no address Lorefile can use".into()))?;
    Ok(Some(SignIn { at: token, resource: resource.to_string(), in_form: !basic }))
}

/// The sign-in an owner typed for a server that doesn't say: a sign-in server with a page of its own, or the address
/// that gives tokens itself.
pub fn typed_sign_in(line: &Line, typed: &str, mcp: &str) -> Result<SignIn, Wrong> {
    let at = line.public(typed)?;
    Ok(sign_in_server(line, &at, mcp)?.unwrap_or(SignIn { at, resource: mcp.to_string(), in_form: false }))
}

/// Trade a client ID and secret for a token: the token, and how long it is good for.
pub fn trade(line: &Line, sign_in: &SignIn, id: &str, secret: &Secret) -> Result<(Secret, Duration), Wrong> {
    // a secret goes to no address inside the network, whatever the record says
    let to = line.public(&sign_in.at)?;
    let mut form = format!("grant_type=client_credentials&resource={}", pct_encode(&sign_in.resource));
    let mut headers = vec![("content-type".to_string(), "application/x-www-form-urlencoded".to_string()), ("accept".into(), "application/json".into())];
    let pair = (pct_encode(id), pct_encode(secret.open()));
    if sign_in.in_form {
        form.push_str(&format!("&client_id={}&client_secret={}", pair.0, pair.1));
    } else {
        headers.push(("authorization".into(), format!("Basic {}", b64(format!("{}:{}", pair.0, pair.1).as_bytes()))));
    }
    let mut a = line.send("POST", &to, &headers, Some(form.into_bytes()))?;
    let v = json_of(&a.whole()?)?;
    match a.status {
        200 => {}
        401 | 403 => return Err(Wrong::KeyRefused(a.status)),
        429 => return Err(Wrong::Busy),
        400 if matches!(v["error"].as_str(), Some("invalid_client" | "unauthorized_client")) => return Err(Wrong::KeyRefused(400)),
        s => return Err(Wrong::Broken(format!("its sign-in server answered {}", s))),
    }
    let token = v["access_token"].as_str().filter(|t| (1..=8192).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_graphic())).ok_or_else(|| Wrong::Broken("its sign-in server gave no token".into()))?;
    let secs = v["expires_in"].as_u64().or_else(|| v["expires_in"].as_str().and_then(|s| s.parse().ok())).unwrap_or(600).min(24 * 3600);
    Ok((Secret::new(token.to_string()), Duration::from_secs(secs)))
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
