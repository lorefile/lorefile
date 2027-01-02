//! A team's other tools through Lorefile, reading only (specs/2027-01-01-team-tools-open-source.md): the MCPs the server's
//! owner added, each with one key, and the two tools an AI app or a program uses them through, `find_tool` and
//! `read_with_tool`. Off unless the server was started with `--team-tools`.
//!
//! What another server says is never trusted: its login may only read, the owner switches each tool on by hand, a tool that
//! differs from the one approved is switched off (`hold_to`), nobody may use one that the owner didn't give them
//! (`access`), and its answers reach the AI marked as outside text. No key is in the YAML, in git, in an export, in a log,
//! in an error or in an answer, also when the other server repeats it (`client::take_out`).
//!
//! | | |
//! |---|---|
//! | `outside` | Calls to other servers: which addresses, how long, how much |
//! | `client` | Speaking MCP; signing in with a key, or a client ID and secret |
//! | `keeper` | The lock, and keys given from outside |
//! | `access` | Who may use which tool, as plain functions |
//! | `address` | Whether a tool takes an address, so that it can reach other places |
//! | `places` | The four places an app may replace |
//! | `owner` | What the owner does: entries, keys, tools, access |
//! | `keys` | App keys: made, marked, replaced |
//! | `call` | The two tools |
//!
//! An outside call is never made inside a bucket's save (`bucket::Home::write` runs a request again when somebody else
//! saved first, and holds everybody's saves): each record is read and saved by itself, before and after.

pub mod access;
pub mod address;
mod bytes;
pub mod call;
pub mod client;
pub mod files;
pub mod keeper;
pub mod keys;
pub mod outside;
pub mod owner;
pub mod places;
#[cfg(test)]
pub mod stand_in;

use access::May;
use client::{find_sign_in, trade, Client, Listed, Says, Seen, SignIn, Signed};
use keeper::{Place, Secret};
use outside::{Doors, Line, Wrong};
use places::{TeamToolsLimits, TeamToolsLists, TeamToolsLock, TeamToolsLog, TeamToolsRecord};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most entries of a server: two for each of ten services.
pub const MOST: usize = 20;
/// Before a call, an entry's tools are looked at again when the last look is older than this, in seconds: so long, at most,
/// does a tool that its service changed go on as it was approved.
const LOOK_EVERY: i64 = 60;
/// The longest words and arguments of the tools that are on in one entry, together.
const KEPT_MAX: usize = 300 * 1024;
/// The same for what those that changed became, beside it.
const CHANGED_MAX: usize = 200 * 1024;
/// What the page shows of a tool that isn't on.
const SHORT: usize = 200;
/// How often a save reads again when somebody else wrote in between.
const TRIES: usize = 5;
/// How long a line of the log is kept, in days.
pub const LOG_DAYS: i64 = 90;
/// Lines of the log on one page.
pub const LOG_PAGE: usize = 100;
/// How long a key an app's own lock opened stays in memory, at most.
const KEEP: Duration = Duration::from_secs(5 * 60);
/// A token traded for isn't used in its last minutes.
const TOKEN_REST: Duration = Duration::from_secs(5 * 60);

/// Why something the owner asked for wasn't done: the answer's status, and the words.
pub type Why = (u16, String);

pub fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

/// How Lorefile signs in to an MCP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum How {
    Key,
    Client,
    #[default]
    Nothing,
}

impl How {
    pub fn word(self) -> &'static str {
        match self {
            How::Key => "key",
            How::Client => "client",
            How::Nothing => "none",
        }
    }

    pub fn parse(s: &str) -> Option<How> {
        [How::Key, How::Client, How::Nothing].into_iter().find(|h| h.word() == s)
    }
}

/// Where a door's key is.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Kept {
    #[default]
    Nowhere,
    /// Typed on the page: its locked text.
    Sealed(String),
    /// Given by the server's environment: the end of its name, after `LOREFILE_MCP_`.
    Given(String),
}

/// Which of an entry's two doors. This version has the one for reading alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Door {
    #[default]
    Read,
    Change,
}

/// One door: an address, and how Lorefile signs in there.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Gate {
    pub address: String,
    pub how: How,
    /// The header its key goes in; empty: `Authorization: Bearer`.
    pub header: String,
    pub client_id: String,
    pub key: Kept,
    /// Since when the key is there, and who put it.
    pub key_at: i64,
    pub key_by: String,
    /// Where a client ID and secret are traded for a token, as the owner said yes to.
    pub sign_in: SignIn,
    /// The MCP version that worked last.
    pub era: String,
    pub looked_at: i64,
    /// What is wrong with it now, for its owner, and since when.
    pub trouble: Option<(String, i64)>,
    /// It has more tools than Lorefile keeps.
    pub more: bool,
}

/// One MCP somebody added, for one place: QA and production are two.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub name: String,
    pub production: bool,
    pub stopped: bool,
    pub read: Gate,
    /// A door for changing things. None in this version: one that a later Lorefile wrote is kept, and never used.
    pub change: Option<Gate>,
    pub tools: Vec<Tool>,
    pub may: Vec<May>,
    /// Who said that the reading login can only read, and when.
    pub login_reads: Option<(String, i64)>,
    /// Its record can't be read, and why: nobody may use it, and it can only be removed.
    pub broken: Option<String>,
    /// What the place it is kept in says of this read: a save asks to find it unchanged.
    version: String,
}

/// One of its tools.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tool {
    pub name: String,
    pub door: Door,
    pub on: bool,
    /// The fingerprint of the tool the owner approved; of one never approved, as it was last seen.
    pub print: String,
    pub says: Says,
    /// Its words and arguments as the owner approved them: what the AI is given. Of a tool that isn't on, the start of its
    /// words alone.
    pub words: String,
    pub args: Value,
    /// It takes an address, so no quick pick gives it: the owner ticks it by hand, or nobody has it.
    pub address: bool,
    /// The owner ticked that they checked it only reads, as the server doesn't say.
    pub owner_checked: bool,
    /// Who switched it last, and when.
    pub by: String,
    pub at: i64,
    /// It differs from the one approved, so it is off until the owner looks.
    pub changed: Option<Changed>,
}

/// What a tool became after it was approved.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Changed {
    pub at: i64,
    /// The server doesn't have it any more.
    pub gone: bool,
    pub print: String,
    pub says: Says,
    pub words: String,
    pub args: Value,
}

fn gs(f: &Value, k: &str) -> String {
    f[k].as_str().unwrap_or_default().to_string()
}

fn gi(f: &Value, k: &str) -> i64 {
    f[k].as_i64().unwrap_or(0)
}

fn gb(f: &Value, k: &str) -> bool {
    f[k] == true
}

/// A tool's arguments are kept as one text: they may nest as deep as JSON is read at all, and a record around them would
/// then not be read back.
fn gj(f: &Value, k: &str) -> Value {
    f[k].as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Null)
}

fn js(v: &Value) -> Value {
    if v.is_null() { json!("") } else { json!(v.to_string()) }
}

impl Tool {
    fn from(f: &Value) -> Tool {
        let c = &f["changed"];
        let changed = c.is_object().then(|| Changed { at: gi(c, "at"), gone: gb(c, "gone"), print: gs(c, "print"), says: Says::parse(&gs(c, "says")), words: gs(c, "words"), args: gj(c, "args") });
        let door = if f["door"] == "change" { Door::Change } else { Door::Read };
        let args = gj(f, "args");
        // (a record from before this was kept says it by its arguments)
        let address = gb(f, "address") || address::taken(&args).is_some();
        Tool { name: gs(f, "name"), door, on: gb(f, "on"), print: gs(f, "print"), says: Says::parse(&gs(f, "says")), words: gs(f, "words"), args, address, owner_checked: gb(f, "checked"), by: gs(f, "by"), at: gi(f, "at"), changed }
    }

    fn json(&self) -> Value {
        let door = if self.door == Door::Change { "change" } else { "read" };
        let mut f = json!({ "name": self.name, "door": door, "on": self.on, "print": self.print, "says": self.says.word(), "words": self.words, "args": js(&self.args), "checked": self.owner_checked, "by": self.by, "at": self.at });
        if self.address {
            f["address"] = json!(true);
        }
        if let Some(c) = &self.changed {
            f["changed"] = json!({ "at": c.at, "gone": c.gone, "print": c.print, "says": c.says.word(), "words": c.words, "args": js(&c.args) });
        }
        f
    }

    /// A tool as it is seen, off.
    fn off(seen: &Seen) -> Tool {
        Tool { name: seen.name.clone(), print: seen.print.clone(), says: seen.says, words: short(&seen.words), address: seen.address, ..Default::default() }
    }

    /// Whether it only reads: its server says so, or says nothing and the owner checked. Anything else counts as changing.
    pub fn reads(&self) -> bool {
        self.says == Says::Reads || (self.says == Says::Nothing && self.owner_checked)
    }

    /// How much of it is kept in full.
    fn kept(&self) -> usize {
        if self.on || self.changed.is_some() { self.words.len() + self.args.to_string().len() } else { 0 }
    }
}

impl Gate {
    fn from(f: &Value) -> Result<Gate, String> {
        if !f.is_object() || gs(f, "address").is_empty() {
            return Err("it has no address".into());
        }
        let key = match (f["key"]["sealed"].as_str(), f["key"]["env"].as_str()) {
            (Some(s), None) => Kept::Sealed(s.to_string()),
            (None, Some(n)) => Kept::Given(keeper::given_name(n)?),
            (None, None) => Kept::Nowhere,
            _ => return Err("its key is in two places".into()),
        };
        let trouble = gs(f, "trouble");
        let s = &f["sign_in"];
        Ok(Gate {
            address: gs(f, "address"),
            how: How::parse(&gs(f, "how")).ok_or("how it signs in isn't known here")?,
            header: gs(f, "header"),
            client_id: gs(f, "client_id"),
            key,
            key_at: gi(&f["key"], "at"),
            key_by: gs(&f["key"], "by"),
            sign_in: SignIn { at: gs(s, "at"), resource: gs(s, "resource"), in_form: gb(s, "in_form") },
            era: gs(f, "era"),
            looked_at: gi(f, "looked_at"),
            trouble: (!trouble.is_empty()).then(|| (trouble, gi(f, "trouble_at"))),
            more: gb(f, "more"),
        })
    }

    fn json(&self) -> Value {
        let mut f = json!({ "address": self.address, "how": self.how.word(), "era": self.era, "looked_at": self.looked_at });
        for (k, v) in [("header", &self.header), ("client_id", &self.client_id)] {
            if !v.is_empty() {
                f[k] = json!(v);
            }
        }
        match &self.key {
            Kept::Nowhere => {}
            Kept::Sealed(s) => f["key"] = json!({ "sealed": s, "at": self.key_at, "by": self.key_by }),
            Kept::Given(n) => f["key"] = json!({ "env": n, "at": self.key_at, "by": self.key_by }),
        }
        if !self.sign_in.at.is_empty() {
            f["sign_in"] = json!({ "at": self.sign_in.at, "resource": self.sign_in.resource, "in_form": self.sign_in.in_form });
        }
        if let Some((w, at)) = &self.trouble {
            (f["trouble"], f["trouble_at"]) = (json!(w), json!(at));
        }
        if self.more {
            f["more"] = json!(true);
        }
        f
    }

    /// It names another sign-in address than the one its owner said yes to.
    pub fn sign_in_moved(&self) -> bool {
        self.trouble.as_ref().is_some_and(|(w, _)| w.starts_with(MOVED))
    }
}

impl Entry {
    /// Its text, as the place for the lists keeps it.
    pub fn text(&self) -> String {
        let mut f = json!({ "name": self.name, "production": self.production, "stopped": self.stopped, "read": self.read.json(), "tools": self.tools.iter().map(Tool::json).collect::<Vec<_>>(), "may": self.may.iter().map(May::json).collect::<Vec<_>>() });
        if let Some(c) = &self.change {
            f["change"] = c.json();
        }
        if let Some((by, at)) = &self.login_reads {
            f["login_reads"] = json!({ "by": by, "at": at });
        }
        f.to_string()
    }

    /// What a record says. One that can't be read whole is nobody's: a line of it left out could open it to somebody that
    /// line kept out.
    pub fn of(r: &TeamToolsRecord) -> Entry {
        let broken = |why: String| Entry { name: r.name.clone(), production: true, broken: Some(why), version: r.version.clone(), ..Default::default() };
        let f: Value = match serde_json::from_str(&r.text) {
            Ok(f) => f,
            Err(e) => return broken(format!("it isn't JSON ({})", e.classify_words())),
        };
        let read = || -> Result<Entry, String> {
            if gs(&f, "name") != r.name || !valid_name(&r.name) {
                return Err("it has another name inside".into());
            }
            let may = match &f["may"] {
                Value::Array(all) => all.iter().map(May::parse).collect::<Result<_, _>>()?,
                Value::Null => Vec::new(),
                _ => return Err("who may use it isn't a list".into()),
            };
            Ok(Entry {
                name: r.name.clone(),
                // no mark counts as production
                production: f["production"] != false,
                stopped: gb(&f, "stopped"),
                read: Gate::from(&f["read"])?,
                change: if f["change"].is_null() { None } else { Some(Gate::from(&f["change"])?) },
                tools: f["tools"].as_array().into_iter().flatten().map(Tool::from).collect(),
                may,
                login_reads: f["login_reads"].is_object().then(|| (gs(&f["login_reads"], "by"), gi(&f["login_reads"], "at"))),
                broken: None,
                version: r.version.clone(),
            })
        };
        read().unwrap_or_else(broken)
    }

    /// The door a tool goes through, when the entry has it.
    pub fn door(&self, door: Door) -> Option<&Gate> {
        match door {
            Door::Read => Some(&self.read),
            Door::Change => self.change.as_ref(),
        }
    }

    /// Its tools that are on.
    #[cfg(test)]
    pub fn on(&self) -> impl Iterator<Item = &Tool> {
        self.tools.iter().filter(|t| t.on)
    }

    fn tool(&mut self, name: &str) -> Option<&mut Tool> {
        self.tools.iter_mut().find(|t| t.name == name)
    }

    /// `PRODUCTION` or not, as a sentence has it.
    pub fn mark(&self) -> &'static str {
        mark(self.production)
    }
}

pub fn mark(production: bool) -> &'static str {
    if production { "production" } else { "not production" }
}

/// What kind of JSON error, without a word of the text.
trait ClassifyWords {
    fn classify_words(&self) -> &'static str;
}

impl ClassifyWords for serde_json::Error {
    fn classify_words(&self) -> &'static str {
        match self.classify() {
            serde_json::error::Category::Eof => "it ends too early",
            _ => "a sign is out of place",
        }
    }
}

/// A service's words with what a browser wouldn't show made visible: letters that are drawn as nothing, or join, hide or
/// turn text around (Unicode's own list of those, and the empty Braille one), which could carry something to the AI that
/// the owner never saw; and a long gap, down the page or along a line, which could push something out of sight.
pub fn visible(s: &str) -> String {
    let hides = |c: char| {
        (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
    };
    // the one mark that says "in color", right after a sign or an emoji, is everyday writing
    let sign = |c: char| matches!(c, '\u{203c}'..='\u{2049}' | '\u{2122}'..='\u{27ff}' | '\u{2900}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}');
    let (mut out, mut before, mut spaces) = (String::with_capacity(s.len()), ' ', 0);
    for c in s.chars().map(Some).chain([None]) {
        if c.is_some_and(|c| c.is_whitespace() && c != '\n' && !hides(c)) {
            spaces += 1;
            out.extend(c);
            continue;
        }
        if spaces > 80 {
            out.truncate(out.trim_end_matches(|c: char| c.is_whitespace() && c != '\n').len());
            out.push_str(&format!("[{} spaces]", spaces));
        }
        spaces = 0;
        let Some(c) = c else { break };
        if hides(c) && !(c == '\u{fe0f}' && sign(before)) {
            out.push_str(&format!("[U+{:04X}]", c as u32));
        } else {
            out.push(c);
        }
        before = c;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut gap = 0;
    for line in out.split('\n').map(Some).chain([None]) {
        if line.is_some_and(|l| l.trim().is_empty()) {
            gap += 1;
            continue;
        }
        if gap > 3 {
            lines.push(format!("[{} empty lines]", gap));
        } else {
            lines.extend(std::iter::repeat_n(String::new(), gap));
        }
        gap = 0;
        lines.extend(line.map(str::to_string));
    }
    lines.join("\n")
}

/// The start of a text, on one line.
pub fn short(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(SHORT) {
        Some((i, _)) => format!("{}…", one[..i].trim_end()),
        None => one,
    }
}

/// A name for an entry: lowercase letters, digits and dashes, 40 at most.
pub fn valid_name(n: &str) -> bool {
    (1..=40).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !n.starts_with('-') && !n.ends_with('-')
}

// ---------------------------------------------------------------------------
// A workspace's team tools, for one request
// ---------------------------------------------------------------------------

/// What a running server remembers between requests: keys an app's lock opened, tokens traded for, and what is running.
#[derive(Default)]
pub struct Memory {
    keys: Mutex<HashMap<(Place, String), (Instant, Secret)>>,
    /// By place and where its secret is, until when each is used; and the secret it was traded for, as one that was
    /// replaced outside is another.
    tokens: Mutex<HashMap<(Place, Secret), (Instant, Secret)>>,
    running: Arc<Mutex<HashMap<String, usize>>>,
    /// This minute's calls, by who made them (`TeamToolsLimits`).
    counted: Mutex<(i64, HashMap<String, u32>)>,
    /// Who had too many calls refused, and in which minute: nothing more of theirs is looked at in it.
    blocked: Mutex<HashMap<String, i64>>,
}

impl std::hash::Hash for Secret {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.open().hash(h)
    }
}

impl Memory {
    /// Drop what is held in memory of an entry's key.
    fn forget(&self, name: &str) {
        lock(&self.keys).retain(|(p, _), _| p.name != name);
        lock(&self.tokens).retain(|(p, _), _| p.name != name);
    }

    /// Drop the keys and tokens whose time is over, also when nobody asks for one again.
    fn tidy(&self) {
        lock(&self.keys).retain(|_, (at, _)| at.elapsed() < KEEP);
        lock(&self.tokens).retain(|_, (until, _)| *until > Instant::now());
    }
}

/// What this process remembers of a caller within a minute, for a server with no place of its app's for it.
impl TeamToolsLimits for Memory {
    fn count(&self, _workspace: &str, who: &str, minute: i64) -> Result<u32, String> {
        let mut all = lock(&self.counted);
        if all.0 != minute {
            *all = (minute, HashMap::new());
        }
        let n = all.1.entry(who.to_string()).or_default();
        *n = n.saturating_add(1);
        Ok(*n)
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One workspace's team tools, as one request uses them.
pub struct Tools<'a> {
    /// What the places are asked for.
    pub ws: &'a str,
    pub lists: &'a dyn TeamToolsLists,
    pub lock: &'a dyn TeamToolsLock,
    /// The lock is an app's, which may be far away: what it opened is kept for a few minutes.
    pub lock_far: bool,
    pub log: &'a dyn TeamToolsLog,
    pub limits: &'a dyn TeamToolsLimits,
    pub doors: Arc<Doors>,
    pub memory: &'a Memory,
    /// How many outside calls may run at once for this workspace.
    pub here_at_once: usize,
    /// And over every space of the process.
    pub most_at_once: usize,
}

/// Its place can't be read or written: what the owner reads, with the reason the place gave.
fn store(e: String) -> Why {
    (502, format!("The team's tools can't be read or saved just now: {}. Try again.", e.trim_end_matches('.')))
}

/// A change that keeps failing because others save at the same moment.
fn busy() -> Why {
    (409, "It kept changing at the same moment. Try again.".into())
}

/// Why a server without a login has no team tools.
pub const NEEDS_SIGN_IN: &str = "--team-tools needs a sign-in: with --no-auth everybody who reaches this server is its owner, so anybody could read with the team's keys. Leave one of the two out";

pub const REMOVED: &str = "It was removed, or was never here.";

impl Tools<'_> {
    /// Every entry, by name.
    pub fn all(&self) -> Result<Vec<Entry>, String> {
        let mut all: Vec<Entry> = self.lists.all(self.ws)?.iter().map(Entry::of).collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(all)
    }

    /// The same, for what asks who any of them names: one that can't be read may name anybody, so then nobody can say.
    pub fn all_read(&self) -> Result<Vec<Entry>, Why> {
        let all = self.all().map_err(store)?;
        match all.iter().find(|e| e.broken.is_some()) {
            Some(e) => Err((409, format!("{}'s record isn't what this Lorefile writes, so nobody can say who may use it. Remove it, and add it again.", e.name))),
            None => Ok(all),
        }
    }

    pub fn one(&self, name: &str) -> Result<Option<Entry>, String> {
        if !valid_name(name) {
            return Ok(None);
        }
        Ok(self.lists.one(self.ws, name)?.as_ref().filter(|r| r.name == name).map(Entry::of))
    }

    /// The entry, when its record can be read.
    fn there(&self, name: &str) -> Result<Entry, Why> {
        let e = self.one(name).map_err(store)?.ok_or_else(|| (404, REMOVED.to_string()))?;
        match &e.broken {
            None => Ok(e),
            Some(why) => Err((409, format!("{}'s record can't be read: {}. Remove it, and add it again.", name, why))),
        }
    }

    /// Read an entry, change it and save it, as long as nobody else wrote in between: then it is read and changed again, so
    /// of two saves at once neither is lost.
    pub fn change<T>(&self, name: &str, mut f: impl FnMut(&mut Entry) -> Result<T, Why>) -> Result<(Entry, T), Why> {
        self.change_if(name, |_| false, &mut f)
    }

    /// The same, but when the record is `enough` as it is now, it is given back unchanged.
    fn change_if<T>(&self, name: &str, enough: impl Fn(&Entry) -> bool, f: &mut impl FnMut(&mut Entry) -> Result<T, Why>) -> Result<(Entry, T), Why> {
        for n in 0..TRIES {
            wait_a_little(n);
            let mut e = self.there(name)?;
            if enough(&e) {
                let given = f(&mut e.clone())?;
                return Ok((e, given));
            }
            let given = f(&mut e)?;
            if self.lists.save(self.ws, name, Some(&e.text()), Some(&e.version)).map_err(store)? {
                return Ok((e, given));
            }
        }
        Err(busy())
    }

    /// The one place a door's key opens.
    fn place(&self, name: &str, g: &Gate) -> Result<Place, String> {
        Ok(Place { ws: self.lists.id(self.ws)?, name: name.to_string(), address: g.address.clone(), sign_in: g.sign_in.at.clone() })
    }

    /// A line for calls to one door.
    fn line(&self, g: &Gate) -> Line {
        Line::open(&self.doors, &g.address)
    }

    /// Why the key of a door can't be opened now, if it can't: what the page says before anybody's call fails.
    pub fn no_key(&self, name: &str, g: &Gate) -> Option<String> {
        (g.how != How::Nothing).then(|| self.key(name, g).err()).flatten()
    }

    /// The key of a door, in the clear. Err: why not, in words for the owner, with nothing of the key.
    fn key(&self, name: &str, g: &Gate) -> Result<(Place, Secret), String> {
        let place = self.place(name, g)?;
        self.memory.tidy();
        let key = match &g.key {
            Kept::Nowhere => return Err(AGAIN.into()),
            Kept::Given(n) => keeper::given(&self.doors, n, &g.address, &g.sign_in.at)?,
            Kept::Sealed(s) => {
                let which = (place.clone(), s.clone());
                if let Some((_, k)) = self.lock_far.then(|| lock(&self.memory.keys).get(&which).cloned()).flatten() {
                    return Ok((place, k));
                }
                let key = self.lock.unlock(self.ws, &place.tie(), s).map(Secret::new).map_err(|e| if self.lock_far { format!("its key can't be unlocked just now ({})", e) } else { format!("{} ({})", AGAIN, e) })?;
                if self.lock_far {
                    lock(&self.memory.keys).insert(which, (Instant::now(), key.clone()));
                }
                key
            }
        };
        if key.open().trim().is_empty() {
            return Err(AGAIN.into());
        }
        Ok((place, key))
    }

    /// What is sent with a call to an MCP, and whether it is a token from before.
    fn sign(&self, line: &Line, name: &str, g: &Gate) -> Result<(Signed, bool), Wrong> {
        if g.how == How::Nothing {
            return Ok((Signed::default(), false));
        }
        let (place, key) = self.key(name, g).map_err(Wrong::NoKey)?;
        if g.how == How::Key {
            return Ok((Signed::with_key(&g.header, key), false));
        }
        let which = (place, key.clone());
        if let Some((_, token)) = lock(&self.memory.tokens).get(&which).filter(|(until, _)| *until > Instant::now()).cloned() {
            return Ok((Signed::with_token(token, key), true));
        }
        let (token, lasts) = trade(line, &self.sign_in_now(line, g)?, &g.client_id, &key)?;
        if let Some(used) = lasts.checked_sub(TOKEN_REST).filter(|d| !d.is_zero()) {
            lock(&self.memory.tokens).insert(which, (Instant::now() + used, token.clone()));
        }
        Ok((Signed::with_token(token, key), false))
    }

    /// Where a door's ID and secret go, asked again before each trade: if the server names another address than the one the
    /// owner said yes to, nothing is sent. One that doesn't say, or can't be asked now, keeps the owner's.
    fn sign_in_now(&self, line: &Line, g: &Gate) -> Result<SignIn, Wrong> {
        let time = line.left().ok_or(Wrong::Slow)?.min(Duration::from_secs(10));
        match find_sign_in(&line.aside(time), &g.address) {
            Ok(Some(now)) if now.at != g.sign_in.at => Err(Wrong::SignInMoved(now.at)),
            Ok(Some(now)) => Ok(now),
            _ => Ok(g.sign_in.clone()),
        }
    }

    /// Ask an MCP something, signed: what it gave, and the version it speaks. A token from before that is refused is traded
    /// for a new one, once: the server took nothing of the request then.
    fn with_client<T>(&self, line: &Line, name: &str, g: &Gate, ask: impl Fn(&mut Client) -> Result<T, Wrong>) -> Result<(T, String), Wrong> {
        for _ in 0..2 {
            let (signed, from_before) = self.sign(line, name, g)?;
            let mut client = Client::new(line, &g.address, signed, &g.era);
            match ask(&mut client) {
                Err(Wrong::KeyRefused(401)) if from_before => lock(&self.memory.tokens).retain(|(p, _), _| p.name != name),
                given => return given.map(|v| (v, client.era().to_string())),
            }
        }
        Err(Wrong::KeyRefused(401))
    }

    /// Look at an entry's tools again and save what they are now. The list too, for whoever wants a tool in full. Many calls
    /// may look at the same moment: one saves, and the others go by what it saved.
    fn look(&self, line: &Line, e: &Entry) -> Result<(Entry, Listed), NotLooked> {
        let (before, began) = (e.read.looked_at, now_secs());
        let (now, era) = self.with_client(line, &e.name, &e.read, |c| c.list()).map_err(NotLooked::Server)?;
        let at = now_secs();
        let (e, _) = self
            .change_if(&e.name, |e| e.read.looked_at > before && e.read.looked_at >= began, &mut |now_is| {
                // the same door still: one of this name that was added again has an address of its own
                if now_is.read.address != e.read.address {
                    return Err((409, "It changed at the same moment. Look again.".into()));
                }
                hold_to(now_is, &now, at);
                now_is.read.era = era.clone();
                Ok(())
            })
            .map_err(NotLooked::Record)?;
        Ok((e, now))
    }

    /// Note what is wrong with an entry, or that nothing is, and the version it speaks, when that differs from what its record
    /// says. A note that can't be kept is no reason to fail a call.
    fn note(&self, e: &Entry, trouble: Option<String>, era: Option<&str>) {
        let same = e.read.trouble.as_ref().map(|(w, _)| w) == trouble.as_ref() && era.is_none_or(|v| v == e.read.era);
        if same {
            return;
        }
        let _ = self.change(&e.name, |now| {
            if now.read.address != e.read.address {
                return Ok(());
            }
            if now.read.trouble.as_ref().map(|(w, _)| w) != trouble.as_ref() {
                now.read.trouble = trouble.clone().map(|w| (w, now_secs()));
            }
            if let Some(v) = era {
                now.read.era = v.to_string();
            }
            Ok(())
        });
    }

    /// A line in the log of something the owner did. What may still fail goes through `done`, never here. Err: it can't be
    /// written.
    fn told(&self, by: &str, did: &str) -> Result<(), Why> {
        let at = now_ms();
        let line = json!({ "at": at, "who": by, "did": did });
        self.log.start(self.ws, at, &line.to_string()).map(|_| ()).map_err(|e| (503, format!("The log can't be written, so nothing was changed: {}.", e.trim_end_matches('.'))))
    }

    /// Say in the log what the owner does, and do it. One that wasn't saved after all gets a second line that says so.
    pub fn done<T>(&self, by: &str, did: &str, f: impl FnOnce() -> Result<T, Why>) -> Result<T, Why> {
        self.told(by, did)?;
        f().inspect_err(|_| {
            let _ = self.told(by, &format!("{}{}", did, NOT_SAVED));
        })
    }

    /// The log's newest lines, as the page shows them; `below`: from before that time.
    pub fn lines(&self, below: Option<i64>, most: usize) -> Result<Vec<Value>, String> {
        let oldest = now_ms() - LOG_DAYS * 86_400_000;
        Ok(self.log.latest(self.ws, below, most)?.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|l| gi(l, "at") >= oldest).collect())
    }
}

/// How the second line ends that is about something which wasn't done after all. Nothing is told of it as an event
/// (`serve_team_tools::Telling`).
pub const NOT_SAVED: &str = ": that wasn't saved";

/// What a key that can't be opened asks for.
pub const AGAIN: &str = "Type this key again";

/// Those who met once would meet again.
fn wait_a_little(n: usize) {
    if n > 0 {
        let odd = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_micros() as u64 % 40).unwrap_or_default();
        std::thread::sleep(Duration::from_millis(10 * n as u64 + odd));
    }
}

/// Hold an entry's record to what its server lists now. A tool that is on and differs from the one approved, or is gone, is
/// switched off, and what it became is kept beside it. One that is off follows the server; a new one starts off.
fn hold_to(e: &mut Entry, now: &Listed, at: i64) {
    let (mut had, other): (Vec<Tool>, Vec<Tool>) = std::mem::take(&mut e.tools).into_iter().partition(|t| t.door == Door::Read);
    let mut take = |name: &str| had.iter().position(|t| t.name == name).map(|i| had.remove(i));
    let mut tools: Vec<Tool> = now
        .tools
        .iter()
        .map(|seen| match take(&seen.name) {
            Some(t) if t.on && t.print == seen.print => t,
            // waiting for the owner, or changed this moment; `at` stays when it first did
            Some(t) if t.on || t.changed.is_some() => {
                let since = t.changed.as_ref().map(|c| c.at).unwrap_or(at);
                Tool { on: false, changed: Some(Changed { at: since, gone: false, print: seen.print.clone(), says: seen.says, words: seen.words.clone(), args: seen.args.clone() }), ..t }
            }
            Some(t) => Tool { by: t.by, at: t.at, ..Tool::off(seen) },
            None => Tool::off(seen),
        })
        .collect();
    // those the server doesn't list any more: an approved one stays to be looked at
    tools.extend(had.into_iter().filter(|t| t.on || t.changed.is_some()).map(|t| {
        let since = t.changed.as_ref().map(|c| c.at).unwrap_or(at);
        Tool { on: false, changed: Some(Changed { at: since, gone: true, ..Default::default() }), ..t }
    }));
    // what they became is kept in full as far as there is room; past it, the start of their words (the owner reads each in
    // full before it is on again)
    let mut room = CHANGED_MAX;
    for c in tools.iter_mut().filter_map(|t| t.changed.as_mut()) {
        let size = c.words.len() + c.args.to_string().len();
        if size > room {
            (c.words, c.args) = (short(&c.words), Value::Null);
        } else {
            room -= size;
        }
    }
    tools.extend(other);
    (e.tools, e.read.more, e.read.looked_at, e.read.trouble) = (tools, now.more, at, None);
}

/// Why a look came to nothing: the server, or Lorefile's own record.
enum NotLooked {
    Server(Wrong),
    Record(Why),
}

/// How the trouble of an entry that signs in somewhere else now starts.
const MOVED: &str = "It signs in at ";

/// What is wrong with an entry, for its owner; None for what passes by itself.
fn trouble_of(w: &Wrong) -> Option<String> {
    Some(match w {
        Wrong::KeyRefused(_) => "Key refused".into(),
        Wrong::NoKey(why) => why.clone(),
        Wrong::SignInMoved(to) => format!("{}{} now, so nothing is sent", MOVED, to),
        Wrong::Address(why) => format!("Lorefile can't call it: {}", why),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
