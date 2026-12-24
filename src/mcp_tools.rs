//! The other MCP's tools, as an AI saw them (0.4.37, `specs/2026-12-24-mcp-sources.md`, Parts 4 and 5, experimental).
//!
//! An AI that has one of a space's MCP sources connected sends what its own connection lists (`learn_tools`): each
//! tool's name, its arguments' names, the server's read-only hint when it gives one, and a short description. A tool
//! list decides nothing, so it isn't a save: it is kept as "seen" beside the history, in `.lorefile/tools.json`, the way
//! usage counts are. Not in the YAML (format 5 stays as it is), not in git, nobody accepts it, and no check reads it:
//! `validate` gives the same verdict on every machine. A bucket carries it by its plain name (`bucket::current`). It
//! keeps the newest list from each person, by connection, with who sent it and when. Never a row, a result or a
//! credential: a name or a description that looks like it holds a secret is dropped.
//!
//! Judged against the newest list for a connection, from anyone:
//! - Needs you › Another MCP changed (`changed`): a recipe names a tool the list lacks, or passes an argument the tool
//!   doesn't take. Recipes are entity bindings and their copies, known questions (`run.tool`, `run.steps`), metrics
//!   and functions (`runs.tool`, `runs.steps`), with their params' or args' names.
//! - Needs you, Part 5 (`unruled`): a tool the server marks as not read-only that no function's `runs` names (the
//!   function an action does), until one does or a person marks it "no rule needed" (`mark`, kept in the same file,
//!   only from the page).
//! - `where_is`, `can_answer` and `describe` (`note`): a recipe or a step whose tool the list lacks says so, for the AI
//!   to tell the person instead of guessing another tool.
//!
//! With no list sent, nothing here says anything: every answer is as before.

use crate::ontology::Ontology;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file, under `.lorefile/`.
pub const FILE: &str = "tools.json";
/// The layout of the file this Lorefile reads and writes.
const LAYOUT: u32 = 1;
/// The most tools one list holds.
pub const MOST_TOOLS: usize = 500;
/// The most arguments one tool lists.
pub const MOST_ARGS: usize = 100;
/// The most argument names in one call, all tools together.
pub const MOST_ARGS_CALL: usize = 2_000;
/// The longest tool name taken.
pub const LONGEST_TOOL: usize = 128;
/// The longest argument name taken.
pub const LONGEST_ARG: usize = 64;
/// A description is cut to this many characters.
pub const DESCRIPTION_MAX: usize = 200;
/// The most lists kept for one connection: the newest from each person, the oldest dropped first.
const MOST_PEOPLE: usize = 10;
/// The most connections the file keeps lists for.
const MOST_CONNECTIONS: usize = 200;

/// The group of Needs you that drift goes to.
pub const CHANGED: &str = "Another MCP changed";
/// The group of a changing tool no action names (Part 5).
pub const NO_RULE: &str = "Another MCP can change things, and no action says when";

/// Keys a call may not hold, whatever they are called: rows and results. Lorefile never fetches a row.
const NEVER: [&str; 14] = ["rows", "row", "data", "result", "results", "output", "outputs", "content", "sample", "samples", "records", "values", "examples", "response"];

fn layout() -> u32 {
    LAYOUT
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One tool, as the AI's connection listed it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    /// The names of the arguments it takes; `None` when the AI didn't say, so no argument is judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// The server's read-only hint, when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// One person's newest list for a connection.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    /// Who sent it, as the page names them: a person's name, or the AI app's.
    pub by: String,
    /// `by` is a person whose own AI sent it ("Sam's AI").
    #[serde(default, skip_serializing_if = "is_false")]
    pub person: bool,
    /// When, to the millisecond: `2026-12-24T09:30:00.120Z`.
    pub at: String,
    pub tools: Vec<Tool>,
}

/// A person's "no rule needed" on a changing tool.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub by: String,
    pub at: String,
}

/// `.lorefile/tools.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    #[serde(default = "layout")]
    pub v: u32,
    /// Each connection's lists, one per person, oldest first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lists: BTreeMap<String, Vec<List>>,
    /// Each connection's tools a person marked "no rule needed".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub no_rule: BTreeMap<String, BTreeMap<String, Mark>>,
}

impl Default for Seen {
    fn default() -> Seen {
        Seen { v: LAYOUT, lists: BTreeMap::new(), no_rule: BTreeMap::new() }
    }
}

impl Seen {
    /// Read from the file's bytes; `None` for a file of another layout, or not JSON.
    pub fn from_bytes(bytes: &[u8]) -> Option<Seen> {
        let s: Seen = serde_json::from_slice(bytes).ok()?;
        (s.v == LAYOUT).then_some(s)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).map(|b| [b, b"\n".to_vec()].concat()).unwrap_or_default()
    }

    /// The newest list for a connection, from anyone.
    pub fn newest(&self, connection: &str) -> Option<&List> {
        self.lists.get(connection)?.iter().max_by(|a, b| a.at.cmp(&b.at).then_with(|| b.by.cmp(&a.by)))
    }

    /// Whether a list older than the newest one had this tool (and, with `arg`, that argument): "no longer" rather
    /// than "doesn't".
    fn had(&self, connection: &str, tool: &str, arg: Option<&str>) -> bool {
        let Some(newest) = self.newest(connection) else { return false };
        self.lists.get(connection).into_iter().flatten().filter(|l| l.at < newest.at).any(|l| {
            l.tools.iter().any(|t| t.name == tool && arg.is_none_or(|a| t.args.as_ref().is_some_and(|args| args.iter().any(|x| x == a))))
        })
    }
}

// --- the file ------------------------------------------------------------------------------------------------------

/// What a space keeps, `None` when there is no file. A file this Lorefile can't read is `Err`: it is left alone.
pub fn read(root: &Path) -> Result<Option<Seen>, String> {
    match crate::spaces::read_own(root, FILE) {
        Ok(text) => Seen::from_bytes(text.as_bytes()).map(Some).ok_or_else(|| format!("{} is not a file this Lorefile reads, so it was left alone", root.join(".lorefile").join(FILE).display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn write(root: &Path, s: &Seen) -> Result<(), String> {
    let path = crate::spaces::own_path(root, FILE).map_err(|e| e.to_string())?;
    crate::edit::write_beside(&path, &s.to_bytes(), crate::edit::Perms::AsItWas).map_err(|e| format!("writing {}: {}", path.display(), e))?;
    cache().remove(&path);
    Ok(())
}

/// One writer at a time in this process: a list and a mark read the file, change it and write it back.
fn writing() -> std::sync::MutexGuard<'static, ()> {
    static W: Mutex<()> = Mutex::new(());
    W.lock().unwrap_or_else(|e| e.into_inner())
}

type Cached = HashMap<PathBuf, (std::time::SystemTime, u64, Arc<Seen>)>;

fn cache() -> std::sync::MutexGuard<'static, Cached> {
    static C: std::sync::OnceLock<Mutex<Cached>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// What the space keeps, read once for as long as the file stays as it is: every recipe of a `where_is` or a
/// `describe` asks. `None` with no file, or one this Lorefile can't read.
pub fn seen(root: &Path) -> Option<Arc<Seen>> {
    let path = root.join(".lorefile").join(FILE);
    let meta = std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file())?;
    let stamp = (meta.modified().ok()?, meta.len());
    if let Some((t, n, s)) = cache().get(&path) {
        if (*t, *n) == stamp {
            return Some(s.clone());
        }
    }
    let s = Arc::new(read(root).ok().flatten()?);
    let mut c = cache();
    // a server holds a handful of spaces: an old one is dropped rather than kept for ever
    if c.len() > 256 {
        c.clear();
    }
    c.insert(path, (stamp.0, stamp.1, s.clone()));
    Some(s)
}

// --- what an AI sends ----------------------------------------------------------------------------------------------

/// A tool list as `learn_tools` takes it, with what was cut and dropped.
#[derive(Debug, Default)]
pub struct Input {
    pub connection: String,
    pub tools: Vec<Tool>,
    /// Descriptions cut at `DESCRIPTION_MAX`, by tool.
    pub cut: Vec<String>,
    /// What was dropped because it looked like a secret: never said back, only where it was.
    pub dropped: Vec<String>,
}

/// A plain short name: letters, digits, `_`, `-` and `.`, at most `most` characters, starting with a letter, a digit
/// or `_`.
fn plain(s: &str, most: usize) -> bool {
    !s.is_empty() && s.chars().count() <= most && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) && !s.starts_with(['-', '.'])
}

/// Whether a name looks like a key or a token rather than a name, as `learn_schema` reads a table's: a plain snake_case
/// name (`asia_pacific_studies`) is a name unless it starts the way a key does (`sk_live_`, `ghp_`); anything else is
/// read as any value is (`sheets::secret_value`).
fn secret_name(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let keyish = ["sk_live_", "sk_test_", "rk_live_", "rk_test_", "ghp_", "gho_", "ghs_", "github_pat_"].iter().any(|p| low.starts_with(p));
    let snake = s.contains('_') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    keyish || (!snake && crate::sheets::secret_value(s).is_some())
}

/// Why a key of the call isn't taken: rows and results never are, a key named like a secret never is.
fn key_refusal(k: &str, allowed: &[&str], at: &str) -> String {
    let low = k.to_ascii_lowercase();
    if NEVER.contains(&low.as_str()) {
        return format!("{}: `{}` is not taken. learn_tools never takes rows or results: tool names, argument names, the read-only hint and a short description only", at, k);
    }
    if crate::sheets::secret_column(&low).is_some() || crate::site::is_session_setting(&low) {
        return format!("{}: `{}` is not taken. Lorefile never takes a login, a password, a token or a key", at, k);
    }
    format!("{}: `{}` is not a key learn_tools takes ({})", at, k, allowed.join(", "))
}

/// Read `learn_tools`'s arguments, applying the limits. A name that isn't a plain short name, a list past a limit, or
/// a key it doesn't take is refused in words before anything is kept; a name or a description that looks like a secret
/// is dropped and counted.
pub fn parse(args: &Json) -> Result<Input, String> {
    let top = args.as_object().ok_or("the arguments are an object: {connection, tools}")?;
    let allowed = ["connection", "tools"];
    if let Some(k) = top.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(key_refusal(k, &allowed, "the arguments"));
    }
    let connection = top.get("connection").and_then(Json::as_str).map(str::trim).filter(|c| !c.is_empty()).ok_or("send `connection`: the name of this space's MCP source whose tools you list, e.g. acme-platform")?.to_string();
    let tools = top.get("tools").and_then(Json::as_array).ok_or("send `tools`: each {name, args, read_only, description}, as your connection lists them")?;
    if tools.is_empty() {
        return Err("`tools` is empty. Send what your connection lists; if the server really lists no tools, tell the person instead".into());
    }
    if tools.len() > MOST_TOOLS {
        return Err(format!("{} tools in one call; at most {}", tools.len(), MOST_TOOLS));
    }
    let mut input = Input { connection, ..Default::default() };
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut all_args = 0usize;
    let fields = ["name", "args", "read_only", "description"];
    for (i, t) in tools.iter().enumerate() {
        let at = format!("tool {}", i + 1);
        let o = t.as_object().ok_or_else(|| format!("{} is an object: {{name, args, read_only, description}}", at))?;
        if let Some(k) = o.keys().find(|k| !fields.contains(&k.as_str())) {
            return Err(key_refusal(k, &fields, &at));
        }
        let name = o.get("name").and_then(Json::as_str).map(str::trim).unwrap_or_default().to_string();
        if secret_name(&name) {
            input.dropped.push(format!("{}'s name", at));
            continue;
        }
        if !plain(&name, LONGEST_TOOL) {
            return Err(format!("{}'s `name` is the tool's name as the server lists it: letters, digits, `_`, `-` or `.`, at most {} characters", at, LONGEST_TOOL));
        }
        let at = format!("tool `{}`", name);
        if !names.insert(name.clone()) {
            return Err(format!("{} is sent twice", at));
        }
        let args = match o.get("args") {
            None | Some(Json::Null) => None,
            Some(Json::Array(a)) => {
                if a.len() > MOST_ARGS {
                    return Err(format!("{} has {} arguments; at most {}", at, a.len(), MOST_ARGS));
                }
                all_args += a.len();
                if all_args > MOST_ARGS_CALL {
                    return Err(format!("more than {} argument names in one call", MOST_ARGS_CALL));
                }
                let mut out: Vec<String> = Vec::new();
                for x in a {
                    let n = x.as_str().map(str::trim).unwrap_or_default();
                    if secret_name(n) {
                        input.dropped.push(format!("an argument's name of {}", at));
                        continue;
                    }
                    if !plain(n, LONGEST_ARG) {
                        return Err(format!("{}'s `args` are its arguments' names, never their values: letters, digits, `_`, `-` or `.`, at most {} characters each", at, LONGEST_ARG));
                    }
                    if !out.iter().any(|y| y == n) {
                        out.push(n.to_string());
                    }
                }
                Some(out)
            }
            Some(_) => return Err(format!("{}'s `args` is a list of its arguments' names", at)),
        };
        let read_only = match o.get("read_only") {
            None | Some(Json::Null) => None,
            Some(Json::Bool(b)) => Some(*b),
            Some(_) => return Err(format!("{}'s `read_only` is true or false: the server's read-only hint, only when it gives one", at)),
        };
        let mut description = match o.get("description") {
            None | Some(Json::Null) => String::new(),
            Some(Json::String(s)) => s.split_whitespace().collect::<Vec<_>>().join(" "),
            Some(_) => return Err(format!("{}'s `description` is text", at)),
        };
        if crate::site::note_secret(&description).is_some() {
            input.dropped.push(format!("{}'s description", at));
            description.clear();
        }
        if description.chars().count() > DESCRIPTION_MAX {
            let t: String = description.chars().take(DESCRIPTION_MAX - 1).collect();
            description = format!("{}…", t.trim_end());
            input.cut.push(format!("{}'s description was cut at {} characters", at, DESCRIPTION_MAX));
        }
        input.tools.push(Tool { name, args, read_only, description });
    }
    if input.tools.is_empty() {
        return Err("every tool's name looked like a key or a token, so nothing was kept".into());
    }
    Ok(input)
}

/// Who sent a list, as `List` keeps it: the person whose own AI it is, else the AI app the page names.
pub fn who(person: Option<&str>, via: &str) -> (String, bool) {
    match person.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => (p.to_string(), true),
        None => (crate::review::who_for(via, &[]), false),
    }
}

/// Keep an AI's list for its connection: the newest from each person, by connection. Refused for a connection that
/// is no MCP source of this space. Answers with what was kept and what this space should look at now.
pub fn keep(root: &Path, ont: &Ontology, input: Input, by: (String, bool)) -> Result<Json, String> {
    let c = input.connection.clone();
    match ont.sources.get(&c) {
        Some(s) if crate::mcp_source::is_mcp(s) => {}
        Some(s) => return Err(format!("`{}` is a `kind: {}` source, not an MCP server: learn_tools keeps the tools of a `kind: mcp` source", c, s.kind)),
        None => {
            let mcp = ont.sources.values().filter(|s| crate::mcp_source::is_mcp(s)).map(|s| s.connection.as_str());
            let near = crate::ontology::nearest(&c, mcp, 5);
            return Err(format!("this space has no MCP source named `{}`{}. Send the `connection` of a `kind: mcp` source under sources/", c, if near.is_empty() { String::new() } else { format!("; nearest: {}", near.join(", ")) }));
        }
    }
    let (by, person) = by;
    // to the millisecond: two AIs that look in the same second are still one after the other
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let _one = writing();
    let mut s = read(root)?.unwrap_or_default();
    if !s.lists.contains_key(&c) && s.lists.len() >= MOST_CONNECTIONS {
        return Err(format!("this space keeps tool lists for {} MCP sources already", MOST_CONNECTIONS));
    }
    let lists = s.lists.entry(c.clone()).or_default();
    lists.retain(|l| l.by != by);
    lists.push(List { by: by.clone(), person, at: at.clone(), tools: input.tools.clone() });
    lists.sort_by(|a, b| a.at.cmp(&b.at));
    while lists.len() > MOST_PEOPLE {
        lists.remove(0);
    }
    write(root, &s)?;
    let today = crate::usage::today();
    let changed: Vec<Json> = changed_in(ont, &s, today).into_iter().filter(|r| r["connection"] == c.as_str()).collect();
    let unruled: Vec<Json> = unruled_in(ont, &s).into_iter().filter(|r| r["connection"] == c.as_str()).collect();
    let n = input.tools.len();
    let mut say = format!("Kept `{}`'s {} as {} saw {}. No definition changed, and nobody needs to accept it.", c, plural(n, "tool", "tools"), seen_by(&by, person), if n == 1 { "it" } else { "them" });
    if !changed.is_empty() {
        say.push_str(&format!(" {} on it changed: tell the person (Needs you shows {}), and don't guess another tool.", plural(changed.len(), "recipe's tool", "recipes' tools"), if changed.len() == 1 { "it" } else { "them" }));
    }
    if !unruled.is_empty() {
        say.push_str(&format!(" {} can change things and no action says when an AI may use {}: tell the person; a rule for it is an action that does a function with `runs` on it.", plural(unruled.len(), "tool", "tools"), if unruled.len() == 1 { "it" } else { "them" }));
    }
    let mut j = json!({ "kept": true, "connection": c, "tools": n, "by": by, "at": at, "say": say });
    if !input.cut.is_empty() {
        j["cut"] = json!(input.cut);
    }
    if !input.dropped.is_empty() {
        j["dropped"] = json!(input.dropped.iter().map(|d| format!("{}: it looked like a key or a token, so it was left out", d)).collect::<Vec<_>>());
    }
    if !changed.is_empty() {
        j["changed"] = json!(changed);
    }
    if !unruled.is_empty() {
        j["no_rule"] = json!(unruled);
    }
    Ok(j)
}

/// A person's "no rule needed" on a changing tool (`on: true`), or taken back: only from the page, never by an AI.
/// The tool must be in the connection's newest list.
pub fn mark(root: &Path, ont: &Ontology, connection: &str, tool: &str, by: &str, on: bool) -> Result<Json, String> {
    let (connection, tool) = (connection.trim(), tool.trim());
    if !ont.sources.get(connection).is_some_and(crate::mcp_source::is_mcp) {
        return Err(format!("this space has no MCP source named `{}`", connection));
    }
    let _one = writing();
    let mut s = read(root)?.unwrap_or_default();
    if !s.newest(connection).is_some_and(|l| l.tools.iter().any(|t| t.name == tool)) {
        return Err(format!("`{}`'s newest tool list has no `{}`", connection, tool));
    }
    let at = crate::proposals::now();
    if on {
        s.no_rule.entry(connection.to_string()).or_default().insert(tool.to_string(), Mark { by: by.to_string(), at: at.clone() });
    } else if let Some(m) = s.no_rule.get_mut(connection) {
        m.remove(tool);
        if m.is_empty() {
            s.no_rule.remove(connection);
        }
    }
    write(root, &s)?;
    Ok(json!({ "ok": true, "connection": connection, "tool": tool, "no_rule": on, "by": by, "at": at }))
}

// --- what the space's recipes call ---------------------------------------------------------------------------------

/// One call a definition says to make on an MCP source.
#[derive(Debug, Clone)]
pub struct Recipe {
    pub connection: String,
    pub tool: String,
    /// The params' or args' names it passes.
    pub args: Vec<String>,
    /// The definition, in words: "entity Study", "known question latest_study_and_trust".
    pub what: String,
    /// Whether it is a function's (what an action does): the rule Part 5 looks for.
    pub rule: bool,
}

/// The MCP source a function's `server` names: by its connection, or by its own `server:`.
fn by_server<'a>(ont: &'a Ontology, server: &str) -> Option<&'a str> {
    let server = server.trim();
    ont.sources.values().find(|s| crate::mcp_source::is_mcp(s) && (s.connection == server || s.server.as_deref().map(str::trim) == Some(server))).map(|s| s.connection.as_str())
}

/// Every call the space's definitions say to make on another MCP: entity bindings and their copies, known questions,
/// metrics and functions.
pub fn recipes(ont: &Ontology) -> Vec<Recipe> {
    let mut out = Vec::new();
    let mut put = |connection: &str, tool: &str, args: Vec<String>, what: String, rule: bool| {
        if !tool.trim().is_empty() && !connection.trim().is_empty() {
            out.push(Recipe { connection: connection.trim().to_string(), tool: tool.trim().to_string(), args, what, rule });
        }
    };
    for t in ont.types.values() {
        if let Some(b) = &t.source {
            put(&b.connection, &b.tool, b.params.keys().cloned().collect(), format!("entity {}", t.name), false);
        }
        for c in &t.copies {
            put(&c.connection, &c.tool, c.params.keys().cloned().collect(), format!("entity {}", t.name), false);
        }
    }
    for q in ont.questions.values() {
        let Some(r) = &q.run else { continue };
        if let Some(tool) = r.tool.as_deref().filter(|_| r.steps.is_empty()) {
            put(&r.connection, tool, r.params.keys().cloned().collect(), format!("known question {}", q.name), false);
        }
        for s in &r.steps {
            put(r.step_connection(s), &s.tool, s.params.keys().cloned().collect(), format!("known question {}", q.name), false);
        }
    }
    for m in ont.metrics.values() {
        for src in m.source.iter().chain(m.variants.iter().map(|v| &v.source)) {
            put(&src.connection, &src.tool, src.params.keys().cloned().collect(), format!("metric {}", m.name), false);
        }
    }
    for f in ont.functions.values() {
        let Some(r) = f.runs.as_ref().filter(|r| r.kind.eq_ignore_ascii_case("mcp")) else { continue };
        if r.steps.is_empty() {
            if let Some(c) = by_server(ont, &r.server) {
                put(c, &r.tool, r.args.keys().cloned().collect(), format!("function {}", f.name), true);
            }
        }
        for s in &r.steps {
            let server = if s.server.trim().is_empty() { r.server.as_str() } else { s.server.as_str() };
            if let Some(c) = by_server(ont, server) {
                put(c, &s.tool, s.args.keys().cloned().collect(), format!("function {}", f.name), true);
            }
        }
    }
    out
}

// --- what people are told ------------------------------------------------------------------------------------------

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// "Sam's AI", "Claude Code", "an agent": who looked, in a sentence.
fn seen_by(by: &str, person: bool) -> String {
    if person {
        return format!("{}'s AI", by);
    }
    match by.trim() {
        "" => "an AI".into(),
        b if b.starts_with("An ") || b.starts_with("A ") => format!("{}{}", b[..1].to_lowercase(), &b[1..]),
        b => b.to_string(),
    }
}

/// When a list came, in the page's words: "today", "yesterday", "2 Dec".
fn when(at: &str, today: chrono::NaiveDate) -> String {
    crate::usage::when(at.get(..10).unwrap_or(at), today)
}

/// "· seen by Sam, today"
fn seen_line(l: &List, today: chrono::NaiveDate) -> String {
    let who = if l.person { l.by.clone() } else { seen_by(&l.by, false) };
    format!("seen by {}, {}", who, when(&l.at, today))
}

/// The definitions a group of recipes is, each once: "known question latest_study_and_trust, entity Study".
fn labels(rs: &[&Recipe]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in rs {
        if !out.contains(&r.what) {
            out.push(r.what.clone());
        }
    }
    out
}

/// Needs you › Another MCP changed, judged against each connection's newest list: one row for each tool a recipe names
/// that the list lacks, and one for each argument a recipe passes that a listed tool doesn't take. Nothing for a
/// connection with no list, or no MCP source of this space any more.
pub fn changed(ont: &Ontology) -> Vec<Json> {
    match seen(&ont.root) {
        Some(s) => changed_in(ont, &s, crate::usage::today()),
        None => Vec::new(),
    }
}

fn changed_in(ont: &Ontology, s: &Seen, today: chrono::NaiveDate) -> Vec<Json> {
    let all = recipes(ont);
    let mut out = Vec::new();
    for (c, _) in s.lists.iter().filter(|(c, _)| ont.sources.get(*c).is_some_and(crate::mcp_source::is_mcp)) {
        let Some(l) = s.newest(c) else { continue };
        let listed: HashMap<&str, &Tool> = l.tools.iter().map(|t| (t.name.as_str(), t)).collect();
        let mut by_tool: BTreeMap<&str, Vec<&Recipe>> = BTreeMap::new();
        for r in all.iter().filter(|r| &r.connection == c) {
            by_tool.entry(r.tool.as_str()).or_default().push(r);
        }
        for (tool, rs) in by_tool {
            match listed.get(tool) {
                None => {
                    let names = labels(&rs);
                    let lacks = if s.had(c, tool, None) { "no longer lists" } else { "doesn't list" };
                    let words = format!("{} {} `{}`: {} {} it ({}) · {}", c, lacks, tool, plural(names.len(), "recipe", "recipes"), if names.len() == 1 { "names" } else { "name" }, names.join(", "), seen_line(l, today));
                    out.push(json!({ "connection": c, "tool": tool, "recipes": names, "by": l.by, "at": l.at, "words": words }));
                }
                Some(t) => {
                    let Some(args) = &t.args else { continue };
                    let mut by_arg: BTreeMap<&str, Vec<&Recipe>> = BTreeMap::new();
                    for r in &rs {
                        for a in r.args.iter().filter(|a| !args.contains(a)) {
                            by_arg.entry(a.as_str()).or_default().push(r);
                        }
                    }
                    for (arg, rs) in by_arg {
                        let names = labels(&rs);
                        let takes = if s.had(c, tool, Some(arg)) { "no longer takes" } else { "doesn't take" };
                        let words = format!("{}'s `{}` {} `{}`: {} {} it ({}) · {}", c, tool, takes, arg, plural(names.len(), "recipe", "recipes"), if names.len() == 1 { "passes" } else { "pass" }, names.join(", "), seen_line(l, today));
                        out.push(json!({ "connection": c, "tool": tool, "argument": arg, "recipes": names, "by": l.by, "at": l.at, "words": words }));
                    }
                }
            }
        }
    }
    out
}

/// Needs you, Part 5: each tool a connection's newest list marks as not read-only that no function's `runs` names,
/// and no person marked "no rule needed".
pub fn unruled(ont: &Ontology) -> Vec<Json> {
    match seen(&ont.root) {
        Some(s) => unruled_in(ont, &s),
        None => Vec::new(),
    }
}

fn unruled_in(ont: &Ontology, s: &Seen) -> Vec<Json> {
    let ruled: BTreeSet<(String, String)> = recipes(ont).into_iter().filter(|r| r.rule).map(|r| (r.connection, r.tool)).collect();
    let mut out = Vec::new();
    for (c, _) in s.lists.iter().filter(|(c, _)| ont.sources.get(*c).is_some_and(crate::mcp_source::is_mcp)) {
        let Some(l) = s.newest(c) else { continue };
        let marked = s.no_rule.get(c);
        for t in l.tools.iter().filter(|t| t.read_only == Some(false)) {
            if ruled.contains(&(c.clone(), t.name.clone())) || marked.is_some_and(|m| m.contains_key(&t.name)) {
                continue;
            }
            let words = format!("{}'s `{}` can change things, and no action here says when an AI may use it.", c, t.name);
            let mut j = json!({ "connection": c, "tool": t.name, "by": l.by, "at": l.at, "words": words });
            if !t.description.is_empty() {
                j["description"] = json!(t.description);
            }
            out.push(j);
        }
    }
    out
}

/// The note a recipe or a step on an MCP source carries when the connection's newest list lacks its tool, or the tool
/// doesn't take an argument it passes: "acme-platform didn't list `get_study` when Sam's AI last looked (today). Check
/// before you call it." `None` with no list for the connection, or nothing amiss.
pub fn note<'a>(ont: &Ontology, connection: &str, tool: &str, args: impl IntoIterator<Item = &'a String>) -> Option<String> {
    let (connection, tool) = (connection.trim(), tool.trim());
    if tool.is_empty() {
        return None;
    }
    let s = seen(&ont.root)?;
    let l = s.newest(connection)?;
    let today = crate::usage::today();
    let looked = format!("when {} last looked ({})", seen_by(&l.by, l.person), when(&l.at, today));
    match l.tools.iter().find(|t| t.name == tool) {
        None => Some(format!("{} didn't list `{}` {}. Check before you call it.", connection, tool, looked)),
        Some(t) => {
            let listed = t.args.as_ref()?;
            let missing: Vec<String> = args.into_iter().filter(|a| !listed.contains(a)).map(|a| format!("`{}`", a)).collect();
            (!missing.is_empty()).then(|| format!("{}'s `{}` didn't take {} {}. Check before you call it.", connection, tool, missing.join(" or "), looked))
        }
    }
}

/// `GET /api/mcp-tools`: the two groups' rows, and whose list each connection's newest is.
pub fn page(ont: &Ontology) -> Json {
    let s = seen(&ont.root);
    let today = crate::usage::today();
    let lists: Vec<Json> = s
        .iter()
        .flat_map(|s| s.lists.keys().filter_map(|c| s.newest(c).map(|l| (c, l))).map(|(c, l)| json!({ "connection": c, "by": l.by, "at": l.at, "seen": seen_line(l, today), "tools": l.tools.len() })).collect::<Vec<_>>())
        .collect();
    let (changed, unruled) = match &s {
        Some(s) => (changed_in(ont, s, today), unruled_in(ont, s)),
        None => (Vec::new(), Vec::new()),
    };
    let mut j = Map::new();
    j.insert("changed".into(), json!(changed));
    j.insert("no_rule".into(), json!(unruled));
    j.insert("lists".into(), json!(lists));
    Json::Object(j)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain_and_a_secret_is_dropped_never_kept() {
        let i = parse(&json!({ "connection": "acme-platform", "tools": [
            { "name": "list_studies", "args": ["customer", "customer"], "read_only": true, "description": "Lists   a customer's\nstudies." },
            { "name": "sk_live_0123456789abcdefABCDEF" },
            { "name": "get_study", "args": ["study_id"], "description": "Use token=abc123secretvalue to call it" },
        ] }))
        .unwrap();
        assert_eq!(i.tools.len(), 2);
        assert_eq!(i.tools[0].args.as_deref(), Some(&["customer".to_string()][..]));
        assert_eq!(i.tools[0].description, "Lists a customer's studies.");
        assert!(i.tools[1].description.is_empty() && i.dropped.len() == 2, "{:?}", i.dropped);
        assert!(!format!("{:?}", i.dropped).contains("abc123secretvalue"));
        assert!(parse(&json!({ "connection": "p", "tools": [{ "name": "a b" }] })).unwrap_err().contains("letters, digits"));
        // a long name with capitals and digits, or one that starts as a region does, is a name
        let i = parse(&json!({ "connection": "p", "tools": [{ "name": "getCampaignPerformance2024" }, { "name": "asia_pacific_studies_2024" }] })).unwrap();
        assert_eq!((i.tools.len(), i.dropped.len()), (2, 0));
        assert!(parse(&json!({ "connection": "p", "tools": [{ "name": "a", "rows": [] }] })).unwrap_err().contains("never takes rows"));
        assert!(parse(&json!({ "connection": "p", "tools": [{ "name": "a" }], "api_key": "x" })).unwrap_err().contains("never takes a login"));
        let many: Vec<Json> = (0..=MOST_TOOLS).map(|n| json!({ "name": format!("t{}", n) })).collect();
        assert!(parse(&json!({ "connection": "p", "tools": many })).unwrap_err().contains("at most 500"));
        let long = "x".repeat(250);
        let i = parse(&json!({ "connection": "p", "tools": [{ "name": "a", "description": long }] })).unwrap();
        assert_eq!(i.tools[0].description.chars().count(), DESCRIPTION_MAX);
        assert_eq!(i.cut.len(), 1);
    }

    #[test]
    fn who_looked_reads_as_a_sentence() {
        assert_eq!(seen_by("Sam", true), "Sam's AI");
        assert_eq!(seen_by("An agent", false), "an agent");
        assert_eq!(seen_by("Claude Code", false), "Claude Code");
    }
}
