//! Named agent tokens (#43): one bearer token per tool that doesn't sign in with OAuth (Open WebUI,
//! LM Studio, a nightly script), each with its own level, its own "may read private definitions"
//! and its own caller name. Inside the server a named token is a connection without the sign-in:
//! a guest, whose level decides the propose tools, whose `--private` decides `include_private`,
//! and whose `--as` is its caller (#42's "Acts as").
//!
//! `lorefile token add` makes one and prints it once; Lorefile keeps only its SHA-256, in
//! `<dir>/.lorefile/tokens.json` (mode 0600, written through a temporary file and a rename). A
//! 256-bit random token needs no slow hash, as `oauth.rs` says for its own. The server reads the
//! file again when its size or time changes, so a token made or revoked from the command line
//! counts from the next request. It never rewrites `tokens.json` when a token is used: "last
//! used" goes to `tokens-used.json`, so a save can't race a revoke and put a token back. A file
//! that can't be read turns every named token off, never on.

use crate::mcp::ToolSet;
use crate::oauth::{hash, random, stamp, write_private};
use crate::serve::same_token;
use crate::team::Person;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

/// What every named token starts with: the server takes no other bearer as one.
pub const PREFIX: &str = "lft_";
/// The most named tokens a folder keeps, customer keys left out.
pub const MAX: usize = 100;
/// The most customer keys a folder keeps (one per customer, made by an operator's own code): their own count, so an
/// operator is never stopped at 100 customers, and they never use up the room of the folder's other tokens.
pub const MAX_CUSTOMER: usize = 1000;
/// The words a check ends with for a token made without `--as` (#42): its `caller` is never taken.
pub const UNNAMED: &str = "This token acts as no caller: a person makes it again with --as (lorefile token add <name> --as <caller>).";
/// What a read-only token is told when it calls a propose tool.
pub const READ_ONLY: &str = "this token may only read; a person makes one that may suggest with `lorefile token add <name> --level propose`";
/// "Last used" is saved at most this often per token, in seconds.
pub(crate) const USE_SAVE_EVERY: i64 = 300;
/// The file's version when no token names its spaces: what 0.4.4 and earlier read and write.
const VERSION: u32 = 1;
/// The file's version once a token names its spaces (#78, decision 5): an older Lorefile refuses a
/// version it doesn't know and turns every named token off, rather than reading the file without
/// the lists and giving a token every space.
const VERSION_SPACES: u32 = 2;
/// The file's version once a token belongs to a person (#108), for the same reason: read without its
/// owner it would outlive them.
const VERSION_PEOPLE: u32 = 3;
/// The file's version once it holds a customer key or a key-making key (customer keys, specs/2026-12-19-client-data-with-context.md,
/// Part 3): an older Lorefile turns every named token off, rather than reading a customer key without its limits.
const VERSION_KEYS: u32 = 4;
/// The file's version once a token says what it is for, when it ends or that it uses the team's other tools
/// (specs/2027-01-01-team-tools-open-source.md, Part 5): an older Lorefile turns every named token off, rather than reading
/// a key without its end.
const VERSION_APP_KEYS: u32 = 5;
/// How long a secret that was replaced still works, in seconds: seven days, for the program to get the new one.
#[cfg(feature = "team-tools")]
const OLD_SECRET: i64 = 7 * 86_400;
/// What a token's `team_tools` says when its person lets this AI app read with the team's other tools.
pub const TOOLS_READ: &str = "read";
/// The tools a customer key may be offered, at most (Part 3.1): it reads definitions, and nothing else.
pub const CUSTOMER_TOOLS: [&str; 10] = ["summary", "can_answer", "describe", "search", "list", "where_is", "constraints_for", "validate", "neighbors", "releases"];
/// The most tokens one person keeps for their AI apps, so nobody uses up the folder's.
pub const MAX_THEIRS: usize = 20;

/// What a token may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "cli", derive(clap::ValueEnum))]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// It can't suggest: no propose tools.
    Read,
    /// What it suggests always waits for a person.
    Propose,
    /// What it suggests is written when the server runs with --allow-edit, marked unverified.
    Direct,
}

impl Level {
    /// `read`, `propose` or `direct`, as the file and `--json` write it.
    pub fn word(self) -> &'static str {
        match self {
            Level::Read => "read",
            Level::Propose => "propose",
            Level::Direct => "direct",
        }
    }

    /// What a person reads: the flag's word first, then what it means (`direct (writes straight in
    /// when the server allows edits)`): `direct` only suggests on a server without `--allow-edit`.
    pub fn words(self) -> &'static str {
        match self {
            Level::Read => "read (read only)",
            Level::Propose => "propose (may suggest)",
            Level::Direct => "direct (writes straight in when the server allows edits)",
        }
    }
}

/// One token's rights, from a valid bearer.
#[derive(Debug, Clone)]
pub struct Grant {
    pub name: String,
    pub level: Level,
    /// It may pass `include_private` (`--private`).
    pub private: bool,
    /// The caller its checks carry (`--as`); `None`: it acts as no caller.
    pub acts_as: Option<String>,
    /// When it was made (seconds since 1970).
    pub created: i64,
    /// The tools it is offered (`--tools`, #40), whatever the server's set; `None` takes the server's.
    pub tools: Option<ToolSet>,
    /// The spaces it reaches (`--space`, #78), by id; `None`: every space.
    pub spaces: Option<Vec<String>>,
    /// Whose AI app it is, and what they call the app (#108); `None`: the owner's, made on the command line.
    pub person: Option<(Person, String)>,
    /// A customer key (Part 3.1): read only, one space, never private, the customer tools at most, answers that
    /// never name Lorefile. Its limits are fixed: the file that says otherwise turns every named token off.
    pub customer: bool,
    /// A key-making key (Part 3.2): it makes, lists, shows and revokes customer keys on `/api/keys`, and reads no space.
    pub makes_keys: bool,
    /// What the team's other tools know it by (`key_id`): never another key's, also not a later one of the same name.
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub id: String,
    /// An app key: for production, or not. `None`: nobody said, so it gets none of the team's other tools.
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub production: Option<bool>,
    /// The most calls it makes to them in a minute, when the owner changed it.
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub calls: Option<u32>,
    /// A person's own AI app: the person lets it read with the tools they may use.
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub team_tools: bool,
}

impl Grant {
    /// `agent via MCP (token "nightly", made 5 Dec)`: the author in proposals, the activity log,
    /// commits and trust.yaml. The quote marks can't come from `initialize`, whose name refuses them.
    /// A person's AI app says whose it is: `agent via MCP (token "Claude", made 5 Dec, for Sam)`.
    pub fn label(&self) -> String {
        let day = chrono::DateTime::from_timestamp(self.created, 0).map(|d| d.format("%-d %b").to_string()).unwrap_or_default();
        let name = self.person.as_ref().map(|(_, app)| app).unwrap_or(&self.name);
        format!("{} (token \"{}\", made {}{})", crate::mcp::VIA, name, day, crate::mcp::for_words(self.person.as_ref().map(|(p, _)| p.name.as_str())))
    }
}

/// One token as `tokens.json` keeps it: never the token, only its hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    name: String,
    hash: String,
    level: Level,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    private: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acts_as: Option<String>,
    created: String,
    /// `--tools` as `ToolSet::flag` writes it (`core`, `summary,validate`), left out when not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tools: Option<String>,
    /// `--space` (#78): the spaces it reaches, by id, left out for every space. A file that holds one
    /// is written as version 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spaces: Option<Vec<String>>,
    /// The person whose AI app it is (#108), and what they call the app. A file that holds one is
    /// written as version 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    person: Option<Person>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app: Option<String>,
    /// A customer key (Part 3.1). A file that holds one is written as version 4.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    customer: bool,
    /// A key-making key (Part 3.2). A file that holds one is written as version 4.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    makes_keys: bool,
    /// Who made a customer key: the key-making key's name, or the person who made it on the page or the command line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    made_by: Option<String>,
    /// An app key (team tools, Part 5): for production, or not, for good. A file that holds one of these fields is written
    /// as version 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    production: Option<bool>,
    /// What the key is for, in the owner's words.
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    about: Option<String>,
    /// Who looks after it; none: the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    holder: Option<Person>,
    /// When it ends, RFC 3339; none: never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ends: Option<String>,
    /// The most calls it makes to the team's other tools in a minute; none: what every key gets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    calls: Option<u32>,
    /// The hash of its first secret, once that was replaced: what it is known by (`key_id`, `bucket/current.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first: Option<String>,
    /// The secret before this one, which works a while longer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old: Option<Old>,
    /// A person's own AI app (`read`): it may read with the team's other tools, as far as its person may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team_tools: Option<String>,
}

/// A secret that was replaced, until it stops.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Old {
    hash: String,
    until: String,
}

/// A stored moment, in seconds since 1970. One that can't be read is long ago: what should have ended has.
pub(crate) fn moment(t: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(t).map(|t| t.timestamp()).unwrap_or(0)
}

/// What a key is known by in `team-tools.json`: made from its first secret's hash, so a key that takes an old one's name
/// is another key, every server that shares a bucket has the same one, and it stays when the secret is replaced.
fn key_id(first: &str) -> String {
    hash(&format!("lorefile-key-id:v1:{}", first)).trim_start_matches("sha256:").chars().take(16).collect()
}

impl Stored {
    /// A new token that may do nothing yet beyond `level`.
    fn new(name: &str, token: &str, level: Level) -> Stored {
        Stored { name: name.to_string(), hash: hash(token), level, private: false, acts_as: None, created: stamp(chrono::Utc::now().timestamp()), tools: None, spaces: None, person: None, app: None, customer: false, makes_keys: false, made_by: None, production: None, about: None, holder: None, ends: None, calls: None, first: None, old: None, team_tools: None }
    }

    fn id(&self) -> String {
        key_id(self.first.as_deref().unwrap_or(&self.hash))
    }

    /// Whether it has ended: it is then refused as one that was revoked.
    fn ended(&self, now: i64) -> bool {
        self.ends.as_deref().is_some_and(|t| moment(t) <= now)
    }

    /// Whether it says something only version 5 knows.
    fn is_v5(&self) -> bool {
        self.app_key() || self.first.is_some() || self.old.is_some() || self.team_tools.is_some()
    }

    fn app_key(&self) -> bool {
        self.production.is_some() || self.about.is_some() || self.holder.is_some() || self.ends.is_some() || self.calls.is_some()
    }

    /// Whether `h` is the hash of its secret, or of the one before it while that still works.
    fn takes(&self, h: &str, now: i64) -> bool {
        (hash_ok(&self.hash) && same_token(h, &self.hash)) || self.old.as_ref().is_some_and(|o| hash_ok(&o.hash) && same_token(h, &o.hash) && moment(&o.until) > now)
    }

    fn created_at(&self) -> i64 {
        chrono::DateTime::parse_from_rfc3339(&self.created).map(|t| t.timestamp()).unwrap_or(0)
    }

    /// Its rights, or why it can't have them: a stored set of tools that no longer reads (a tool
    /// renamed in a later release) turns the token off, and never widens it to every tool.
    fn grant(&self) -> Result<Grant, String> {
        let tools = match &self.tools {
            Some(t) => Some(ToolSet::parse(t)?),
            None => None,
        };
        Ok(Grant { name: self.name.clone(), level: self.level, private: self.private, acts_as: self.acts_as.clone(), created: self.created_at(), tools, spaces: self.spaces.clone(), person: self.person.clone().map(|p| (p, self.app.clone().unwrap_or_else(|| self.name.clone()))), customer: self.customer, makes_keys: self.makes_keys, id: self.id(), production: self.production, calls: self.calls, team_tools: self.person.is_some() && self.team_tools.as_deref() == Some(TOOLS_READ) })
    }

    /// The fields a list shows: never the hash. `here`: the spaces the folder holds now, so a
    /// space of its list that is gone is marked (#78, decision 3).
    fn listed(&self, last_used: Option<&String>, here: &[String]) -> Row {
        let gone = self.spaces.iter().flatten().filter(|s| !here.contains(s)).cloned().collect();
        let kind = if self.customer {
            Some("customer")
        } else if self.makes_keys {
            Some("makes_keys")
        } else {
            None
        };
        Row { name: self.name.clone(), level: self.level, private: self.private, acts_as: self.acts_as.clone(), tools: self.tools.clone(), spaces: self.spaces.clone(), gone, person: self.person.as_ref().map(|p| p.name.clone()), app: self.app.clone(), kind, made_by: self.made_by.clone(), created: self.created.clone(), last_used: last_used.cloned(), id: self.id(), production: self.production, about: self.about.clone(), holder: self.holder.as_ref().map(|p| p.name.clone()), ends: self.ends.clone(), ended: self.ended(chrono::Utc::now().timestamp()), old_until: self.old.as_ref().filter(|o| moment(&o.until) > chrono::Utc::now().timestamp()).map(|o| o.until.clone()), calls: self.calls, team_tools: self.team_tools.clone() }
    }
}

/// One token as every list shows it, typed once (#56): the page's Settings › Connections
/// (`GET /api/tokens`), `lorefile token list` and the library's `lorefile::Tokens::list` all read
/// this. Never the token, never its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub name: String,
    /// `read`, `propose` or `direct`.
    pub level: Level,
    pub private: bool,
    pub acts_as: Option<String>,
    /// Its own set as the file keeps it (`core`, `summary,validate`), even one that no longer reads
    /// (that token is off; the page still lists it).
    pub tools: Option<String>,
    /// The spaces it reaches (#78), by id; `None`: every space.
    pub spaces: Option<Vec<String>>,
    /// Spaces of its list the folder no longer holds: it keeps the others (#78, decision 3).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
    /// The person whose AI app it is (#108), and what they call the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// `customer` for a customer key, `makes_keys` for a key-making key (Part 3); `None` for every other token.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    /// Who made a customer key: the key-making key's name, or a person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_by: Option<String>,
    /// When it was made, RFC 3339.
    pub created: String,
    /// When it was last used, RFC 3339, from `tokens-used.json`.
    pub last_used: Option<String>,
    /// What the team's other tools know it by (`key_id`); the page's list of them says it, no other.
    #[serde(skip)]
    #[cfg_attr(not(feature = "team-tools"), allow(dead_code))]
    pub id: String,
    /// An app key (team tools, Part 5): for production, or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub production: Option<bool>,
    #[serde(rename = "for", skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Who looks after it, by name; none: the owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// When it ends, RFC 3339; none: never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
    /// Until when the secret it had before still works, RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calls: Option<u32>,
    /// A person's own AI app: `read` when it may read with the team's other tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_tools: Option<String>,
}

/// Why `add` or `revoke` changed nothing: refused for what was asked (a name, the ceiling, a
/// caller), or the folder's file could not be locked, read or saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    Refused(String),
    Io(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Refused(m) | Fail::Io(m) => f.write_str(m),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    version: u32,
    tokens: Vec<Stored>,
}

/// Where the tokens are now (`signin`): `.lorefile/tokens.json`, or its successor in the git folder.
pub fn file_of(root: &Path) -> PathBuf {
    crate::signin::now(root, NAME)
}

/// Beside the tokens.
fn used_file_of(root: &Path) -> PathBuf {
    file_of(root).with_file_name(USED)
}

/// What `lorefile token` says first, until there is a file of this computer's own: why the one in
/// `.lorefile/` is not used.
#[cfg(feature = "cli")]
pub fn why_new(root: &Path) -> Option<String> {
    let at = crate::signin::place(root, NAME, false);
    Some(format!("{} Make each named token again with lorefile token add: they are kept in {}.", at.why_new()?, at.path.display()))
}

/// A stored hash this Lorefile wrote: `sha256:` and 64 lower-case hex digits. Anything else (an
/// empty one, a hand-made one) never matches a bearer.
fn hash_ok(h: &str) -> bool {
    h.strip_prefix("sha256:").is_some_and(|x| x.len() == 64 && x.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// The file's tokens: `Ok(empty)` when there is no file; `Err` with why when it can't be read,
/// isn't this version, or holds an entry with a name or hash this Lorefile wouldn't write.
fn read(root: &Path) -> Result<Vec<Stored>, String> {
    read_at(&crate::signin::place(root, NAME, false))
}

fn read_at(at: &crate::signin::Place) -> Result<Vec<Stored>, String> {
    let text = match at.read() {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut f: File = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if !(VERSION..=VERSION_APP_KEYS).contains(&f.version) {
        return Err(format!("it is version {}, and this Lorefile reads versions {} to {}", f.version, VERSION, VERSION_APP_KEYS));
    }
    if let Some(t) = f.tokens.iter().find(|t| name_ok(&t.name).is_err() || !hash_ok(&t.hash)) {
        return Err(format!("the entry `{}` has a name or a hash Lorefile doesn't write", t.name.chars().take(40).collect::<String>()));
    }
    // a person's AI app only ever reads or suggests (#108)
    if let Some(t) = f.tokens.iter().find(|t| t.person.is_some() && (t.level == Level::Direct || t.private)) {
        return Err(format!("the entry `{}` belongs to a person and may do more than suggest, which Lorefile doesn't write", t.name));
    }
    // a customer key that was left with no space reads nothing, so it is one that isn't there: 0.4.29 to 0.4.38 wrote one
    // when its space's name was taken again (`drop_space` revokes it now), and then no named token worked
    f.tokens.retain(|t| !spaceless(t));
    // a customer key's limits, and a key-making key's, are fixed (Part 3): an entry that widens one is no file of Lorefile's
    if let Some(t) = f.tokens.iter().find(|t| (t.customer || t.makes_keys) && !fixed_ok(t)) {
        return Err(format!("the entry `{}` is a customer key or a key-making key with more rights than Lorefile writes", t.name));
    }
    // an app key is nobody's own, and only ever reads or suggests; only a person's own AI app follows its person to the
    // team's other tools (team tools, Part 5)
    if let Some(t) = f.tokens.iter().find(|t| (t.app_key() && (t.person.is_some() || t.customer || t.makes_keys || t.level == Level::Direct)) || (t.team_tools.is_some() && t.person.is_none())) {
        return Err(format!("the entry `{}` is an app key with more rights than Lorefile writes", t.name));
    }
    Ok(f.tokens)
}

/// A customer key whose one space was taken off it, and nothing else about it changed.
fn spaceless(t: &Stored) -> bool {
    t.customer && t.spaces.as_ref().is_some_and(|s| s.is_empty()) && fixed_ok(&Stored { spaces: Some(vec!["one".into()]), ..t.clone() })
}

/// A customer key reads one space, never private, acts as no caller, belongs to nobody, and is offered the customer tools
/// at most; a key-making key reads nothing, so it has no tools, no private and no caller either (Part 3).
fn fixed_ok(t: &Stored) -> bool {
    let plain = t.level == Level::Read && !t.private && t.acts_as.is_none() && t.person.is_none() && t.app.is_none() && !(t.customer && t.makes_keys);
    if t.makes_keys {
        return plain && t.tools.is_none() && t.made_by.is_none();
    }
    let one = t.spaces.as_ref().is_some_and(|s| s.len() == 1);
    let tools = t.tools.as_deref().and_then(|x| ToolSet::parse(x).ok()).is_some_and(|set| matches!(&set, ToolSet::Only(n) if !n.is_empty() && n.iter().all(|n| CUSTOMER_TOOLS.contains(&n.as_str()))));
    plain && one && tools
}

fn write(root: &Path, tokens: &[Stored]) -> Result<(), String> {
    let at = crate::signin::place(root, NAME, true);
    let path = at.to_write().map_err(|e| format!("could not save {}: {}", at.path.display(), e))?;
    // version 2 once a token names its spaces (#78), 3 once one is a person's (#108), so an older
    // Lorefile turns them all off
    let version = if tokens.iter().any(Stored::is_v5) {
        VERSION_APP_KEYS
    } else if tokens.iter().any(|t| t.customer || t.makes_keys) {
        VERSION_KEYS
    } else if tokens.iter().any(|t| t.person.is_some()) {
        VERSION_PEOPLE
    } else if tokens.iter().any(|t| t.spaces.is_some()) {
        VERSION_SPACES
    } else {
        VERSION
    };
    let body = File { version, tokens: tokens.to_vec() };
    let text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())? + "\n";
    write_private(&path, &text).map_err(|e| format!("could not save {}: {}", path.display(), e))
}

/// `tokens-used.json`: each token's last use, as RFC 3339. One that doesn't parse is empty.
fn read_used(root: &Path) -> HashMap<String, String> {
    crate::spaces::read_plain(&used_file_of(root)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// A token's name: 1 to 40 of `a-z`, `0-9`, `-`, `_` and `.`, starting with a letter or a digit.
pub fn name_ok(name: &str) -> Result<(), String> {
    let ok = (1..=40).contains(&name.chars().count())
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err("a token's name is 1 to 40 of a-z, 0-9, - _ . and starts with a letter or a digit (`open-webui`)".into())
    }
}

/// The lock file around a change to `tokens.json` (`lorefile token add` and `revoke`, the page's
/// revoke): two at once would each read the file and the second write would lose the first's token.
pub(crate) const LOCK: &str = "tokens.lock";

/// The tokens' file, and each one's last use.
const NAME: &str = "tokens.json";
const USED: &str = "tokens-used.json";

/// Read `tokens.json`, change it and write it back, under `tokens.lock`.
fn change<T>(root: &Path, how: impl FnOnce(&mut Vec<Stored>) -> Result<T, Fail>) -> Result<T, Fail> {
    let _lock = crate::bucket::list_lock(root, LOCK).map_err(Fail::Io)?;
    let mut tokens = read(root).map_err(|why| Fail::Io(format!("{} could not be read ({}): fix or delete it first", file_of(root).display(), why)))?;
    let out = how(&mut tokens)?;
    write(root, &tokens).map_err(Fail::Io)?;
    Ok(out)
}

/// `add` for a token of every space: the tests' shorthand.
#[cfg(test)]
pub fn add(root: &Path, name: &str, level: Level, private: bool, acts_as: Option<&str>, tools: Option<&ToolSet>) -> Result<String, Fail> {
    add_in(root, name, level, private, acts_as, tools, &[])
}

/// The spaces of the folder `root` (a space, or a folder of spaces), by id: what a token's list
/// is checked against (#78).
fn spaces_here(root: &Path) -> Vec<String> {
    crate::spaces::Registry::discover(root, false, false).map(|r| r.user_spaces().iter().map(|s| s.id.clone()).collect()).unwrap_or_default()
}

/// The spaces a token names (#78), as the folder's registry knows them: each resolved (in any
/// capitals), once each, in the order given. One the folder doesn't hold is refused with the
/// registry's sentence: a typo never makes a token that reaches nothing. Empty: every space.
fn known_spaces(root: &Path, ids: &[String]) -> Result<Option<Vec<String>>, String> {
    if ids.is_empty() {
        return Ok(None);
    }
    let reg = crate::spaces::Registry::discover(root, false, false).map_err(|e| format!("{:#}", e))?;
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if id.trim().is_empty() {
            return Err("a space is named by its id, like acme-shop".into());
        }
        let found = reg.resolve(Some(id))?;
        if !out.contains(&found) {
            out.push(found);
        }
    }
    Ok(Some(out))
}

/// Make a token and keep its hash: the token, to be shown once. `tools` is its own set (#40);
/// `spaces` the spaces it reaches (#78), every space when empty. `lorefile token add` and the
/// library's `Tokens::add` both make one here; neither prints it here.
pub fn add_in(root: &Path, name: &str, level: Level, private: bool, acts_as: Option<&str>, tools: Option<&ToolSet>, spaces: &[String]) -> Result<String, Fail> {
    add_for(root, name, level, private, acts_as, tools, spaces, None)
}

/// `add_in`, and for an app key what it is for (team tools, Part 5).
#[allow(clippy::too_many_arguments)] // one more than `add_in`, which both the command line and the library call
pub fn add_for(root: &Path, name: &str, level: Level, private: bool, acts_as: Option<&str>, tools: Option<&ToolSet>, spaces: &[String], key: Option<&AppKey>) -> Result<String, Fail> {
    name_ok(name).map_err(Fail::Refused)?;
    if key.is_some() && level == Level::Direct {
        return Err(Fail::Refused(NEVER_DIRECT.into()));
    }
    let acts_as = match acts_as {
        Some(a) => crate::approvals::acts_as_flag(a).map_err(Fail::Refused)?,
        None => None,
    };
    let spaces = known_spaces(root, spaces).map_err(Fail::Refused)?;
    change(root, |tokens| {
        if tokens.iter().any(|t| t.name == name) {
            return Err(Fail::Refused(format!("a token named {} exists. Revoke it first: lorefile token revoke {}", name, name)));
        }
        if tokens.iter().filter(|t| !t.customer).count() >= MAX {
            return Err(Fail::Refused(format!("{} named tokens is the most. Revoke one first.", MAX)));
        }
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(|| Fail::Io("the operating system gave no random bytes for the token".into()))?);
        let mut made = Stored { private, acts_as, tools: tools.map(|t| t.flag()), spaces, ..Stored::new(name, &token, level) };
        if let Some(k) = key {
            k.put(&mut made)?;
        }
        tokens.push(made);
        Ok(token)
    })
}

/// What a key that may write straight in is told when it should become an app key.
const NEVER_DIRECT: &str = "An app key may read, or suggest: what other services say can carry hidden orders, so a person accepts what it suggests. Use --level read or --level propose";

/// What an app key is for (team tools, Part 5).
#[derive(Debug, Clone, Default)]
pub struct AppKey {
    /// "The orders app, in QA".
    pub about: Option<String>,
    pub production: bool,
    /// Who looks after it; none: the owner.
    pub holder: Option<Person>,
    /// When it ends (seconds since 1970); none: never.
    pub ends: Option<i64>,
}

impl AppKey {
    fn put(&self, t: &mut Stored) -> Result<(), Fail> {
        let about = self.about.as_deref().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|a| !a.is_empty());
        if about.as_ref().is_some_and(|a| a.chars().count() > 100 || a.chars().any(|c| c.is_control())) {
            return Err(Fail::Refused("say what the key is for in up to 100 characters, like: The orders app, in QA".into()));
        }
        if self.ends.is_some_and(|e| e <= chrono::Utc::now().timestamp()) {
            return Err(Fail::Refused("a key ends later than now".into()));
        }
        (t.production, t.about, t.holder, t.ends) = (Some(self.production), about, self.holder.clone(), self.ends.map(stamp));
        Ok(())
    }
}

/// The days of `--ends` and of the page's list: `90d`, `1y`, or `never` (None).
#[cfg(feature = "team-tools")]
pub fn ends_in(text: &str) -> Result<Option<i64>, String> {
    let t = text.trim().to_ascii_lowercase();
    if t == "never" {
        return Ok(None);
    }
    let days = match (t.strip_suffix('d'), t.strip_suffix('y')) {
        (Some(n), _) => n.parse::<i64>().ok(),
        (_, Some(n)) => n.parse::<i64>().ok().and_then(|y| y.checked_mul(365)),
        _ => None,
    };
    match days.filter(|d| (1..=3650).contains(d)) {
        Some(d) => Ok(Some(chrono::Utc::now().timestamp() + d * 86_400)),
        None => Err(format!("`{}` isn't a length of time: 90d, 1y, or never", text.trim())),
    }
}

/// Find the token `name` that can be an app key: nobody's own AI app, no customer key, no key-making key.
#[cfg(feature = "team-tools")]
fn app_key_of<'t>(tokens: &'t mut [Stored], name: &str) -> Result<&'t mut Stored, Fail> {
    let t = tokens.iter_mut().find(|t| t.name == name).ok_or_else(|| Fail::Refused(format!("no token named {}. lorefile token list shows them.", name)))?;
    let why = if t.customer {
        "is a customer key: it never reaches the team's other tools"
    } else if t.makes_keys {
        "is a key-making key: it never reaches the team's other tools"
    } else if t.person.is_some() {
        "is a person's own AI app: it may use what its person may"
    } else {
        return Ok(t);
    };
    Err(Fail::Refused(format!("{} {}", name, why)))
}

/// Say what a key made before is for, once: for production or not never changes after (Part 5). Its `key_id`.
#[cfg(feature = "team-tools")]
pub fn mark(root: &Path, name: &str, key: &AppKey) -> Result<String, Fail> {
    change(root, |tokens| {
        let t = app_key_of(tokens, name)?;
        if let Some(p) = t.production {
            return Err(Fail::Refused(format!("{} is {} for good. Make another key for the other.", name, if p { "for production" } else { "not for production" })));
        }
        if t.level == Level::Direct {
            return Err(Fail::Refused(NEVER_DIRECT.into()));
        }
        key.put(t)?;
        Ok(t.id())
    })
}

/// A new secret for the same key, to be shown once: the one it had works for seven more days, or stops `at_once`. `ends`:
/// its new end, as the key was for an end before; none keeps what it had.
#[cfg(feature = "team-tools")]
pub fn replace(root: &Path, name: &str, at_once: bool, ends: Option<Option<i64>>) -> Result<String, Fail> {
    change(root, |tokens| {
        let t = app_key_of(tokens, name)?;
        if t.production.is_none() {
            return Err(Fail::Refused(format!("say first what {} is for: for production, or not", name)));
        }
        let now = chrono::Utc::now().timestamp();
        if t.ended(now) && ends.is_none() {
            return Err(Fail::Refused(format!("{} has ended. Say when the new secret ends.", name)));
        }
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(|| Fail::Io("the operating system gave no random bytes for the token".into()))?);
        let was = std::mem::replace(&mut t.hash, hash(&token));
        // (an ended key's old secret stays stopped)
        t.old = (!at_once && !t.ended(now)).then(|| Old { hash: was.clone(), until: stamp(now + OLD_SECRET) });
        t.first.get_or_insert(was);
        if let Some(e) = ends {
            t.ends = e.map(stamp);
        }
        Ok(token)
    })
}

/// How many calls a minute the key makes to the team's other tools at most (`None`: what every key gets), and who looks
/// after it, when either is said.
#[cfg(feature = "team-tools")]
pub fn set_key(root: &Path, name: &str, calls: Option<Option<u32>>, holder: Option<Option<Person>>) -> Result<(), Fail> {
    if calls.flatten().is_some_and(|n| !(1..=6000).contains(&n)) {
        return Err(Fail::Refused("a key makes 1 to 6000 calls a minute at most".into()));
    }
    change(root, |tokens| {
        let t = app_key_of(tokens, name)?;
        if t.production.is_none() {
            return Err(Fail::Refused(format!("say first what {} is for: for production, or not", name)));
        }
        if let Some(c) = calls {
            t.calls = c;
        }
        if let Some(h) = holder {
            t.holder = h;
        }
        Ok(())
    })
}

/// Whether the AI app `name` may read with the team's other tools, as far as its person may. That person alone says yes
/// (`of`); the owner (`None`) may only switch it off.
#[cfg(feature = "team-tools")]
pub fn set_team_tools(root: &Path, name: &str, of: Option<&str>, on: bool) -> Result<(), Fail> {
    change(root, |tokens| {
        let t = tokens.iter_mut().find(|t| t.name == name && t.person.as_ref().is_some_and(|p| of.is_none_or(|of| p.id == of))).ok_or_else(|| Fail::Refused(format!("no AI app named {}", name)))?;
        if let (None, true, Some(p)) = (of, on, &t.person) {
            return Err(Fail::Refused(only_theirs(&p.name)));
        }
        t.team_tools = on.then(|| TOOLS_READ.to_string());
        Ok(())
    })
}

/// Why nobody but its person switches the team's other tools on for an AI app.
#[cfg(feature = "team-tools")]
pub fn only_theirs(name: &str) -> String {
    format!("this is {}'s AI app, and only {} says that it may use the team's other tools", name, name)
}

/// "Connect my AI" (#108): a token for one of a person's AI apps, which reads, and suggests unless
/// `level` says only read. It never writes by itself and never reads private definitions. Gives the
/// name it is listed and revoked by (`sam-claude`), and the token, to be shown once.
pub fn add_theirs(root: &Path, person: &Person, app: &str, level: Level) -> Result<(String, String), Fail> {
    let app = crate::mcp::app_name(app).ok_or_else(|| Fail::Refused("name the app, like Claude: up to 40 letters, digits, spaces and . - _ +".into()))?;
    if level == Level::Direct {
        return Err(Fail::Refused("an AI app may read, or suggest: a person accepts what it suggests".into()));
    }
    change(root, |tokens| {
        if tokens.iter().filter(|t| t.person.as_ref().is_some_and(|p| p.id == person.id)).count() >= MAX_THEIRS {
            return Err(Fail::Refused(format!("{} AI apps is the most for one person. Remove one first.", MAX_THEIRS)));
        }
        if tokens.iter().filter(|t| !t.customer).count() >= MAX {
            return Err(Fail::Refused(format!("{} named tokens is the most. Revoke one first.", MAX)));
        }
        let base: String = format!("{}-{}", crate::branch::draft_id(&person.name), crate::spaces::slug(&app)).chars().take(34).collect();
        let base = base.trim_end_matches('-');
        let name = std::iter::once(base.to_string()).chain((2..).map(|n| format!("{}-{}", base, n))).find(|n| !tokens.iter().any(|t| &t.name == n)).unwrap_or_default();
        name_ok(&name).map_err(Fail::Refused)?;
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(|| Fail::Io("the operating system gave no random bytes for the token".into()))?);
        tokens.push(Stored { person: Some(person.clone()), app: Some(app), ..Stored::new(&name, &token, level) });
        Ok((name, token))
    })
}

/// The tools a customer key is offered: `tools` narrowed to the customer tools (Part 3.1), in their order; every one of
/// them when `tools` names none. A tool outside them is refused, never dropped: a key never gets less than was asked
/// for without saying so.
pub fn customer_tools(tools: &[String]) -> Result<ToolSet, String> {
    let asked: Vec<String> = tools.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    if let Some(no) = asked.iter().find(|t| !CUSTOMER_TOOLS.contains(&t.as_str())) {
        return Err(format!("a customer key may be offered {} only, not `{}`: it reads definitions, and never rows, a to-do list or a save", CUSTOMER_TOOLS.join(", "), no));
    }
    let names: Vec<String> = CUSTOMER_TOOLS.iter().filter(|t| asked.is_empty() || asked.iter().any(|a| a == *t)).map(|t| t.to_string()).collect();
    Ok(ToolSet::Only(names))
}

/// Make a customer key (Part 3.1) for the one space `space`, offered `tools` (the customer tools, or fewer), made by
/// `made_by` (a key-making key's name, or a person): the token, to be shown once. A space marked internal, or one that
/// builds on one, is refused with the sentence `/api/keys` says (Part 4.1); so is a space the folder doesn't hold.
pub fn add_customer(root: &Path, name: &str, space: &str, tools: &[String], made_by: Option<&str>) -> Result<String, Fail> {
    name_ok(name).map_err(Fail::Refused)?;
    let set = customer_tools(tools).map_err(Fail::Refused)?;
    let spaces = known_spaces(root, &[space.to_string()]).map_err(Fail::Refused)?.unwrap_or_default();
    let Some(id) = spaces.first().cloned() else { return Err(Fail::Refused("a customer key reads one space: name it, like customer-globex".into())) };
    if let Some(why) = crate::keys::refusal(root, &id, crate::keys::Asker::Owner) {
        return Err(Fail::Refused(why));
    }
    let made_by = made_by.map(|m| m.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect::<String>()).filter(|m| !m.is_empty());
    change(root, |tokens| {
        if tokens.iter().any(|t| t.name == name) {
            return Err(Fail::Refused(format!("a key named {} exists", name)));
        }
        if tokens.iter().filter(|t| t.customer).count() >= MAX_CUSTOMER {
            return Err(Fail::Refused(format!("{} customer keys is the most. Revoke one first.", MAX_CUSTOMER)));
        }
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(|| Fail::Io("the operating system gave no random bytes for the token".into()))?);
        tokens.push(Stored { tools: Some(set.flag()), spaces: Some(vec![id.clone()]), customer: true, made_by, ..Stored::new(name, &token, Level::Read) });
        Ok(token)
    })
}

/// Make a key-making key (Part 3.2): it makes, lists, shows and revokes customer keys, for `spaces` only when it names
/// some, else for every space that isn't internal. It reads no space. The token, to be shown once.
pub fn add_key_maker(root: &Path, name: &str, spaces: &[String]) -> Result<String, Fail> {
    name_ok(name).map_err(Fail::Refused)?;
    let spaces = known_spaces(root, spaces).map_err(Fail::Refused)?;
    // a space no customer key may read is no space for a key-making key either: it could make no key there (the 0.4.30
    // reviews). Every customer key it makes is checked again when it is made
    for id in spaces.iter().flatten() {
        if let Some(why) = crate::keys::refusal(root, id, crate::keys::Asker::Owner) {
            return Err(Fail::Refused(format!("a key-making key for {} could make no customer key there: {}", id, why)));
        }
    }
    change(root, |tokens| {
        if tokens.iter().any(|t| t.name == name) {
            return Err(Fail::Refused(format!("a token named {} exists. Revoke it first: lorefile token revoke {}", name, name)));
        }
        if tokens.iter().filter(|t| !t.customer).count() >= MAX {
            return Err(Fail::Refused(format!("{} named tokens is the most. Revoke one first.", MAX)));
        }
        let token = format!("{}{}", PREFIX, random(32).ok_or_else(|| Fail::Io("the operating system gave no random bytes for the token".into()))?);
        tokens.push(Stored { spaces, makes_keys: true, ..Stored::new(name, &token, Level::Read) });
        Ok(token)
    })
}

/// Revoke the customer key `name` (Part 3.2): any other token is one that isn't there, to `/api/keys`. Its space, for
/// the log line and the event.
pub fn revoke_customer(root: &Path, name: &str) -> Result<String, Fail> {
    change(root, |tokens| {
        let Some(at) = tokens.iter().position(|t| t.name == name && t.customer) else {
            return Err(Fail::Refused(format!("no customer key named {}", name)));
        };
        let gone = tokens.remove(at);
        Ok(gone.spaces.and_then(|s| s.into_iter().next()).unwrap_or_default())
    })
}

/// The customer keys whose space is `id`, by name (Part 4.1: a change that would pause them says so first).
pub fn customer_keys_of(root: &Path, id: &str) -> Vec<String> {
    read(root).map(|t| t.iter().filter(|t| t.customer && t.spaces.as_ref().is_some_and(|l| l.iter().any(|s| s == id))).map(|t| t.name.clone()).collect()).unwrap_or_default()
}

/// How many customer keys read each space, by its id, from one read of the file (Settings › Workspace › Spaces).
pub fn customer_key_counts(root: &Path) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    for t in read(root).unwrap_or_default().iter().filter(|t| t.customer) {
        if let Some(s) = t.spaces.as_ref().and_then(|l| l.first()) {
            *out.entry(s.clone()).or_default() += 1;
        }
    }
    out
}

/// The named tokens whose own list names the space `id`, by name (access per space, Part 10: a new space that
/// takes an id still on somebody's list asks first).
pub fn listing(root: &Path, id: &str) -> Result<Vec<String>, String> {
    let all = read(root).map_err(|why| format!("{} can't be read ({})", NAME, why))?;
    Ok(all.iter().filter(|t| t.spaces.as_ref().is_some_and(|l| l.iter().any(|s| s == id))).map(|t| t.name.clone()).collect())
}

/// What `drop_space` did: how many lists the space was in, and the customer keys it revoked, by name, for the line in
/// the team's log and the event (`keys::told_gone`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    pub lists: usize,
    pub revoked: Vec<(String, Gone)>,
}

/// Take the space `id` out of every token's own list: a token whose list named it alone then reaches no space
/// ("no space (connect it again)"), never every space. A customer key reads exactly one space, so one that read this is
/// revoked: with no space it would be a key Lorefile doesn't write, and the whole file would count as damaged.
pub fn drop_space(root: &Path, id: &str) -> Result<Dropped, Fail> {
    if listing(root, id).map_err(Fail::Io)?.is_empty() {
        return Ok(Dropped::default());
    }
    change(root, |tokens| {
        let of_it = |t: &Stored| t.customer && t.spaces.as_ref().is_some_and(|l| l.iter().any(|s| s == id));
        let revoked: Vec<(String, Gone)> = tokens.iter().filter(|t| of_it(t)).map(|t| (t.name.clone(), Gone::of(t.clone()))).collect();
        tokens.retain(|t| !of_it(t));
        let mut n = revoked.len();
        for t in tokens.iter_mut() {
            if let Some(l) = t.spaces.as_mut() {
                let before = l.len();
                l.retain(|s| s != id);
                if l.len() != before {
                    n += 1;
                }
            }
        }
        Ok(Dropped { lists: n, revoked })
    })
}

/// Take out every token of the person `id`.
pub fn revoke_theirs(root: &Path, id: &str) -> Result<(), Fail> {
    if !list_of(root, id) {
        return Ok(());
    }
    change(root, |tokens| {
        tokens.retain(|t| t.person.as_ref().is_none_or(|p| p.id != id));
        Ok(())
    })
}

/// Whether the person `id` has a token: asked first, so removing somebody without one makes no file.
fn list_of(root: &Path, id: &str) -> bool {
    read(root).is_ok_and(|t| t.iter().any(|t| t.person.as_ref().is_some_and(|p| p.id == id)))
}

/// Every token, as a list shows it (`GET /api/tokens`, `lorefile token list`, `Tokens::list`):
/// never a hash. Reads only: makes no folder.
pub fn list(root: &Path) -> Result<Vec<Row>, String> {
    let tokens = read(root).map_err(|why| format!("{} could not be read ({})", file_of(root).display(), why))?;
    let used = read_used(root);
    let here = if tokens.iter().any(|t| t.spaces.is_some()) { spaces_here(root) } else { Vec::new() };
    Ok(tokens.iter().map(|t| t.listed(used.get(&t.name), &here)).collect())
}

/// Take a token out of the file: the server refuses it from its next request.
#[cfg(test)]
pub fn revoke(root: &Path, name: &str) -> Result<(), Fail> {
    revoke_said(root, name).map(|_| ())
}

/// What a revoke took out, for whoever writes the line in the team's log and the event (`keys::told_gone`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gone {
    /// Any other token: no line, no event.
    Token,
    /// A customer key, and the one space it read.
    Customer(String),
    /// A key-making key, and its own list of spaces (`None`: every space that isn't internal).
    Maker(Option<Vec<String>>),
}

impl Gone {
    fn of(t: Stored) -> Gone {
        if t.customer {
            Gone::Customer(t.spaces.and_then(|s| s.into_iter().next()).unwrap_or_default())
        } else if t.makes_keys {
            Gone::Maker(t.spaces)
        } else {
            Gone::Token
        }
    }
}

/// `revoke`, and what was taken out: whoever revoked it writes the line in the team's log and the event for a customer
/// key or a key-making key (`keys::told_gone`), as a revoke through `/api/keys` does.
pub fn revoke_said(root: &Path, name: &str) -> Result<Gone, Fail> {
    change(root, |tokens| {
        let Some(at) = tokens.iter().position(|t| t.name == name) else {
            return Err(Fail::Refused(format!("no token named {}. lorefile token list shows them.", name)));
        };
        Ok(Gone::of(tokens.remove(at)))
    })
}

/// Revoke the key-making key `name` (`/api/keys/makers/<name>/revoke`): any other token is one that isn't there, so a
/// name that is a customer key's or an AI app's is never taken out by it. Its own list of spaces, for the log line and the
/// event.
pub fn revoke_maker(root: &Path, name: &str) -> Result<Option<Vec<String>>, Fail> {
    change(root, |tokens| {
        let Some(at) = tokens.iter().position(|t| t.name == name && t.makes_keys) else {
            return Err(Fail::Refused(format!("no key-making key named {}", name)));
        };
        Ok(tokens.remove(at).spaces)
    })
}

/// What the server knows of the file.
#[derive(Default)]
struct State {
    /// The file's size and time when last read; `None` when there was no file.
    seen: Option<(u64, Option<SystemTime>)>,
    tokens: Vec<Stored>,
    /// Why the file couldn't be read: no named token works until it is fixed or deleted.
    broken: Option<String>,
    /// Each token's last use, in memory.
    used: HashMap<String, i64>,
    /// When each token's last use was last saved.
    saved: HashMap<String, i64>,
    /// The server has started: what it knows stands while git gives no answer.
    read: bool,
    /// What the start says of the file (`signin`).
    told: Option<crate::signin::Told>,
    /// The tokens already said on stderr to be off for a set of tools that no longer reads.
    warned: std::collections::HashSet<String>,
}

/// The server's view of `tokens.json` (the library's `lorefile::Tokens` makes and lists tokens
/// through `add`, `list` and `revoke` below, with the same lock).
pub struct Live {
    root: PathBuf,
    /// Whose AI apps the tokens are: one whose person was removed is refused (#108).
    team: Arc<crate::team::Live>,
    state: Mutex<State>,
}

impl Live {
    /// Read the file on the folder the server runs on.
    pub fn open(root: &Path, team: Arc<crate::team::Live>) -> Live {
        let t = Live { root: root.to_path_buf(), team, state: Mutex::new(State::default()) };
        {
            let mut st = t.lock();
            t.reload(&mut st);
            st.read = true;
        }
        t
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Read the file again when its size or time changed. A file that can't be read turns every
    /// named token off, and says so once on stderr.
    fn reload(&self, st: &mut State) {
        let now = std::fs::metadata(file_of(&self.root)).ok().map(|m| (m.len(), m.modified().ok()));
        if now.is_some() && now == st.seen {
            return;
        }
        if now.is_none() && st.seen.is_none() && st.broken.is_none() && st.tokens.is_empty() {
            return;
        }
        // at the start a slow git is waited for; later, what this server knows stands until git answers
        let at = if st.read { crate::signin::place_while_running(&self.root, NAME) } else { crate::signin::place(&self.root, NAME, false) };
        if st.read && at.told.as_ref().is_some_and(|t| t.unchecked()) {
            return;
        }
        st.seen = now;
        st.told = at.told.clone();
        match read_at(&at) {
            Ok(tokens) => {
                st.tokens = tokens;
                st.broken = None;
            }
            Err(why) => {
                crate::notice(&format!("Tokens  {} could not be read ({}): no named token works until it is fixed or deleted", file_of(&self.root).display(), why));
                st.tokens.clear();
                st.broken = Some(why);
            }
        }
    }

    /// What the server's first lines say of the file.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))] // the program's lines
    pub fn told(&self) -> Option<crate::signin::Told> {
        self.lock().told.clone()
    }

    /// How many named tokens the file holds.
    pub fn count(&self) -> usize {
        let mut st = self.lock();
        self.reload(&mut st);
        st.tokens.len()
    }

    /// The grant behind a bearer, if it is a whole named token of ours.
    pub fn check(&self, bearer: &str) -> Option<Grant> {
        if !bearer.starts_with(PREFIX) {
            return None;
        }
        let mut st = self.lock();
        self.reload(&mut st);
        if st.broken.is_some() {
            return None;
        }
        let h = hash(bearer);
        let now = chrono::Utc::now().timestamp();
        let found = st.tokens.iter().find(|t| t.takes(&h, now) && !t.ended(now) && self.held(t))?.clone();
        let grant = match found.grant() {
            Ok(g) => g,
            Err(why) => {
                if st.warned.insert(found.name.clone()) {
                    crate::notice(&format!("Tokens  the token {} is off: its tools ({}) no longer read ({}). Revoke it and make it again.", found.name, found.tools.as_deref().unwrap_or(""), why));
                }
                return None;
            }
        };
        st.used.insert(found.name.clone(), now);
        if st.saved.get(&found.name).is_none_or(|at| now - at >= USE_SAVE_EVERY) {
            st.saved.insert(found.name.clone(), now);
            self.save_used(&st);
        }
        Some(grant)
    }

    /// Whoever it belongs to is still on the team; the owner's always is.
    fn held(&self, t: &Stored) -> bool {
        t.person.as_ref().is_none_or(|p| self.team.has(&p.id))
    }

    /// Write `tokens-used.json`: what it held, with this server's uses on top, for the tokens there are.
    fn save_used(&self, st: &State) {
        let mut used = read_used(&self.root);
        for (name, at) in &st.used {
            used.insert(name.clone(), stamp(*at));
        }
        used.retain(|name, _| st.tokens.iter().any(|t| &t.name == name));
        if let Ok(text) = serde_json::to_string_pretty(&used) {
            let _ = write_private(&used_file_of(&self.root), &(text + "\n"));
        }
    }

    /// The list Settings › Connections shows: `{"tokens": [...]}`, never a hash. `of`: one person's own.
    pub fn json(&self, of: Option<&str>) -> Json {
        let mut st = self.lock();
        self.reload(&mut st);
        let mut used = read_used(&self.root);
        for (name, at) in &st.used {
            used.insert(name.clone(), stamp(*at));
        }
        let here = if st.tokens.iter().any(|t| t.spaces.is_some()) { spaces_here(&self.root) } else { Vec::new() };
        let list: Vec<Row> = st.tokens.iter().filter(|t| self.held(t) && of.is_none_or(|id| t.person.as_ref().is_some_and(|p| p.id == id))).map(|t| t.listed(used.get(&t.name), &here)).collect();
        let mut j = json!({ "tokens": list });
        if let Some(why) = &st.broken {
            j["error"] = json!(format!("{} could not be read ({}): no named token works until it is fixed or deleted", file_of(&self.root).display(), why));
        }
        j
    }

    /// Whether the token named `name` and made at `created` (`Grant::created`) is still in the file,
    /// read again when it changed: an MCP session opened with it ends once it is revoked, also by
    /// `lorefile token revoke` from another process (#61). A token revoked and made again under
    /// the same name is another token.
    pub fn has(&self, name: &str, created: i64) -> bool {
        let mut st = self.lock();
        self.reload(&mut st);
        let now = chrono::Utc::now().timestamp();
        st.broken.is_none() && st.tokens.iter().any(|t| t.name == name && t.created_at() == created && !t.ended(now) && self.held(t))
    }

    /// The page's Revoke: the file read fresh, the name taken out, written. `of`: a person takes out
    /// only their own, and another's is one that isn't there. What was taken out, for the team's log.
    pub fn revoke(&self, name: &str, of: Option<&str>) -> Result<Gone, String> {
        let mut st = self.lock();
        self.reload(&mut st);
        if of.is_some_and(|id| !st.tokens.iter().any(|t| t.name == name && t.person.as_ref().is_some_and(|p| p.id == id))) {
            return Err(format!("you have no AI app named {}", name));
        }
        let gone = revoke_said(&self.root, name).map_err(|f| f.to_string())?;
        self.reload(&mut st);
        Ok(gone)
    }
}

/// Tests only: a change to the list, with a moment between reading the file and writing it.
#[cfg(all(test, feature = "bucket"))]
pub(crate) fn slowly(root: &Path, moment: impl FnOnce()) {
    change(root, |tokens| {
        moment();
        tokens.iter_mut().for_each(|t| t.acts_as = Some("somebody".into()));
        Ok(())
    })
    .map_err(|e| e.to_string())
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn folder(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-tokens-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn live(d: &Path) -> Live {
        Live::open(d, Arc::new(crate::team::Live::open(d)))
    }

    /// Team tools, Part 5: what a key is for makes the file version 5, which an older Lorefile refuses whole.
    #[cfg(feature = "team-tools")]
    #[test]
    fn an_app_key_says_what_it_is_for_once_and_ends() {
        let d = folder("app-key");
        let (priya, _) = crate::team::add(&d, "Priya").unwrap();
        let version = || serde_json::from_str::<Json>(&std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap()).unwrap()["version"].clone();
        let before = add(&d, "nightly", Level::Read, false, None, None).unwrap();
        add(&d, "writes", Level::Direct, false, None, None).unwrap();
        let (own, own_token) = add_theirs(&d, &priya, "Claude", Level::Propose).unwrap();
        assert_eq!(version(), 3);
        let now = chrono::Utc::now().timestamp();
        let key = |production| AppKey { about: Some(" The orders app,  in QA ".into()), production, holder: Some(priya.clone()), ends: Some(now + 90 * 86_400) };
        let token = add_for(&d, "orders-app-qa", Level::Read, false, None, None, &[], Some(&key(false))).unwrap();
        assert_eq!(version(), 5);
        let t = live(&d);
        let (was, qa) = (t.check(&before).unwrap(), t.check(&token).unwrap());
        assert_eq!((was.production, qa.production, qa.calls, qa.team_tools), (None, Some(false), None, false));
        assert!(was.id.len() == 16 && was.id != qa.id);
        let row = |name: &str| list(&d).unwrap().into_iter().find(|r| r.name == name).unwrap();
        let r = row("orders-app-qa");
        assert_eq!((r.about.as_deref(), r.holder.as_deref(), r.ended, r.id == qa.id), (Some("The orders app, in QA"), Some("Priya"), false, true));
        // a key from before says it once; for production or not is for good
        assert_eq!(mark(&d, "nightly", &key(true)).unwrap(), was.id);
        for (name, says) in [("nightly", "for production for good"), ("orders-app-qa", "not for production for good"), ("writes", "may read, or suggest"), (own.as_str(), "a person's own AI app"), ("nobody", "no token named nobody")] {
            let e = mark(&d, name, &key(false)).unwrap_err().to_string();
            assert!(e.contains(says), "{}: {}", name, e);
        }
        assert!(add_for(&d, "x", Level::Direct, false, None, None, &[], Some(&key(false))).unwrap_err().to_string().contains("may read, or suggest"));
        // its end is checked on every request, and it can't be one that is over
        assert!(add_for(&d, "x", Level::Read, false, None, None, &[], Some(&AppKey { ends: Some(now - 1), ..key(false) })).is_err());
        let text = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        std::fs::write(d.join(".lorefile/tokens.json"), text.replace(&stamp(now + 90 * 86_400), &stamp(now - 1))).unwrap();
        assert!(t.check(&token).is_none() && !t.has("orders-app-qa", qa.created) && row("orders-app-qa").ended);
        assert!(t.check(&own_token).is_some());
        // more than Lorefile writes turns every one off
        let odd = |from: &str, to: &str| {
            std::fs::write(d.join(".lorefile/tokens.json"), text.replacen(from, to, 1)).unwrap();
            let off = t.check(&own_token).is_none();
            std::fs::write(d.join(".lorefile/tokens.json"), format!("{} ", text)).unwrap();
            assert!(t.check(&own_token).is_some());
            off
        };
        assert!(odd("\"level\": \"direct\"", "\"level\": \"direct\", \"production\": true") && odd("\"app\": \"Claude\"", "\"app\": \"Claude\", \"production\": true") && odd("\"level\": \"direct\"", "\"level\": \"direct\", \"team_tools\": \"read\""));
        for (text, fine) in [("90d", true), ("1y", true), (" Never ", true), ("0d", false), ("90", false), ("4000d", false), ("-3d", false), ("", false)] {
            assert_eq!(ends_in(text).is_ok(), fine, "{}", text);
        }
        assert!(ends_in("never").unwrap().is_none() && (ends_in("90d").unwrap().unwrap() - now - 90 * 86_400).abs() < 5);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(feature = "team-tools")]
    #[test]
    fn a_replaced_secret_stops_after_seven_days_or_at_once() {
        let d = folder("replace");
        let first = add_for(&d, "orders-app", Level::Read, false, None, None, &[], Some(&AppKey { production: true, ..Default::default() })).unwrap();
        let t = live(&d);
        let id = t.check(&first).unwrap().id;
        let second = replace(&d, "orders-app", false, None).unwrap();
        assert!(t.check(&first).is_some_and(|g| g.id == id) && t.check(&second).is_some_and(|g| g.id == id), "the same key");
        let file = d.join(".lorefile/tokens.json");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(&first) && !text.contains(&second));
        let until = list(&d).unwrap()[0].old_until.clone().unwrap();
        assert!((moment(&until) - chrono::Utc::now().timestamp() - 7 * 86_400).abs() < 5, "{}", until);
        // seven days later
        std::fs::write(&file, text.replace(&until, "2026-12-01T09:00:00Z")).unwrap();
        assert!(t.check(&first).is_none() && t.check(&second).is_some() && list(&d).unwrap()[0].old_until.is_none());
        // it leaked: the one it had stops now, and so does the one before
        let third = replace(&d, "orders-app", true, None).unwrap();
        assert!(t.check(&first).is_none() && t.check(&second).is_none() && t.check(&third).is_some_and(|g| g.id == id));
        let fourth = replace(&d, "orders-app", false, None).unwrap();
        let fifth = replace(&d, "orders-app", false, Some(None)).unwrap();
        assert!(t.check(&third).is_none() && t.check(&fourth).is_some() && t.check(&fifth).is_some(), "two at most");
        // a new key with the old one's name is another key
        revoke(&d, "orders-app").unwrap();
        let other = add_for(&d, "orders-app", Level::Read, false, None, None, &[], Some(&AppKey { production: true, ..Default::default() })).unwrap();
        assert!(t.check(&fifth).is_none() && t.check(&other).is_some_and(|g| g.id != id));
        add(&d, "nightly", Level::Read, false, None, None).unwrap();
        assert!(replace(&d, "nightly", false, None).unwrap_err().to_string().contains("say first what nightly is for"));
        set_key(&d, "orders-app", Some(Some(5)), None).unwrap();
        assert_eq!(t.check(&other).unwrap().calls, Some(5));
        assert!(set_key(&d, "orders-app", Some(Some(0)), None).is_err() && set_key(&d, "nightly", Some(Some(5)), None).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(feature = "team-tools")]
    #[test]
    fn a_persons_ai_app_uses_the_teams_tools_when_they_say_so() {
        let d = folder("own-tools");
        let ((sam, _), (priya, _)) = (crate::team::add(&d, "Sam").unwrap(), crate::team::add(&d, "Priya").unwrap());
        let (name, token) = add_theirs(&d, &sam, "Claude", Level::Propose).unwrap();
        add(&d, "nightly", Level::Read, false, None, None).unwrap();
        let t = live(&d);
        assert!(!t.check(&token).unwrap().team_tools, "it starts off");
        assert!(set_team_tools(&d, &name, Some(&priya.id), true).is_err() && set_team_tools(&d, "nightly", None, true).is_err());
        assert!(set_team_tools(&d, &name, None, true).unwrap_err().to_string().contains("only Sam says"), "the owner can't");
        set_team_tools(&d, &name, Some(&sam.id), true).unwrap();
        assert!(t.check(&token).unwrap().team_tools);
        set_team_tools(&d, &name, None, false).unwrap();
        assert!(!t.check(&token).unwrap().team_tools);
        assert!(std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap().contains("\"version\": 3"), "nothing of version 5 is left");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// #108: a person's AI app says whose it is, makes the file version 3, and ends with the person.
    #[test]
    fn a_persons_token_is_theirs_and_goes_with_them() {
        let d = folder("theirs");
        let ((sam, _), (priya, _)) = (crate::team::add(&d, "Sam").unwrap(), crate::team::add(&d, "Priya").unwrap());
        let nightly = add(&d, "nightly", Level::Read, false, None, None).unwrap();
        let version = || serde_json::from_str::<Json>(&std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap()).unwrap()["version"].clone();
        assert_eq!(version(), 1);
        let (name, token) = add_theirs(&d, &sam, "Claude", Level::Propose).unwrap();
        let (second, _) = add_theirs(&d, &sam, "Claude", Level::Read).unwrap();
        let (hers, hers_token) = add_theirs(&d, &priya, "Claude", Level::Read).unwrap();
        assert_eq!((name.as_str(), second.as_str(), hers.as_str(), version()), ("sam-claude", "sam-claude-2", "priya-claude", json!(3)));
        for (app, level) in [("", Level::Read), ("a\"b", Level::Read), ("x, for Priya)", Level::Read), ("Claude", Level::Direct)] {
            assert!(matches!(add_theirs(&d, &sam, app, level), Err(Fail::Refused(_))), "{} {:?}", app, level);
        }
        let tokens = live(&d);
        let g = tokens.check(&token).unwrap();
        assert!(!g.private && g.level == Level::Propose && g.label().starts_with("agent via MCP (token \"Claude\", made ") && g.label().ends_with(", for Sam)"), "{}", g.label());
        assert_eq!(crate::review::agent_label(&g.label()), "Claude, for Sam");
        // each sees and revokes their own
        let names = |of: Option<&str>| tokens.json(of)["tokens"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!((names(Some(&sam.id)), names(None).len()), (vec!["sam-claude".to_string(), "sam-claude-2".to_string()], 4));
        assert!(tokens.revoke("priya-claude", Some(&sam.id)).is_err() && tokens.revoke("nightly", Some(&sam.id)).is_err());
        tokens.revoke("sam-claude-2", Some(&sam.id)).unwrap();
        // Sam is removed, even where tokens.json could not be tidied: refused at once
        let kept = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        crate::team::remove(&d, "Sam").unwrap();
        assert!(!std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap().contains("sam-claude"));
        std::fs::write(d.join(".lorefile/tokens.json"), &kept).unwrap();
        assert!(tokens.check(&token).is_none() && !tokens.has(&name, g.created) && names(None) == ["nightly", "priya-claude"]);
        assert!(tokens.check(&hers_token).is_some() && tokens.check(&nightly).is_some());
        // a file that says a person's app may write is nobody's
        std::fs::write(d.join(".lorefile/tokens.json"), kept.replace("\"propose\"", "\"direct\"")).unwrap();
        assert!(tokens.check(&hers_token).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_file_keeps_hashes_only_is_0600_and_is_written_through_a_rename() {
        let d = folder("file");
        let token = add(&d, "nightly", Level::Propose, false, Some("words-bot"), None).unwrap();
        let text = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        assert!(!text.contains(PREFIX) && !text.contains(&token[PREFIX.len()..]), "{}", text);
        assert!(text.contains(&hash(&token)) && text.contains("\"acts_as\": \"words-bot\"") && !text.contains("\"private\""), "{}", text);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join(".lorefile/tokens.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!d.join(".lorefile/tokens.tmp").exists(), "the temporary file was renamed into place");
        assert_eq!(std::fs::read_to_string(d.join(".lorefile/.gitignore")).unwrap(), "*\n", "never committed");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_token_is_lft_and_43_characters_of_base64url_47_in_all_and_two_never_match() {
        let d = folder("shape");
        let a = add(&d, "a", Level::Read, false, None, None).unwrap();
        let b = add(&d, "b", Level::Read, false, None, None).unwrap();
        for t in [&a, &b] {
            assert_eq!(t.len(), 47);
            assert!(t.starts_with(PREFIX) && t[4..].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'), "{}", t);
        }
        assert_ne!(a, b);
        let tokens = live(&d);
        assert_eq!((tokens.check(&a).unwrap().name, tokens.check(&b).unwrap().name), ("a".to_string(), "b".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn names_follow_the_rule() {
        for good in ["open-webui", "n8n.prod", "a", "0day", "x_y"] {
            assert!(name_ok(good).is_ok(), "{}", good);
        }
        let long = "a".repeat(41);
        for bad in ["", "Open", "-x", ".x", "_x", long.as_str(), "open webui", "it\"s", "née"] {
            assert_eq!(name_ok(bad), Err("a token's name is 1 to 40 of a-z, 0-9, - _ . and starts with a letter or a digit (`open-webui`)".to_string()), "{:?}", bad);
        }
        assert!(name_ok(&"a".repeat(40)).is_ok());
    }

    #[test]
    fn a_second_token_of_one_name_and_a_101st_are_refused() {
        let d = folder("max");
        add(&d, "nightly", Level::Read, false, None, None).unwrap();
        assert_eq!(add(&d, "nightly", Level::Direct, false, None, None), Err(Fail::Refused("a token named nightly exists. Revoke it first: lorefile token revoke nightly".to_string())));
        for i in 1..MAX {
            add(&d, &format!("t{}", i), Level::Read, false, None, None).unwrap();
        }
        assert_eq!(add(&d, "one-more", Level::Read, false, None, None), Err(Fail::Refused("100 named tokens is the most. Revoke one first.".to_string())));
        assert!(add(&d, "Bad", Level::Read, false, None, None).is_err() && add(&d, "x", Level::Read, false, Some("nobody"), None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn check_takes_only_a_whole_token_of_ours() {
        let d = folder("check");
        let t = add(&d, "open-webui", Level::Read, false, None, None).unwrap();
        let tokens = live(&d);
        let g = tokens.check(&t).unwrap();
        assert_eq!((g.name.as_str(), g.level, g.private, g.acts_as), ("open-webui", Level::Read, false, None));
        let mut wrong = t.clone();
        wrong.replace_range(10..11, if &t[10..11] == "A" { "B" } else { "A" });
        let stored = hash(&t);
        for bad in [wrong.as_str(), stored.as_str(), &t[..t.len() - 1], &t[PREFIX.len()..], "", "lft_", &format!("{}x", t)] {
            assert!(tokens.check(bad).is_none(), "{:?}", bad);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_does_not_parse_turns_every_named_token_off() {
        let d = folder("broken");
        let t = add(&d, "nightly", Level::Propose, false, None, None).unwrap();
        let good = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        let tokens = live(&d);
        assert!(tokens.check(&t).is_some());
        let no_hash = good.replace(&format!("\"hash\": \"{}\",", hash(&t)), "");
        let empty_hash = good.replace(&hash(&t), "");
        for broken in ["", "{", "not json", "{\"version\": 1}", "{\"version\": 6, \"tokens\": []}", no_hash.as_str(), empty_hash.as_str(), &good[..good.len() / 2]] {
            // a different size each time, so the server sees the change
            std::fs::write(d.join(".lorefile/tokens.json"), broken).unwrap();
            assert!(tokens.check(&t).is_none(), "{:?}", broken);
            assert_eq!(tokens.count(), 0);
            assert!(tokens.json(None)["error"].is_string());
            assert!(list(&d).is_err() && matches!(add(&d, "other", Level::Read, false, None, None), Err(Fail::Io(_))), "nothing writes over a broken file");
        }
        assert!(tokens.check("lft_").is_none() && tokens.check("").is_none(), "an empty hash never matches");
        std::fs::write(d.join(".lorefile/tokens.json"), &good).unwrap();
        assert!(tokens.check(&t).is_some(), "fixed: it works again");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 0.4.8: whether git holds the file is asked again when it changes. A running server keeps the tokens it
    /// knows while git gives no answer, and takes the change up when it does.
    #[test]
    fn a_running_server_keeps_its_tokens_while_git_gives_no_answer() {
        use crate::history::{shell, use_for_tests, Backend};
        use_for_tests(Backend::Shell);
        if crate::history::available() != Some(true) {
            return;
        }
        let d = std::env::temp_dir().join(format!("lorefile-tokens-unasked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        std::fs::write(d.join("ontology.yaml"), "name: acme\n").unwrap();
        crate::history::current().init(&d, &crate::history::Ident::new("Sam", "sam@example.invalid"), "Start").unwrap();
        let old = add(&d, "old", Level::Read, false, None, None).unwrap();
        let live = live(&d);
        assert!(live.check(&old).is_some() && live.told().is_none());
        // the file changes, and git is silent when the server looks again
        let text = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        std::fs::write(d.join(".lorefile/tokens.json"), text.replace("\"old\"", "\"renamed\"")).unwrap();
        shell::mark_silent(&d);
        assert!(live.check(&old).is_some_and(|g| g.name == "old") && live.told().is_none(), "what it knew stands");
        assert!(!d.join(".git/lorefile").exists());
        shell::forget_silence(&d);
        assert!(live.check(&old).is_some_and(|g| g.name == "renamed"), "and the change is taken up when git answers");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_revoke_from_another_process_is_seen_at_the_next_check() {
        let d = folder("revoke");
        let a = add(&d, "a", Level::Read, false, None, None).unwrap();
        let b = add(&d, "b", Level::Read, false, None, None).unwrap();
        let tokens = live(&d);
        assert!(tokens.check(&a).is_some());
        revoke(&d, "a").unwrap();
        assert!(tokens.check(&a).is_none());
        assert!(tokens.check(&b).is_some(), "the other one still works");
        assert_eq!(revoke(&d, "a"), Err(Fail::Refused("no token named a. lorefile token list shows them.".to_string())));
        // and one made since the server opened the file works at once
        let c = add(&d, "c", Level::Read, false, None, None).unwrap();
        assert!(tokens.check(&c).is_some());
        tokens.revoke("c", None).unwrap();
        assert!(tokens.check(&c).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn use_writes_only_the_used_file() {
        let d = folder("used");
        let t = add(&d, "open-webui", Level::Read, false, None, None).unwrap();
        let before = std::fs::read(d.join(".lorefile/tokens.json")).unwrap();
        let tokens = live(&d);
        for _ in 0..20 {
            assert!(tokens.check(&t).is_some());
        }
        assert_eq!(std::fs::read(d.join(".lorefile/tokens.json")).unwrap(), before, "tokens.json is never written by a use");
        let used: HashMap<String, String> = serde_json::from_str(&std::fs::read_to_string(d.join(".lorefile/tokens-used.json")).unwrap()).unwrap();
        assert!(used.contains_key("open-webui"), "{:?}", used);
        assert!(list(&d).unwrap()[0].last_used.is_some());
        let listed = serde_json::to_string(&tokens.json(None)).unwrap();
        assert!(!listed.contains("sha256") && !listed.contains(PREFIX), "{}", listed);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tokens_own_set_is_kept_as_its_flag_and_one_that_no_longer_reads_turns_it_off() {
        let d = folder("tools");
        let small = add(&d, "small", Level::Read, false, None, Some(&ToolSet::Core)).unwrap();
        let picked = add(&d, "picked", Level::Read, false, None, Some(&ToolSet::parse("summary, validate").unwrap())).unwrap();
        let plain = add(&d, "plain", Level::Read, false, None, None).unwrap();
        let text = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        assert!(text.contains("\"tools\": \"core\"") && text.contains("\"tools\": \"summary,validate\""), "{}", text);
        assert_eq!(text.matches("\"tools\"").count(), 2, "left out when not given: {}", text);
        let tokens = live(&d);
        assert_eq!(tokens.check(&small).unwrap().tools, Some(ToolSet::Core));
        assert_eq!(tokens.check(&picked).unwrap().tools, Some(ToolSet::Only(vec!["summary".into(), "validate".into()])));
        assert_eq!(tokens.check(&plain).unwrap().tools, None);
        // a set a later release can't read: that token is off, the others work
        std::fs::write(d.join(".lorefile/tokens.json"), text.replace("\"tools\": \"core\"", "\"tools\": \"sumary\"")).unwrap();
        assert!(tokens.check(&small).is_none());
        assert!(tokens.check(&picked).is_some() && tokens.check(&plain).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #78: a token's spaces are checked against the folder, kept resolved and once each, and the
    /// file is version 2 only while a token names spaces; an unknown version still turns every
    /// token off (an older Lorefile does the same to version 2, decision 5).
    #[test]
    fn a_space_list_is_checked_kept_and_makes_the_file_version_2() {
        let d = folder("spaces");
        for id in ["acme-blog", "acme-shop"] {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(d.join(id).join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        }
        let version = || serde_json::from_str::<Json>(&std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap()).unwrap()["version"].clone();
        let all = add(&d, "all", Level::Read, false, None, None).unwrap();
        assert_eq!(version(), 1);
        assert_eq!(add_in(&d, "typo", Level::Read, false, None, None, &["acme-shpo".into()]), Err(Fail::Refused("no space named 'acme-shpo'. Spaces here: acme-blog, acme-shop".into())));
        assert_eq!(add_in(&d, "blank", Level::Read, false, None, None, &[" ".into()]), Err(Fail::Refused("a space is named by its id, like acme-shop".into())));
        let shop = add_in(&d, "shop", Level::Read, false, None, None, &["ACME-SHOP".into(), "acme-shop".into()]).unwrap();
        assert_eq!(version(), 2);
        let tokens = live(&d);
        assert_eq!((tokens.check(&shop).unwrap().spaces, tokens.check(&all).unwrap().spaces), (Some(vec!["acme-shop".to_string()]), None));
        let rows = list(&d).unwrap();
        assert_eq!((rows[1].spaces.clone(), rows[1].gone.clone()), (Some(vec!["acme-shop".to_string()]), Vec::<String>::new()));
        // a space removed: still listed, and marked gone
        std::fs::remove_dir_all(d.join("acme-shop")).unwrap();
        assert_eq!(list(&d).unwrap()[1].gone, ["acme-shop"]);
        // the last list revoked: version 1 again
        revoke(&d, "shop").unwrap();
        assert_eq!(version(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Customer keys, Part 3: a customer key's limits and a key-making key's are fixed, the file that holds either is
    /// version 4, and a file that widens one turns every named token off.
    #[test]
    fn a_customer_key_and_a_key_making_key_have_fixed_limits() {
        let d = folder("customer");
        for id in ["customer-globex", "customer-northwind"] {
            std::fs::create_dir_all(d.join(id)).unwrap();
            std::fs::write(d.join(id).join("ontology.yaml"), format!("name: {}\nformat: 5\n", id)).unwrap();
        }
        let version = || serde_json::from_str::<Json>(&std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap()).unwrap()["version"].clone();
        let plain = add(&d, "nightly", Level::Read, false, None, None).unwrap();
        assert_eq!(version(), 1);
        assert!(matches!(add_customer(&d, "wide", "customer-globex", &["query".into()], None), Err(Fail::Refused(_))));
        assert_eq!(add_customer(&d, "typo", "customer-globx", &[], None), Err(Fail::Refused("no space named 'customer-globx'. Spaces here: customer-globex, customer-northwind".into())));
        let key = add_customer(&d, "globex", "customer-globex", &[], Some("acme-onboarding")).unwrap();
        assert_eq!(version(), 4);
        let maker = add_key_maker(&d, "onboarding", &[]).unwrap();
        let tokens = live(&d);
        let g = tokens.check(&key).unwrap();
        assert!(g.customer && !g.makes_keys && g.level == Level::Read && !g.private && g.acts_as.is_none() && g.person.is_none());
        assert_eq!(g.spaces, Some(vec!["customer-globex".to_string()]));
        assert_eq!(g.tools.as_ref().map(|t| t.names()), Some(CUSTOMER_TOOLS.iter().map(|t| t.to_string()).collect::<Vec<_>>()));
        let m = tokens.check(&maker).unwrap();
        assert!(m.makes_keys && !m.customer && m.tools.is_none() && m.spaces.is_none());
        let rows = list(&d).unwrap();
        assert_eq!(rows.iter().map(|r| r.kind).collect::<Vec<_>>(), [None, Some("customer"), Some("makes_keys")]);
        assert_eq!(rows[1].made_by.as_deref(), Some("acme-onboarding"));
        assert_eq!(customer_keys_of(&d, "customer-globex"), ["globex"]);
        // revoke_customer takes customer keys only
        assert!(revoke_customer(&d, "nightly").is_err() && revoke_customer(&d, "onboarding").is_err());
        // a hand-made file that widens either kind is no file of Lorefile's: every named token is off
        let good = std::fs::read_to_string(d.join(".lorefile/tokens.json")).unwrap();
        for widened in [good.replacen("\"customer\": true", "\"customer\": true, \"private\": true", 1), good.replace("\"makes_keys\": true", "\"makes_keys\": true, \"tools\": \"summary\""), good.replacen("\"customer-globex\"\n", "\"customer-globex\", \"customer-northwind\"\n", 1)] {
            assert_ne!(widened, good);
            std::fs::write(d.join(".lorefile/tokens.json"), &widened).unwrap();
            assert!(tokens.check(&plain).is_none() && tokens.check(&key).is_none(), "{}", widened);
        }
        std::fs::write(d.join(".lorefile/tokens.json"), &good).unwrap();
        assert!(tokens.check(&key).is_some());
        assert_eq!(revoke_customer(&d, "globex").unwrap(), "customer-globex");
        revoke(&d, "onboarding").unwrap();
        assert_eq!(version(), 1, "neither kind left: an older Lorefile reads the file again");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_label_names_the_token_and_its_day() {
        let g = Grant { name: "nightly".into(), level: Level::Propose, private: false, acts_as: None, created: 1_764_930_000, tools: None, spaces: None, person: None, customer: false, makes_keys: false, id: String::new(), production: None, calls: None, team_tools: false };
        assert_eq!(g.label(), "agent via MCP (token \"nightly\", made 5 Dec)");
    }
}
